//! FreeDKII — a complete, playable dungeon-management game.
//!
//! You are the Keeper. Imps dig and bank gold, you carve out rooms, summon
//! creatures, place traps and doors, and hold the dungeon heart against wave
//! after wave of heroes across a twenty-level campaign.
//!
//! **Scope, stated plainly.** The *content* — creature names, room names, spell
//! names — is the genuine Dungeon Keeper II roster, read from the shipped
//! `Data/editor` tables. The *numbers* are FreeDKII's own: the field offsets
//! inside those tables are still unrecovered (milestone M3 in `PORTING.md`), so
//! no statistic here is claimed to be DK2's. What is guaranteed is that this is
//! a complete game: every rule has an effect, every game ends in victory or
//! defeat, and the same seed and commands always produce the same state on
//! every platform.
//!
//! Pure `std`. No clock, no threads, no floating point in state transitions.
//! `#![forbid(unsafe_code)]`.

#![forbid(unsafe_code)]

pub mod hiscores;
pub mod script;

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, VecDeque};

/// Map width in tiles.
pub const MAP_WIDTH: i32 = 40;
/// Map height in tiles.
pub const MAP_HEIGHT: i32 = 24;
/// Ticks between hero waves in the first realm, before the level scaling in
/// [`World::wave_interval`].
pub const WAVE_INTERVAL: u64 = 1_500;

/// Ticks of quiet a realm with no gold at all gets before its first wave.
///
/// Port policy, standing in for the map scripts that decide when heroes
/// attack. A Keeper whose map authors no gold (level 7 does exactly that) has
/// to mine seams before they can raise a treasury or a lair, and a wave at
/// 1 150 ticks arrived with the first seam still half open.
pub const FIRST_WAVE_GRACE: u64 = 3_600;

// Ticks between hero attacks.
pub const ATTACK_COOLDOWN: u32 = 18;
/// How much wall work one swing does, as a multiple of the creature's damage.
///
/// Port policy. The executable's own per-hit wall amount is recovered (see
/// `PORTING.md`): one swing lands `slot * 0xCCC >> 12` (-104 own, -4000
/// neutral, -7 enemy) and re-fires once per animation-paced action cycle.
/// The port has no animation to hang that cycle on, so with nothing but the
/// creature's combat damage a plain
/// rock tile stands for about 88 seconds under one imp. A realm that starts
/// with no gold and no rooms (level 7's authored state) then cannot open the
/// couple of tiles it needs to raise a treasury before the first wave and is
/// lost without a fight. Eight puts a rock tile at roughly ten seconds for one
/// imp, the speed the manual's imps work at, and four imps clear a seam in
/// seconds.
pub const DIG_WORK_SCALE: u16 = 8;

/// Drop one finished dig order, leaving the others queued.
fn clear_dig_order(orders: &mut Vec<(i32, i32)>, at: (i32, i32)) {
    if let Some(index) = orders.iter().position(|order| *order == at) {
        orders.remove(index);
    }
}

    /// The wall work one ordered swing delivers.
    fn dig_work(creature: &Creature) -> u16 {
    (creature.damage().max(1) as u16).saturating_mul(DIG_WORK_SCALE)
}

/// Ticks a summoned creature takes to answer before another can be called.
///
/// Port policy. The original's creatures come through the portal rather than
/// appearing on the heart tile, but the arrival timing lives in the map
/// scripts the port cannot run. Without a gate, a player holding a full mana
/// bar can drop the whole army on one tile in a second; with it, an army has
/// to be raised over the level, which is what the mana bar was going to buy
/// anyway.
pub const SUMMON_INTERVAL: u32 = 90;
/// Ticks between creature attacks; creatures strike faster than heroes.
///
/// This is a stand-in, not a shipped number. The original's melee gate
/// (`0x484EF0`) allows a blow once the world clock passes
/// `TimeLastUsedMelee` (`+0x426`) plus a delay built from `+0x5C6`, and that
/// field comes from `Creatures.kwd` `+0x12E8`, which is zero in every shipped
/// row. The real pacing is the untimed attack action and its animation, which
/// the port does not model, so it keeps a fixed recovery instead.
pub const CREATURE_ATTACK_COOLDOWN: u32 = 14;
/// Engine turns between dread samples for a creature.
///
/// The original stamps `creature+0x3d6` with `now + [0x6dd618] * [0x6dda1c]`
/// when the thing update sees bit `0x800` of `+0x3e9`, and `FUN_0045df40`
/// only checks dread when the world clock equals that stamp. The shipped
/// factors are 4 (setting slot 19) and 120 (file record 203), so the stamp is
/// 480 clock units. The clock is `0x50b3c0`, which is the same engine-turn
/// clock the portal walk schedules on, so the period is 480 engine turns —
/// 120 seconds at the session pacer's four turns a second.
pub const DREAD_PERIOD_TURNS: u64 = 480;
/// Ticks between dread samples for a creature: 480 engine turns at three port
/// ticks each. The rounding of the engine's turn clock to the port's twelve
/// ticks a second is already carried by [`TICKS_PER_ENGINE_TURN`].
pub const DREAD_PERIOD_TICKS: u64 = DREAD_PERIOD_TURNS * TICKS_PER_ENGINE_TURN as u64;
/// Tiles within which a hostile thing frightens a creature.
///
/// The original broadcasts along the creature's combat ring (`+0x4f5` plus
/// two eight-word lists at `+0x4f7`/`+0x507`), not by proximity. The ring is a
/// record of who is fighting whom, and the port has no such ring, so this is
/// the radius of the port's stand-in: a hostile thing within ten tiles pushes
/// its shipped threat onto the creature. Ten is the original's own clamp on
/// the dread distance (`FUN_0045d8f0` caps it at 10).
///
/// The ring itself is recovered: `0x459d10` appends a 16-bit id to the first
/// free slot of an eight-word list (`+0x4f7`, or `+0x507` for a non-zero
/// selector), `0x45d850` unlinks the reciprocal entry, and the attack pass at
/// `0x480772` scans those slots in order. Which id gets linked is decided by
/// one of five category target-finders dispatched on definition `+0x67e`; the
/// `+0x67e == 4` member at `0x45b180` is only partly decoded, so the port fills
/// its list when it engages by proximity, then prefers a live linked enemy
/// over a fresh pick. The scan order is recovered, the population rule is port
/// policy.
pub const DREAD_RADIUS: i32 = 10;
/// Slots in each of the original's two combat lists (`.data` `+0x4f7` and
/// `+0x507` on a creature). Both are arrays of 16-bit thing ids, zero meaning
/// empty.
pub const COMBAT_LINK_SLOTS: usize = 8;

/// One entry of the port's combat list: the thing the attacker is fighting.
///
/// The original stores a bare 16-bit id and resolves it through the global
/// thing table; the port keeps separate hero and creature id spaces, so the
/// kind travels with the id. Links are rebuilt during play and are not part
/// of a save, like a cast in flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CombatTarget {
    /// A hero id.
    Hero(u32),
    /// A Keeper creature id.
    Creature(u32),
}
/// Ticks between a magic door's retaliatory fireballs: the guide's 8 seconds.
pub const MAGIC_DOOR_RECHARGE: u32 = 8 * TICKS_PER_SECOND;
/// Ticks between automatic door repairs.
///
/// The engine repairs a thing on every update, adding the `u16` at `Doors.kwd
/// +0x21C` to a damaged door's health while it is below the `u16` at `+0x22C`.
/// That health word is ten times the port's hit points (2000 against a wooden
/// door's 200), so the port applies a tenth of the repair word per tick: the
/// whole word once every ten ticks. See
/// `docs/reversing-dkii-exe.md`, "Recovered: what a thing's definition slot
/// holds".
pub const DOOR_REPAIR_PERIOD_TICKS: u64 = 10;
/// Engine ticks in one level cadence step.
///
/// `Level+0x12b6` is copied from the level record's `+0x1182` word and is 4 in
/// every shipped level; `FUN_005123a0` stores it in `DAT_006dd618`, which the
/// room timers multiply their settings by and the workshop divides its tick
/// counter by. The count is engine turns, and the simulation runs four of
/// them a second, so one cadence step is a second, or
/// [`TICKS_PER_ENGINE_TURN`] × 4 port ticks.
pub const ROOM_CADENCE_TICKS: u64 = 4 * TICKS_PER_ENGINE_TURN as u64;
/// The exponent in the hatchery's generation-time curve.
///
/// `FUN_004d33d0` divides the base time by `pow(tiles, 0.315477776)`, the double
/// at `0x65ea98`. That is `ln 2 / ln 9`, chosen so a full nine-tile hatchery
/// halves the base interval.
pub const HATCHERY_GENERATION_EXPONENT: f64 = 0.315_477_776;

/// Ticks between the chickens a hatchery of `tiles` tiles lays.
///
/// The engine's hatchery initialiser `FUN_004d2fc0` stores
/// `base * DAT_006dd618` in the room's `GenerationSpeed` (`+0x4d`), and a resize
/// recomputes it through `FUN_004d33d0` as
/// `(int)(base / pow(tiles, 0.315477776)) * DAT_006dd618`, truncating toward
/// zero. `FUN_004d3000` then lays a chicken whenever
/// `GameTickLastGenerated + GenerationSpeed <= now`, so the returned value is
/// that interval in engine ticks.
///
/// `base` is game setting slot 18 (`DAT_006dd614`, the sixteenth dword of the
/// settings block at `0x6dd5d8`). It is shipped: the registry stub for
/// variable 18 (`0x510b1d`) is the slot's only writer, the dispatcher hands
/// record ids through unchanged, and the shipped record carries 16. No
/// shipped level overrides it. See [`HATCHERY_BASE`] and
/// `docs/reversing-dkii-exe.md`, "Recovered: how a hatchery makes chickens".
pub const HATCHERY_BASE: u32 = 16;

/// Per-side live-chicken ceiling from shipped `GlobalVariables.kwd` record 86.
///
/// Setter `0x510dbb` stores the byte at `0x6dd953` (shipped global 12, no
/// shipped level override); the hatchery tick at `0x4d3726` lays only while
/// the owning player's `+0x1c1` byte stays below it. That byte counts live
/// type-`0x9` things (`0x4d3470` runs only around `0x493fa0`/`0x493fc0`,
/// which accept only `thing+0x12b == 0x9`); laid chickens are type `0x2f`
/// (`0x4d38ef` gates the eater on it), so the port applies the shipped
/// 12 as a per-side live-chicken cap beside the room's two-per-tile rule.
/// See `docs/reversing-dkii-exe.md`, "Recovered: how a hatchery makes chickens".
pub const CHICKEN_CAP_PER_SIDE: u32 = 12;

/// The walk scheduler's flat base, game setting slot 3 (`0x6dd5d8`).
///
/// `FUN_004d10a0` fires a portal room's walk when the level clock reaches
/// `stamp + (admitted^2 + base) * interval`, where `admitted` is the room's
/// own `+0x4d` admission count. Slot 3 is entry 0 of the setter table (variable
/// id 3, no shift), the shipped `GlobalVariables.kwd` record carries 25,
/// and five shipped levels retune it (level 1's 18, `Secret1`'s 10000).
pub const PORTAL_WALK_BASE: u32 = 25;

/// The walk scheduler's per-squared-creature interval, game setting slot 19
/// (`0x6dd618`).
///
/// Not a file variable: `FUN_004d10a0` reads setting slot 19, which the level
/// loader fills from the level record's `+0x1182` cadence word (`0x5123d8`,
/// 4 in every shipped level) — see [`ROOM_CADENCE_TICKS`]. Variable 21 also
/// ships 4 but feeds slot 21 (`0x6dd620`), a per-creature cooldown.
/// Two starting Imps make the first deadline `(4 + 25) * 4 = 116` engine turns
/// past the stamp: 348 port ticks at [`TICKS_PER_ENGINE_TURN`]. The deadline
/// tick itself fires: `cmp`/`sbb ecx,ecx`/`inc ecx` at `0x4d10f2` makes the
/// `je 0x4d1114` mean "still early", so equality charges and restamps.
pub const PORTAL_WALK_INTERVAL: u32 = 4;

pub fn hatchery_generation_ticks(tiles: u32, base: u32) -> u64 {
    if tiles == 0 || base == 0 {
        return 0;
    }
    let scaled = f64::from(base) / f64::from(tiles).powf(HATCHERY_GENERATION_EXPONENT);
    (scaled as u64).saturating_mul(ROOM_CADENCE_TICKS)
}

/// Damage a magic door's fireball deals: 50, the `Door Fireball` row's
/// `Shots.kwd +0x98`.
///
/// `Doors.kwd` holds a settings id at record `+0x227`: 0 for every door but the
/// magic one, which holds 12. The door copier `0x560180` moves it to
/// definition `+0x29B`, the thing builder `0x49D9BC` stores it at `+0xB0`, and
/// the retaliation at `0x49C436` fetches that settings record through
/// `[session vtable]+0x160` and spawns the shot at its `+0xBB`. Record 12 of
/// `Traps.kwd` is `Magic Door`, whose `+0x20D` names shot 57, `Door Fireball`.
pub const MAGIC_DOOR_DAMAGE: i32 = 50;
/// Ticks between a sentry trap's bolts.
pub const SENTRY_COOLDOWN: u32 = TICKS_PER_SECOND;
/// Damage one sentry bolt deals: the `Cannon Ball` row `Traps.kwd` names at
/// `+0x20D` carries 50 at `Shots.kwd +0x98`.
/// The boulder trap's rolling object health: settings variable 157, shipped
/// 4000 in `editor/GlobalVariables.kwd`.
pub const BOULDER_HEALTH: i32 = 4000;
/// World units a full-health boulder covers per tick: variable 158 (4915)
/// divided by the level cadence `0x6DD618` (4).
///
/// `0x497E70` blends this with a straight 614 through variable 160, so the
/// roll slows to half by the time the wear reaches the health.
pub const BOULDER_SPEED: i32 = 1228;
/// World units on one tile side; the boulder's position and step are fixed
/// point in this unit, matching the engine's 12-bit tile fractions.
const TILE_UNITS: i32 = 4096;

/// Port ticks in one engine turn.
///
/// The session pacer asks for `1000 / session[+8]` milliseconds a turn and the
/// session constructor writes 4 (`0x519B5F`), so the simulation turns four
/// times a second; the room and effect timers treat one cadence of four turns
/// as a second the same way. [`TICKS_PER_SECOND`] is twelve, so one turn is
/// three port ticks.
pub const TICKS_PER_ENGINE_TURN: u32 = TICKS_PER_SECOND / 4;

/// Port ticks a thing needs to cross one tile at a 12.12 units-per-turn walk.
///
/// `TILE_UNITS / speed` turns, converted at [`TICKS_PER_ENGINE_TURN`] and
/// rounded to the nearest tick, with a standing thing never below one.
fn ticks_per_tile(speed: u32) -> u32 {
    if speed == 0 {
        return 1;
    }
    let numerator = TILE_UNITS as u64 * TICKS_PER_ENGINE_TURN as u64;
    ((numerator + u64::from(speed) / 2) / u64::from(speed)).max(1) as u32
}

pub const SENTRY_DAMAGE: i32 = 50;
/// Tiles a sentry can see, in Manhattan distance.
pub const SENTRY_RANGE: i32 = 3;
/// Tiles a freeze or fear trap reaches, in Manhattan distance. The manual
/// gives only "within range"; one tile makes the 3x3 blast its blast.
pub const AREA_TRAP_RADIUS: i32 = 1;
/// Ticks a freeze *trap* holds an intruder: the trap's `Freeze Trap Shot` row
/// carries 12 in the damage column, the trap fire routine (`0x49F000`) writes
/// the trap definition's `+0x7C` into the shot's `Data1`, and the freeze impact
/// (`0x4A5150`) multiplies `Data1` by the level cadence (four turns a second),
/// so twelve game seconds — the same 12 the trap's blast damage uses. A
/// creature's Freeze spell uses [`CreatureSpell::freeze_ticks`] instead.
pub const FREEZE_DURATION: u32 = 12 * TICKS_PER_SECOND;
/// A creature at or below this percent of its health shatters when the icy
/// blast catches it, as the manual describes.
pub const FREEZE_SHATTER_PERCENT: i32 = 25;
/// The divisor `FUN_004a98b0` scales an amount by before it lands: the base
/// factor over 128.
pub const DAMAGE_SCALE: i32 = 128;
/// A frozen creature's scale. `FreezeTimer` (`+0x446`) raises the base 128 to
/// 160, so the blast that froze it also leaves it taking a quarter more.
pub const FROZEN_DAMAGE_SCALE: i32 = 160;
/// Ticks an intruder keeps fleeing after a fear trap. FreeDKII's own scale.
pub const FEAR_DURATION: u32 = 10 * TICKS_PER_SECOND;
/// Ticks a creature or hero sleeps in Bile Demon gas. The gas is shipped - the
/// Gas Missile's effect is `Snorring z's` - but its length is FreeDKII's own
/// scale, like the freeze and fear traps'.
pub const SLEEP_DURATION: u32 = 10 * TICKS_PER_SECOND;
/// Ticks a Vampire's Slow holds its target at quarter pace.
///
/// The speed handler `0x4A4F40` (slot 4 of the impact table) passes the shot's
/// `Data1` to `0x485010`, which uses it twice: as a percentage of the target's
/// current speed, `speed * Data1 / 100`, and as the timer's length,
/// `Data1 * cadence`. The result is clamped up to a quarter of the definition's
/// base speed (`def+0x5B4 >> 2`) and down to `cadence << 12` (16384, four
/// tiles a tick), and stored in
/// `SpeedChangeTimer` (`+0x458`), which counts down once a tick and restores
/// the base speed at zero (`0x48625D`). Slow's shipped power is 20, so the
/// percentage lands on the quarter floor and the target walks at a quarter
/// pace for twenty game seconds.
pub const SLOW_DURATION: u32 = 20 * TICKS_PER_SECOND;
/// Ticks of a slowed creature's movement clock that only advance one tick in
/// four, the quarter pace [`SLOW_DURATION`] describes.
pub const SLOW_TICKS_PER_STEP: u32 = 4;
/// Tiles from a guard post at which it spots an intruder and rouses the
/// defenders about it. The manual shows a "sphere of detection" without a
/// size, so this is FreeDKII's own scale, the guard room's five-tile reach.
pub const GUARD_POST_RADIUS: i32 = 5;
/// Ticks a guard post waits before it raises the alarm again. FreeDKII's own
/// scale; the shipped records carry no interval.
pub const GUARD_POST_ALERT_TIME: u32 = 10 * TICKS_PER_SECOND;
/// Tiles at which a rival Keeper's creature answers an intruder. The shipped
/// AI policy bytes are not decoded yet, so every rival uses the same sight
/// reach, FreeDKII's own scale like the guard post's five tiles.
pub const RIVAL_SENSE: i32 = 12;
/// Tiles from its heart where a rival sets its traps. Part of the port's own
/// rival plan, like [`RIVAL_ROOM_SIZE`]: the original's trap placement is not
/// recovered.
pub const RIVAL_TRAP_RADIUS: i32 = 8;
/// Ticks a creature needs per tile of movement.
pub const CREATURE_MOVE_COOLDOWN: u32 = 8;
/// Ticks a hero needs per tile of movement.
pub const HERO_MOVE_COOLDOWN: u32 = 6;
/// Gold produced by mining one gold tile.
///
/// Port policy. A shipped treasury tile costs 200 (`Rooms.kwd`), and at the
/// first value the port used, forty gold a seam, a Keeper needed five seams
/// for one room tile: level 7, whose map authors no starting gold and only
/// two seams its cavern touches, could never afford a treasury, let alone the
/// library that opens the stronger creatures. A hundred puts two seams to the
/// room tile, which is the pace the original's own gold is worth playing at.
pub const GOLD_PER_TILE: u32 = 100;
/// Gold produced by mining one gem tile: a seam's worth and a half again, the
/// ratio the port has always used (130:40 -> 250:100).
pub const GEMS_PER_TILE: u32 = 250;
/// Ticks between a computer Keeper's room decisions: one tile every five
/// seconds at the port's twelve ticks a second.
pub const RIVAL_BUILD_INTERVAL: u64 = 60;
/// Tiles a rival grows each of its rooms to. The shape is the port's own
/// choice; the gold it spends per tile is the shipped `Rooms.kwd` cost.
pub const RIVAL_ROOM_SIZE: usize = 9;
/// The rooms a rival raises, in the order it wants them.
///
/// The original keeps a build list per player, and so does FreeDKII: a rival
/// may raise a room its own `AVAILABILITY` rows open. This order is the port's
/// own reading of what a dungeon needs first, not a recovered AI table, and
/// rooms the realm withholds from that player are skipped.
pub const RIVAL_ROOM_ORDER: [RoomKind; 7] = [
    RoomKind::Treasury,
    RoomKind::Lair,
    RoomKind::Hatchery,
    RoomKind::TrainingRoom,
    RoomKind::Library,
    RoomKind::Workshop,
    RoomKind::Casino,
];
/// Ticks between a computer Keeper's spell decisions: one cast every four
/// seconds at the port's twelve ticks a second. The original's AI spell policy
/// is not recovered, so this is FreeDKII's own pacing, like
/// [`RIVAL_BUILD_INTERVAL`].
pub const RIVAL_SPELL_INTERVAL: u64 = 4 * TICKS_PER_SECOND as u64;
/// Gold in the treasury at the start.
pub const STARTING_GOLD: u32 = 800;
/// Mana granted at the start.
///
/// The shipped spells are priced on the original's 0..200000 mana bar (Sight
/// of Evil 5000, Call to Arms 10000, Summon Horny 100000), so mana is kept on
/// that scale. `Players.kld` overrides this with the level's own `startMana`,
/// and `Variables.kld` sets the bar's ceiling.
pub const STARTING_MANA: u32 = 12_000;
/// The original's full mana bar, from `MAXIMUM_MANA_THRESHOLD` in
/// `GlobalVariables.kwd`. A level may override it.
pub const MANA_MAX: u32 = 200_000;
/// Simulation ticks per second, matching the twelve updates the engine runs
/// for every game second (the GUI countdown and all timed rules use it).
pub const TICKS_PER_SECOND: u32 = 12;
/// Health a creature regains on one repair tick, from `GlobalVariables.kwd`
/// record 115. The original's repair step `0x476600` heals
/// `min(missing health, ds:0x6dd97e)` through `0x4a98b0`, and that word is
/// variable 115's slot (setter `0x510ec9`). Every shipped `*Variables.kld`
/// leaves the record at the global 33, so no level overrides it.
pub const CREATURE_REPAIR_HEALTH: i32 = 33;
/// Ticks between creature repair ticks. The step's gate is the byte `+0xaf`:
/// when it is zero the step heals and stamps `ds:0x6dd618` (4, the room tick's
/// cadence) into it, and `0x47682b` decrements it on each later call. A repair
/// therefore lands every fifth call of the per-creature tick, which the
/// scheduler runs once per game second.
pub const CREATURE_REPAIR_INTERVAL_TICKS: u64 = 5 * TICKS_PER_SECOND as u64;
/// Highest creature level.
pub const MAX_LEVEL: u32 = 10;
/// Shipped value of the training room's cap,
/// `TRAINING_ROOM_MAX_EXPERIENCE_LEVEL` (variable id 126), whose global is 4.
/// Past it a creature has to use the combat pit, an experience-granting object
/// or the Increase Level spell. [`world::World::training_max_level`] carries
/// the live value, since a level may override the variable.
pub const TRAINING_ROOM_MAX_LEVEL: u32 = 4;
/// Experience one training tick grants in this port. Shipped data:
/// `GlobalVariables.kwd` record 179 is 8, and that variable stores into
/// `0x6dd9e6`, which the nine granters of the per-action table at `0x6cf088`
/// (action ids 1, 2, 4, 5, 7, 8, 10, 11 and 12) hand to `0x4501b0`. Those nine
/// gate on the tile being worked (Rock, Gold or Reinforced Wall), so 8 is their
/// award, not training's own value; the training state's tick `0x475f90` pays
/// the per-creature rate described below, and the port uses 8 for it until that
/// tick's period is established. Each granter returns 0 after paying,
/// which makes the dispatcher
/// `0x48e7d0` clear the creature's action block, so the original grants once per
/// action cycle; the table's initialiser at `0x48ce30` gives all nine of those
/// actions a duration of **0** (ids 20 and 25, which do not pay, carry 8 and 4),
/// so the cycle is untimed and the AI re-issues it on the next update. The port
/// therefore pays every tick while a creature works, not on a timer. The gate's
/// dword is `Terrain.kwd` row `+0x190`: `0x565020`, the terrain loader's
/// row-to-record converter, copies it to record `+0x248`, and `0x4eb330` stores
/// that into the definition's `+0x17b`. Bit 0 set with bit 1 clear holds only for
/// Rock, Gold and Reinforced Wall, the diggable terrains; every room floor has
/// bit 0 clear, so this gate is the digging path, not a room rule. Rooms pay
/// through the training state (`0x475f90`); the executable's other XP path is a
/// shot effect that no shipped shot selects. The companion
/// penalty variable (id 132, `0x6dd98c`) is 0 in the same table. The training
/// tick `0x475f90` scales definition `+0x6b9`
/// (record `+0xF06` / 4, the guide's `EPs/sec (Train)` column times ten) by
/// level row 16 and stops at variable 126's level. It is not on a timer: it is
/// slot `+0x14` of entry 13 in the job descriptor table at `0x689c10`, called
/// from the AI think `FUN_00471e90` on every creature update, so the original
/// pays the scaled rate once per creature update. The update is slot `+0x14`
/// of the creature vtable at `0x65e49c`, which the level's per-turn thing walk
/// runs for every creature each game turn. In single player the transport's
/// pacer `0x515540` has no turn timer when `session[+4] < 2`, so it builds a
/// packet on every session pass and a turn follows the frame; the only fixed
/// rate in the file is the multiplayer 4 turns/s (`session[+8]`). `GameSpeed`
/// does not feed that field: the option (`0x74ab6e`) has six readers (the
/// front-end controls, a packed settings byte, two widget values and the
/// per-update apply `0x501300`, which clamps it into `[[CWorld+4]+8]`), none of
/// them the pacer, and the `+8` field is on an object whose two readers never
/// touch it. The port
/// keeps this one grant on its own tick. No shipped `Variables.kld`
/// overrides record 179, so 8 is the value the retail levels run with; it is
/// the digging award, while a training room pays each creature its own
/// [`CreatureKind::training_rate`].
pub const XP_PER_TRAINING_TICK: u32 = 8;
/// Base experience needed per level.
///
/// Every one of the 44 shipped `Creatures.kwd` rows carries 3000 at `0x0F00`,
/// the settings filler copies it to `0x12f0` (`0x55f45b`) and the copier
/// `FUN_0048a150` lands it in the definition's `+0x6b5` (`0x48b593`), which is
/// the threshold `0x4501b0` compares against. The row-13 percentage in
/// [`LevelCurves`] multiplies it (130 % at level 2 up to 1000 % at level 10),
/// so "per level" here is the base, not the final cost. The *sources* are
/// settled: the nine work handlers of the action table and the training state
/// pay (see [`XP_PER_TRAINING_TICK`]); the port's [`COMBAT_XP`] adds a policy
/// award on a kill that the original does not.
pub const XP_PER_LEVEL: u32 = 3000;

/// Experience a creature banks for landing the killing blow on a hero.
///
/// This is FreeDKII policy, not recovered data: `0x4501b0` has only the
/// work-room and training callers in the shipped executable, so the original
/// does not level creatures by combat. The port pays one level per kill so a
/// campaign creature can reach its next shipped spell slot without a training
/// room; `add_xp` still caps a single grant at one level.
pub const COMBAT_XP: u32 = XP_PER_LEVEL;

/// The mana a creature hands its Keeper on each tick of the behaviour at
/// `0x476600`: the `Creatures.kwd` word at `+0xF18`. Every one of the 44
/// shipped rows holds **250**, and the definition attribute setter's id 10
/// writes the same word, so the port keeps one constant instead of a per-kind
/// column. The routine scales it by the creature's own level (row 10 of
/// [`LevelCurves`]) and, when its `+0x3e9` flag carries bit 4, by
/// `variable 112 + 100 %`; the shipped variable is 0, so that uplift changes
/// nothing and only the level curve is applied.
///
/// The shipped player dump names the pool: the payment lands in
/// `OneShotManaGain` (`player+0xff2`), which the mana clock folds into mana.
pub const MANA_PER_CREATURE: u32 = 250;

/// Variable 235's cap on a player's gross mana income per mana clock; the
/// shipped value is 500. The clock runs on the level's `game+0x40` cadence
/// and the player fields are named "per second", so the port pays its
/// creatures and applies the cap once per second. The original sums its
/// heart, basic and creature terms before clamping; FreeDKII's room income
/// stands in for the first two and stays outside this cap, so the creature
/// payment is the only term the cap bounds.
pub const MANA_INCOME_CAP: u32 = 500;

/// The mana a claimed tile of each terrain adds per second.
///
/// `Terrain.kwd` carries the original's per-tile mana rate at record `+0x19c`:
/// 100 on the *Claimed Vault* row (31), 1 on *Claimed Path* (7) and
/// *Reinforced Wall* (8), and 0 on every other row — the treasury's among
/// them, which is why a treasury generates no mana here. The terrain copier
/// `0x565020` copies that word to `+0x254` of the runtime terrain definition
/// and `0x4eb330` merges it into the tile-type table entry at `+0x187`; the
/// ownership change `0x44e4e0` adds the signed word to the new owner's
/// `ManaGainPerSecond` (`player+0xfe6`, the name the shipped player dump
/// prints) and subtracts it from the old owner's, so the total is exactly the
/// claimed tiles' rates. It is a rate, not a one-off: `0x4b73f0` sums that and
/// the other named mana fields, subtracts the maintenance cost, multiplies by
/// `ManaIncreaseRate` (`player+0x86`) and clamps the bar to `MaxMana`
/// (`player+0xfee`).
///
/// The port applies the rate once a second, the unit the field name carries.
/// *Reinforced Wall* also ships 1 but the port folds reinforced walls into
/// rock, which is never owned, so those tiles pay nothing here.
pub const MANA_PER_VAULT_TILE: u32 = 100;

/// A claimed path tile's own `Terrain.kwd` rate; see
/// [`MANA_PER_VAULT_TILE`].
///
/// The bridge terrains ship 0, but `0x44e630` adds one while a bridge thing
/// stands on the tile, so the port's folded bridge floors pay the same unit as
/// a claimed path.
pub const MANA_PER_CLAIMED_PATH_TILE: u32 = 1;

/// The shipped per-level percentage curves.
///
/// `GlobalVariables.kwd` carries them as variable id 65 records
/// `[stat][value][level]` (288 of them, levels 2..=10), and the level's own
/// `Variables.kld` may override single cells. The executable writes them
/// through `0x511972` into the settings grid at `0x6dd6a7 + 2*(stat + 9*level)`
/// and reads eight rows back: health at row 1 (`settings + 0xe1`, `0x407bb5`),
/// fear at row 2 (the panic check `FUN_0045df40`), threat at row 3 (the
/// broadcast `FUN_0045d8f0`), damage at row 5 (`+0x129`, `FUN_00483bc0`), the
/// mana contribution at row 10 (`+0x6a2`, per-creature tick `0x476600`), the
/// experience threshold at row 13 (`+0x1b9`, `FUN_004501b0`), the research
/// skill at row 17 (`+0x201`, library tick `0x475ce0`) and the manufacturing
/// rate at row 18 (workshop tick `0x475e50`). The row number is the definition
/// attribute id of `FUN_0048c7e0`. Level 1 is special-cased by each reader to
/// the definition's own value, so only 2..=10 ever consult a cell.
///
/// The shipped rows are not flat: for levels 2..=10 health rises 125, 150, 175,
/// 200, 225, 250, 300, 400, 600, damage rises 105, 110, 115, 120, 130, 140,
/// 150, 180, 250, the experience threshold rises 130, 180, 250, 350, 470,
/// 600, 720, 850, 1000, the research skill rises 125, 150, 175, 200, 250,
/// 300, 400, 500, 700 and the manufacturing rate (row 18) repeats that
/// ladder exactly: 125, 150, 175, 200, 250, 300, 400, 500, 700. Fear and
/// threat share one ladder, 125, 150, 175, 200, 225, 250, 300, 400, 500. Row
/// 10 holds 100 everywhere except level 4, whose shipped cell is 25.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LevelCurves {
    health: [u16; MAX_LEVEL as usize + 1],
    fear: [u16; MAX_LEVEL as usize + 1],
    threat: [u16; MAX_LEVEL as usize + 1],
    damage: [u16; MAX_LEVEL as usize + 1],
    experience: [u16; MAX_LEVEL as usize + 1],
    research: [u16; MAX_LEVEL as usize + 1],
    manufacturing: [u16; MAX_LEVEL as usize + 1],
    mana: [u16; MAX_LEVEL as usize + 1],
    gold: [u16; MAX_LEVEL as usize + 1],
}

impl Default for LevelCurves {
    fn default() -> LevelCurves {
        LevelCurves {
            health: [100; MAX_LEVEL as usize + 1],
            fear: [100; MAX_LEVEL as usize + 1],
            threat: [100; MAX_LEVEL as usize + 1],
            damage: [100; MAX_LEVEL as usize + 1],
            experience: [100; MAX_LEVEL as usize + 1],
            research: [100; MAX_LEVEL as usize + 1],
            manufacturing: [100; MAX_LEVEL as usize + 1],
            mana: [100; MAX_LEVEL as usize + 1],
            gold: [100; MAX_LEVEL as usize + 1],
        }
    }
}

impl LevelCurves {
    /// Apply one `GlobalVariables.kwd`/`Variables.kld` creature-stat row.
    ///
    /// Returns false for a stat this port does not read (the grid has 32 rows;
    /// only health, damage, gold capacity and the other six rows below
    /// matter) or a level the readers never consult: every reader
    /// special-cases level 1 to the definition's own value, so its cells are
    /// inert and the shipped table starts at level 2.
    pub fn set(&mut self, stat: i32, level: i32, value: i32) -> bool {
        if !(2..=MAX_LEVEL as i32).contains(&level) {
            return false;
        }
        let slot = level as usize;
        let value = value.clamp(0, u16::MAX as i32) as u16;
        let row = match stat {
            1 => &mut self.health,
            2 => &mut self.fear,
            3 => &mut self.threat,
            5 => &mut self.damage,
            6 => &mut self.gold,
            10 => &mut self.mana,
            13 => &mut self.experience,
            17 => &mut self.research,
            18 => &mut self.manufacturing,
            _ => return false,
        };
        row[slot] = value;
        true
    }

    /// Health percentage at `level` (row 1).
    pub fn health_percent(&self, level: u32) -> u32 {
        u32::from(self.health[level.min(MAX_LEVEL) as usize])
    }

    /// Fear percentage at `level` (row 2, definition `+0x696`).
    ///
    /// The panic check `FUN_0045df40` scales the definition's fear by the
    /// table cell at `+0xf3`, which is row 2. The shipped cells rise 125 %,
    /// 150 %, 175 %, 200 %, 225 %, 250 %, 300 %, 400 %, 500 % at levels 2..10.
    pub fn fear_percent(&self, level: u32) -> u32 {
        u32::from(self.fear[level.min(MAX_LEVEL) as usize])
    }

    /// Threat percentage at `level` (row 3, definition `+0x698`).
    ///
    /// The threat broadcast `FUN_0045d8f0` scales the definition's threat by
    /// the table cell at `+0x105`, which is row 3; the shipped cells match the
    /// fear row (125 % through 500 %).
    pub fn threat_percent(&self, level: u32) -> u32 {
        u32::from(self.threat[level.min(MAX_LEVEL) as usize])
    }

    /// Damage percentage at `level` (row 5).
    pub fn damage_percent(&self, level: u32) -> u32 {
        u32::from(self.damage[level.min(MAX_LEVEL) as usize])
    }

    /// Experience-threshold percentage that applies at `level` (row 13).
    pub fn experience_percent(&self, level: u32) -> u32 {
        u32::from(self.experience[level.min(MAX_LEVEL) as usize])
    }

    /// Research-skill percentage at `level` (row 17, definition `+0x6bb`).
    pub fn research_percent(&self, level: u32) -> u32 {
        u32::from(self.research[level.min(MAX_LEVEL) as usize])
    }

    /// Manufacturing-rate percentage at `level` (row 18, definition `+0x6bd`).
    ///
    /// The workshop tick `0x475e50` reads `game+0x213+2*level`, the same
    /// cells research reads from row 17, so the shipped percentages are
    /// 125 % at level 2 rising to 700 % at level 10.
    pub fn manufacturing_percent(&self, level: u32) -> u32 {
        u32::from(self.manufacturing[level.min(MAX_LEVEL) as usize])
    }

    /// Gold-capacity percentage at `level` (row 6, definition `+0x69c`).
    ///
    /// Condition 37 reads `settings + 0x13b + 2 * level`, which is
    /// `0xe1 + 5 * 18`: five stat rows past health at row 1. The shipped cells
    /// are 105, 110, 115 and then 120 from level 5 on, so a level-10 creature
    /// can carry 1.2 times the `Creatures.kwd` capacity.
    pub fn gold_percent(&self, level: u32) -> u32 {
        u32::from(self.gold[level.min(MAX_LEVEL) as usize])
    }

    /// Mana-contribution percentage at `level` (row 10, definition `+0x6a2`).
    ///
    /// The shipped cells are 100 % at every level but 4, where the global
    /// table holds 25 %, so a level-4 creature pays a quarter of its 250.
    pub fn mana_percent(&self, level: u32) -> u32 {
        u32::from(self.mana[level.min(MAX_LEVEL) as usize])
    }

    /// Experience needed to leave `level`, given the creature's definition
    /// threshold in [`XP_PER_LEVEL`].
    pub fn xp_to_next_level(&self, level: u32) -> u32 {
        (XP_PER_LEVEL * self.experience_percent(level) / 100).max(1)
    }

    /// Total experience for a creature that is exactly `level`.
    pub fn total_xp_for(&self, level: u32) -> u32 {
        let level = level.clamp(1, MAX_LEVEL);
        (1..level).map(|l| self.xp_to_next_level(l)).sum()
    }

    /// The percentages in save order: health, damage, experience, research,
    /// manufacturing, mana and gold capacity for levels 1..=10.
    ///
    /// Each row is appended after the earlier ones so a save written before
    /// it maps the words it has and leaves the rest at 100.
    pub fn save_words(&self) -> String {
        let mut out = String::new();
        for row in [
            &self.health,
            &self.damage,
            &self.experience,
            &self.research,
            &self.manufacturing,
            &self.mana,
            &self.gold,
            &self.fear,
            &self.threat,
        ] {
            for level in 1..=MAX_LEVEL as usize {
                out.push_str(&format!(" {}", row[level]));
            }
        }
        out
    }

    /// Read [`LevelCurves::save_words`] back. Saves from before the research
    /// row carry 30 words and keep the research default of 100; saves from
    /// before the manufacturing row carry 40 and keep its default of 100;
    /// saves from before the mana row carry 50 and keep its default of 100;
    /// saves from before the gold row carry 60 and keep its default of 100.
    pub fn set_save_words(&mut self, words: &[u16]) -> bool {
        let width = MAX_LEVEL as usize;
        if words.len() < 3 * width || words.len() % width != 0 {
            return false;
        }
        let rows = [
            &mut self.health,
            &mut self.damage,
            &mut self.experience,
            &mut self.research,
            &mut self.manufacturing,
            &mut self.mana,
            &mut self.gold,
            &mut self.fear,
            &mut self.threat,
        ];
        for (row, slot) in rows.into_iter().enumerate() {
            if row * width >= words.len() {
                break;
            }
            for level in 1..=width {
                slot[level] = words[row * width + level - 1];
            }
        }
        true
    }
}

/// Imps the free-imp rule keeps in the dungeon, from the shipped `MINIMUM_IMP_THRESHOLD`.
pub const MINIMUM_IMPS: u32 = 4;
/// Ticks between free imps while the dungeon is short of workers, from the
/// shipped five-second `TIME_BEFORE_FREE_IMP_GENERATED_SECONDS`.
pub const FREE_IMP_INTERVAL: u64 = 5 * 12;

/// Number of levels in the campaign.
pub const CAMPAIGN_LEVELS: u32 = 20;
/// Default ticks between paydays: the shipped 600 seconds at twelve ticks a
/// second. Levels override this from `PAY_DAY_FREQUENCY_SECONDS`.
pub const PAYDAY_INTERVAL: u64 = 600 * TICKS_PER_SECOND as u64;

/// Ticks the portal draw is held after a creature leaves through it.
///
/// The departure `0x450d80` runs the effect `0x4510e0`, which calls
/// `0x4d1c20` and puts the player's `+0xb65` back to 10.0. A player whose
/// `+0xb65` is 10.0 gets no wheel record, and the tail of the walk spends one
/// unit per pass, so the block lasts ten passes; the port counts them in
/// ticks.
pub const PORTAL_DEPARTURE_BLOCK: u32 = 10;
/// Morale a creature starts with. Below this, unpaid wages make it unhappy.
pub const STARTING_MORALE: u8 = 70;
/// Morale at or below which a creature counts as angry.
///
/// The threshold condition 21 (`Player Creatures Angry`) compares against,
/// and the point the kind-11 `Angry` event is raised at when losing a wage
/// pushes a creature across it.
pub const ANGRY_MORALE: u8 = 30;
/// Heart hit points.
pub const HEART_HP: i32 = 1200;

/// Percent of a hero's shipped statistics used by the **generated**
/// campaign's waves.
///
/// The generated campaign is FreeDKII's own scenario (the original's waves are
/// authored in map triggers, with their own levels and counts). It was
/// balanced against placeholder hero values; the shipped `Creatures.kwd`
/// values are several times stronger, so its waves are scaled down to keep
/// the pinned winning and losing paths meaningful. Heroes placed by a retail
/// map keep their full shipped statistics.
const GENERATED_HERO_HP_PERCENT: i32 = 20;
/// Percent of a hero's shipped damage used by the generated campaign.
const GENERATED_HERO_DAMAGE_PERCENT: i32 = 15;
/// Hunger at which a creature stops working and looks for a hatchery.
pub const HUNGER_LIMIT: u8 = 65;
/// Fatigue at which a creature stops working and looks for a lair.
pub const FATIGUE_LIMIT: u8 = 70;

/// Wall hit points for an authored `Terrain.kwd` code (record index + 1).
///
/// The terrain loader `0x565020` copies the record's word at `+0x1FF` into
/// the terrain definition's `+0x2B7` (`0x56504f`), and the map stores a wall's
/// remaining health as a word at tile `+6`. Codes the record leaves at zero
/// are scenery or floor, not diggable walls.
pub fn wall_max_for_code(code: u8) -> u16 {
    match code {
        2 | 3 | 6 | 8 | 35 => 660,
        7 => 100,
        9 => 900,
        10..=16 | 18..=25 => 10_000,
        17 | 26 | 31 | 32 => 2_000,
        28 | 29 | 33 | 37 => 100,
        34 => 144,
        36 => 208,
        1 | 4 | 5 | 27 | 30 | 38 => 1,
        _ => 0,
    }
}

/// The only shipped terrain that Destroy Walls (object 120) breaks.
///
/// `0x49b4f8` tests the terrain descriptor's flags at `+0x17b` for bit
/// `0x800`. In `Terrain.kwd` that bit is set only on record 9, Reinforced
/// Wall, whose own collapse byte is 2 (Rock).
pub fn terrain_breaks_with_special(code: u8) -> bool {
    code == 9
}

/// The tile a dug-out `Terrain.kwd` row collapses to.
///
/// The byte at `+0x1DA` is the 1-based terrain code the row leaves behind:
/// Rock (2), Gold (6) and the claimed path (8) name Dirt Path (3), and
/// Reinforced Wall (9) names Rock (2), which is why a dug reinforced wall has
/// to be broken a second time. Gems (7) names Gems, which would leave the seam
/// standing; the port removes a mined seam, so that row answers `None` and the
/// digging path takes the tile away as Dirt.
pub fn terrain_collapse(code: u8) -> Option<Tile> {
    match code {
        2 | 6 | 8 => Some(Tile::Dirt),
        9 => Some(Tile::Rock),
        _ => None,
    }
}

/// A tile of the dungeon.
///
/// Rooms are tiles: a room is simply an area of tiles of that room's kind, so
/// room size — and therefore room power — is whatever the player built.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tile {
    /// Undug earth.
    Rock,
    /// A gold seam.
    Gold,
    /// A gem seam; richer than gold.
    Gems,
    /// Excavated, unclaimed ground.
    Dirt,
    /// Deep water; only a bridge carries anything across.
    Water,
    /// Molten rock; nothing crosses it.
    Lava,
    /// A wooden bridge laid over water or lava.
    WoodenBridge,
    /// A stone bridge laid over water or lava.
    StoneBridge,
    /// Claimed floor.
    Floor,
    /// A closed door; creatures pass, heroes must break it.
    Door,
    /// The dungeon heart.
    Heart,
    /// Where heroes arrive.
    HeroGate,
    /// An unclaimed creature portal.
    Portal,
    /// A portal claimed by the Keeper; creatures arrive here.
    ClaimedPortal,
    /// Natural mana reservoir (manual 7.8, 10.1.1.3). Walkable but never
    /// buildable; a claimed vault feeds the Keeper's mana.
    ManaVault,
    /// Gold storage. Its `Terrain.kwd` row ships `+0x19c` 0, so a treasury
    /// tile adds no mana; claimed vaults do.
    Treasury,
    /// Heals creatures.
    Lair,
    /// Trains creatures.
    TrainingRoom,
    /// Feeds creatures.
    Hatchery,
    /// Produces research.
    Library,
    /// Boosts defenders.
    GuardRoom,
    /// Unlocks traps and doors.
    Workshop,
    /// Produces gold.
    Casino,
    /// Heals the heart and raises the dead.
    Temple,
    /// Holds captured heroes.
    Prison,
    /// Trains creatures faster.
    CombatPit,
    /// Attracts vampires.
    Graveyard,
    /// Extracts prisoners faster.
    TortureChamber,
}

/// The game tile a `.kld` terrain code becomes.
///
/// A terrain code is the `Terrain.kwd` record index plus one. Water and lava
/// become their own tiles and are impassable; the map's authored wooden,
/// stone and hero stone bridges stay walkable, so every crossing the author
/// drew is the only crossing. Police-scan tiles become plain floor so they
/// neither block nor pay income. Mana vaults stay distinct
/// because the manual forbids building on them and a claimed vault supplies
/// mana (7.8, 10.1.1.3); the per-tile owner says whether it is claimed.
/// Everything the original uses to build a dungeon — heart, portal, hero gate,
/// every room, gold and gems — maps exactly.
pub fn tile_for(terrain: u8) -> Tile {
    match terrain {
        1 | 2 | 9 | 27 | 30 | 34 => Tile::Rock,
        3 | 35 | 38 => Tile::Dirt,
        4 => Tile::Water,
        5 => Tile::Lava,
        6 => Tile::Gold,
        7 => Tile::Gems,
        8 => Tile::Floor,
        17 => Tile::WoodenBridge,
        26 | 36 => Tile::StoneBridge,
        31 | 32 => Tile::ManaVault,
        10 => Tile::Treasury,
        11 => Tile::Lair,
        12 => Tile::Portal,
        13 => Tile::Hatchery,
        14 => Tile::Heart,
        15 => Tile::Library,
        16 => Tile::TrainingRoom,
        18 => Tile::GuardRoom,
        19 => Tile::Workshop,
        20 => Tile::Prison,
        21 => Tile::TortureChamber,
        22 => Tile::Temple,
        23 => Tile::Graveyard,
        24 => Tile::Casino,
        25 => Tile::CombatPit,
        28 | 29 | 33 | 37 => Tile::HeroGate,
        _ => Tile::Rock,
    }
}

impl Tile {
    /// Whether a creature can walk on this tile.
    pub fn is_walkable(self) -> bool {
        !matches!(self, Tile::Rock | Tile::Water | Tile::Lava)
    }

    /// Whether a hero can walk on this tile. Heroes cannot pass closed doors.
    pub fn is_walkable_by_hero(self) -> bool {
        !matches!(self, Tile::Rock | Tile::Water | Tile::Lava | Tile::Door)
    }

    /// Whether this tile is a hazard that only a bridge crosses.
    pub fn is_hazard(self) -> bool {
        matches!(self, Tile::Water | Tile::Lava)
    }

    /// The shipped `Terrain.kwd` code (its record index plus one) this tile
    /// stands for.
    ///
    /// [`tile_for`] is not one-to-one: every rock variant (Impenetrable Rock,
    /// Reinforced Wall, Edge of Map, the vaults, the scan) is [`Tile::Rock`]
    /// and Dirt Path and the Hero Lair are [`Tile::Dirt`], so this is the first
    /// code of their group. A [`Grid`]
    /// keeps the authored code of each map tile beside its type, and the
    /// action point conditions that name a terrain compare that code.
    pub fn terrain_code(self) -> u8 {
        match self {
            Tile::Rock => 2,
            Tile::Dirt => 3,
            Tile::Water => 4,
            Tile::Lava => 5,
            Tile::Gold => 6,
            Tile::Gems => 7,
            Tile::Floor | Tile::Door => 8,
            Tile::WoodenBridge => 17,
            Tile::StoneBridge => 26,
            Tile::ManaVault => 32,
            Tile::Treasury => 10,
            Tile::Lair => 11,
            Tile::Portal | Tile::ClaimedPortal => 12,
            Tile::Hatchery => 13,
            Tile::Heart => 14,
            Tile::Library => 15,
            Tile::TrainingRoom => 16,
            Tile::GuardRoom => 18,
            Tile::Workshop => 19,
            Tile::Prison => 20,
            Tile::TortureChamber => 21,
            Tile::Temple => 22,
            Tile::Graveyard => 23,
            Tile::Casino => 24,
            Tile::CombatPit => 25,
            Tile::HeroGate => 28,
        }
    }

    /// Whether this is a tile type the human Keeper claims: the ground its
    /// imps have walked and the rooms it has built.
    ///
    /// Real ownership is stored per tile in [`Grid::owner`]; this is the
    /// fallback for a save written before owners were stored, which had no
    /// per-tile record to restore.
    pub fn claimed_by_keeper(self) -> bool {
        self.room().is_some()
            || matches!(
                self,
                Tile::Floor
                    | Tile::Door
                    | Tile::Heart
                    | Tile::ClaimedPortal
                    | Tile::ManaVault
                    | Tile::WoodenBridge
                    | Tile::StoneBridge
            )
    }

    /// The room this tile belongs to, if any.
    pub fn room(self) -> Option<RoomKind> {
        match self {
            Tile::Treasury => Some(RoomKind::Treasury),
            Tile::Lair => Some(RoomKind::Lair),
            Tile::TrainingRoom => Some(RoomKind::TrainingRoom),
            Tile::Hatchery => Some(RoomKind::Hatchery),
            Tile::Library => Some(RoomKind::Library),
            Tile::GuardRoom => Some(RoomKind::GuardRoom),
            Tile::Workshop => Some(RoomKind::Workshop),
            Tile::Casino => Some(RoomKind::Casino),
            Tile::Temple => Some(RoomKind::Temple),
            Tile::Prison => Some(RoomKind::Prison),
            Tile::CombatPit => Some(RoomKind::CombatPit),
            Tile::Graveyard => Some(RoomKind::Graveyard),
            Tile::TortureChamber => Some(RoomKind::TortureChamber),
            _ => None,
        }
    }

    /// Map glyph.
    pub fn glyph(self) -> char {
        match self {
            Tile::Rock => '#',
            Tile::Gold => '$',
            Tile::Gems => '*',
            Tile::Dirt => '.',
            Tile::Water => '~',
            Tile::Lava => '^',
            Tile::WoodenBridge => 'b',
            Tile::StoneBridge => 'B',
            Tile::Floor => '-',
            Tile::Door => '+',
            Tile::Heart => 'H',
            Tile::HeroGate => 'G',
            Tile::Portal => 'O',
            Tile::ClaimedPortal => 'o',
            Tile::ManaVault => 'v',
            Tile::Treasury => 'T',
            Tile::Lair => 'L',
            Tile::TrainingRoom => 'X',
            Tile::Hatchery => 'F',
            Tile::Library => 'Y',
            Tile::GuardRoom => 'D',
            Tile::Workshop => 'K',
            Tile::Casino => 'C',
            Tile::Temple => 'M',
            Tile::Prison => 'P',
            Tile::CombatPit => 'V',
            Tile::Graveyard => 'A',
            Tile::TortureChamber => 'Q',
        }
    }

    /// One-character save code.
    pub fn save_code(self) -> char {
        self.glyph()
    }

    /// Inverse of [`Tile::save_code`].
    pub fn from_save_code(code: char) -> Option<Tile> {
        Some(match code {
            '#' => Tile::Rock,
            '$' => Tile::Gold,
            '*' => Tile::Gems,
            '.' => Tile::Dirt,
            '~' => Tile::Water,
            '^' => Tile::Lava,
            'b' => Tile::WoodenBridge,
            'B' => Tile::StoneBridge,
            '-' => Tile::Floor,
            '+' => Tile::Door,
            'H' => Tile::Heart,
            'G' => Tile::HeroGate,
            'O' => Tile::Portal,
            'o' => Tile::ClaimedPortal,
            'v' => Tile::ManaVault,
            'T' => Tile::Treasury,
            'L' => Tile::Lair,
            'X' => Tile::TrainingRoom,
            'F' => Tile::Hatchery,
            'Y' => Tile::Library,
            'D' => Tile::GuardRoom,
            'K' => Tile::Workshop,
            'C' => Tile::Casino,
            'M' => Tile::Temple,
            'P' => Tile::Prison,
            'V' => Tile::CombatPit,
            'A' => Tile::Graveyard,
            'Q' => Tile::TortureChamber,
            _ => return None,
        })
    }
}

/// Human-readable tile name, used in errors.
pub fn tile_name(tile: Tile) -> &'static str {
    match tile {
        Tile::Rock => "solid rock",
        Tile::Gold => "a gold seam",
        Tile::Gems => "a gem seam",
        Tile::Dirt => "dirt",
        Tile::Water => "deep water",
        Tile::Lava => "lava",
        Tile::WoodenBridge => "a wooden bridge",
        Tile::StoneBridge => "a stone bridge",
        Tile::Floor => "floor",
        Tile::Door => "a door",
        Tile::Heart => "the dungeon heart",
        Tile::HeroGate => "the hero gate",
        Tile::Portal => "an unclaimed portal",
        Tile::ClaimedPortal => "your portal",
        Tile::ManaVault => "a mana vault",
        Tile::Treasury => "a treasury",
        Tile::Lair => "a lair",
        Tile::TrainingRoom => "a training room",
        Tile::Hatchery => "a hatchery",
        Tile::Library => "a library",
        Tile::GuardRoom => "a guard room",
        Tile::Workshop => "a workshop",
        Tile::Casino => "a casino",
        Tile::Temple => "a temple",
        Tile::Prison => "a prison",
        Tile::CombatPit => "a combat pit",
        Tile::Graveyard => "a graveyard",
        Tile::TortureChamber => "a torture chamber",
    }
}

/// A rectangular tile map.
#[derive(Clone, Debug)]
pub struct Grid {
    width: i32,
    height: i32,
    tiles: Vec<Tile>,
    /// The player id on each tile, row-major, or 0 when unowned. The original
    /// keeps this on the map tile; `.kld` maps author it and the Keeper writes
    /// it as imps claim ground and rooms go up.
    owners: Vec<u8>,
    /// The authored `Terrain.kwd` code on each tile, row-major. It is usually
    /// the tile type's canonical code ([`Tile::terrain_code`]), but a `.kld`
    /// map distinguishes variants — Reinforced Wall 9, the bridges 17/26 —
    /// that [`tile_for`] folds into one tile, and the action point terrain
    /// checks count the authored code.
    codes: Vec<u8>,
    /// Remaining wall hit points on each tile, row-major, from the map's
    /// terrain word at `+6`. A tile that is not a wall keeps its terrain's
    /// full value so rebuilding or reloading starts whole.
    walls: Vec<u16>,
}

impl Default for Grid {
    fn default() -> Grid {
        Grid {
            width: 0,
            height: 0,
            tiles: Vec::new(),
            owners: Vec::new(),
            codes: Vec::new(),
            walls: Vec::new(),
        }
    }
}

impl Grid {
    /// A map of `width` x `height` tiles all set to `fill`.
    pub fn filled(width: i32, height: i32, fill: Tile) -> Grid {
        Grid {
            width,
            height,
            tiles: vec![fill; (width * height) as usize],
            owners: vec![0; (width * height) as usize],
            codes: vec![fill.terrain_code(); (width * height) as usize],
            walls: vec![wall_max_for_code(fill.terrain_code()); (width * height) as usize],
        }
    }

    /// A map from explicit tiles; `None` when the dimensions do not match.
    pub fn new(width: i32, height: i32, tiles: Vec<Tile>) -> Option<Grid> {
        if width <= 0 || height <= 0 || tiles.len() != (width * height) as usize {
            return None;
        }
        let owned = tiles.len();
        let codes: Vec<u8> = tiles.iter().map(|tile| tile.terrain_code()).collect();
        let walls: Vec<u16> = codes.iter().map(|code| wall_max_for_code(*code)).collect();
        Some(Grid {
            width,
            height,
            tiles,
            owners: vec![0; owned],
            codes,
            walls,
        })
    }

    /// Map width.
    pub fn width(&self) -> i32 {
        self.width
    }

    /// Map height.
    pub fn height(&self) -> i32 {
        self.height
    }

    /// Tiles in row-major order.
    pub fn tiles(&self) -> &[Tile] {
        &self.tiles
    }

    /// Tile owners in row-major order; 0 is unowned.
    pub fn owners(&self) -> &[u8] {
        &self.owners
    }

    /// Authored terrain codes in row-major order.
    pub fn codes(&self) -> &[u8] {
        &self.codes
    }

    /// Wall hit points in row-major order.
    pub fn walls(&self) -> &[u16] {
        &self.walls
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            None
        } else {
            Some((y * self.width + x) as usize)
        }
    }

    /// Tile at `(x, y)`.
    pub fn get(&self, x: i32, y: i32) -> Option<Tile> {
        self.index(x, y).map(|i| self.tiles[i])
    }

    /// Write a tile; `false` when off the map.
    ///
    /// The tile's authored code becomes the type's canonical code; a caller
    /// that knows a variant code overrides it with [`Grid::set_terrain_code`].
    pub fn set(&mut self, x: i32, y: i32, tile: Tile) -> bool {
        match self.index(x, y) {
            Some(i) => {
                self.tiles[i] = tile;
                self.codes[i] = tile.terrain_code();
                self.walls[i] = wall_max_for_code(self.codes[i]);
                true
            }
            None => false,
        }
    }

    /// The authored `Terrain.kwd` code at `(x, y)`, or 0 off the map.
    pub fn terrain_code(&self, x: i32, y: i32) -> u8 {
        self.index(x, y).map(|i| self.codes[i]).unwrap_or(0)
    }

    /// Write a tile's authored code without changing its type; `false` when
    /// off the map.
    pub fn set_terrain_code(&mut self, x: i32, y: i32, code: u8) -> bool {
        match self.index(x, y) {
            Some(i) => {
                self.codes[i] = code;
                self.walls[i] = wall_max_for_code(code);
                true
            }
            None => false,
        }
    }

    /// Remaining wall hit points at `(x, y)`, or `None` off the map.
    pub fn wall(&self, x: i32, y: i32) -> Option<u16> {
        self.index(x, y).map(|i| self.walls[i])
    }

    /// Write a tile's wall hit points; `false` when off the map.
    pub fn set_wall(&mut self, x: i32, y: i32, hp: u16) -> bool {
        match self.index(x, y) {
            Some(i) => {
                self.walls[i] = hp;
                true
            }
            None => false,
        }
    }

    /// Subtract `amount` from a wall's hit points, clamping at zero.
    ///
    /// Returns `Some(true)` when this hit brought the wall down, `Some(false)`
    /// while it still stands, and `None` off the map. The caller decides what
    /// a collapsed tile becomes, because `FUN_0044bab0` reads that from the
    /// terrain row's collapse byte and the digging path has its own awards.
    pub fn weaken_wall(&mut self, x: i32, y: i32, amount: u16) -> Option<bool> {
        let i = self.index(x, y)?;
        let left = self.walls[i].saturating_sub(amount);
        self.walls[i] = left;
        Some(left == 0)
    }

    /// The player that owns `(x, y)`, or 0 when no one does.
    ///
    /// The original keeps this in the high nibble of the byte-per-cell map
    /// rather than in the tile: a creature spawns by writing its owner's
    /// player number (`[[creature+0x2a]+0x1000]`) shifted up four bits
    /// (`0x49d590`), which is why `(byte & 0xf0) != 0` reads as "a creature
    /// stands here" and the level's resting `8` reads as unoccupied. The
    /// number is 1-based: the player manager `0x4b80f0` writes `index + 1`
    /// into each of its seven records (`0x4b8192`), so 0 means unowned.
    pub fn owner(&self, x: i32, y: i32) -> u8 {
        self.index(x, y).map(|i| self.owners[i]).unwrap_or(0)
    }

    /// Write a tile's owner; `false` when off the map. Zero clears it.
    pub fn set_owner(&mut self, x: i32, y: i32, owner: u8) -> bool {
        match self.index(x, y) {
            Some(i) => {
                self.owners[i] = owner;
                true
            }
            None => false,
        }
    }

    /// Number of tiles equal to `tile`.
    pub fn count(&self, tile: Tile) -> usize {
        self.tiles.iter().filter(|t| **t == tile).count()
    }

    /// Fill a rectangle, clamped to the map.
    pub fn fill_rect(&mut self, x0: i32, y0: i32, w: i32, h: i32, tile: Tile) {
        if w <= 0 || h <= 0 {
            return;
        }
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                self.set(x, y, tile);
            }
        }
    }

    /// Nearest `wanted` tile by Manhattan distance. Ties resolve to the first
    /// tile in row-major order, so the choice is deterministic.
    pub fn find_nearest(&self, from: (i32, i32), wanted: Tile) -> Option<(i32, i32)> {
        let mut best: Option<((i32, i32), i32)> = None;
        for y in 0..self.height {
            for x in 0..self.width {
                if self.get(x, y) == Some(wanted) {
                    let distance = (x - from.0).abs() + (y - from.1).abs();
                    match best {
                        Some((_, known)) if known <= distance => {}
                        _ => best = Some(((x, y), distance)),
                    }
                }
            }
        }
        best.map(|(position, _)| position)
    }

    /// The nearest `wanted` tile that `owner` may use.
    ///
    /// A Keeper's rooms are its own, so a rival's researcher must walk to a
    /// seat in its own library rather than the human's. Tiles nobody has
    /// claimed count for `unclaimed_for`, the Keeper whose build orders raised
    /// them.
    pub fn find_nearest_usable(
        &self,
        from: (i32, i32),
        wanted: Tile,
        owner: u8,
        unclaimed_for: u8,
    ) -> Option<(i32, i32)> {
        let mut best: Option<((i32, i32), i32)> = None;
        for y in 0..self.height {
            for x in 0..self.width {
                if self.get(x, y) != Some(wanted) {
                    continue;
                }
                let tile_owner = self.owner(x, y);
                if tile_owner != owner && !(tile_owner == 0 && owner == unclaimed_for) {
                    continue;
                }
                let distance = (x - from.0).abs() + (y - from.1).abs();
                match best {
                    Some((_, known)) if known <= distance => {}
                    _ => best = Some(((x, y), distance)),
                }
            }
        }
        best.map(|(position, _)| position)
    }
}

/// One step from `from` toward `to`, breadth-first, with a fixed neighbour
/// order so paths are deterministic. When `allow_doors` is false, closed doors
/// are treated as walls (heroes must break them down).
pub fn path_step(
    grid: &Grid,
    from: (i32, i32),
    to: (i32, i32),
    allow_doors: bool,
) -> Option<(i32, i32)> {
    path_step_where(grid, from, to, |at| match grid.get(at.0, at.1) {
        Some(tile) if allow_doors => tile.is_walkable(),
        Some(tile) => tile.is_walkable_by_hero(),
        None => false,
    })
}

/// One step from `from` toward `to` for a walker of `side`.
///
/// A door is passable when `side` owns it and a wall otherwise, so the good
/// player's heroes walk through their own portcullis while the Keeper's
/// creatures cannot, and the Keeper's creatures pass its doors while heroes
/// must break them. A door with no record is left passable. The tile `to` is
/// always enterable, so a walker can take a step toward a door it means to
/// break down.
pub fn path_step_for(
    grid: &Grid,
    doors: &[Door],
    side: u8,
    from: (i32, i32),
    to: (i32, i32),
) -> Option<(i32, i32)> {
    path_step_where(grid, from, to, |at| {
        let Some(tile) = grid.get(at.0, at.1) else {
            return false;
        };
        if tile != Tile::Door {
            return tile.is_walkable();
        }
        match doors.iter().find(|door| door.at == at) {
            Some(door) => door.owner == side && !door.kind.blocks_everyone(),
            None => true,
        }
    })
}

fn path_step_where(
    grid: &Grid,
    from: (i32, i32),
    to: (i32, i32),
    passable: impl Fn((i32, i32)) -> bool,
) -> Option<(i32, i32)> {
    if from == to {
        return None;
    }
    let width = grid.width();
    let height = grid.height();
    let total = (width * height) as usize;
    let mut previous: Vec<Option<(i32, i32)>> = vec![None; total];
    let mut seen = vec![false; total];

    let start = (from.1 * width + from.0) as usize;
    seen[start] = true;
    let mut queue = VecDeque::new();
    queue.push_back(from);

    while let Some(current) = queue.pop_front() {
        if current == to {
            let mut cursor = current;
            loop {
                match previous[(cursor.1 * width + cursor.0) as usize] {
                    Some(step) if step == from => return Some(cursor),
                    Some(step) => cursor = step,
                    None => return None,
                }
            }
        }
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let next = (current.0 + dx, current.1 + dy);
            if next.0 < 0 || next.1 < 0 || next.0 >= width || next.1 >= height {
                continue;
            }
            let index = (next.1 * width + next.0) as usize;
            if seen[index] {
                continue;
            }
            if next != to && !passable(next) {
                continue;
            }
            seen[index] = true;
            previous[index] = Some(current);
            queue.push_back(next);
        }
    }
    None
}

/// Whether the wall tile at `at` borders ground another player owns.
///
/// The port's grid stores an owner byte on claimed floor and room tiles, so a
/// wall that touches another player's ground is the edge of that dungeon.
fn borders_other_player(grid: &Grid, at: (i32, i32), side: u8) -> bool {
    [
        (at.0 + 1, at.1),
        (at.0 - 1, at.1),
        (at.0, at.1 + 1),
        (at.0, at.1 - 1),
    ]
    .iter()
    .any(|(x, y)| {
        let owner = grid.owner(*x, *y);
        owner != 0 && owner != side
    })
}

/// One step toward `to`, digging rock out of the way. Imps never touch the
/// heart or the hero gate.
///
/// A rock tile in the way is worked exactly like an ordered dig: the step
/// subtracts `damage` from the wall's shipped `Terrain.kwd` health and the
/// tile only opens once that word reaches zero, so a travelling imp does not
/// phase through rock in a single step. Rock, gold and gem tiles are the
/// diggable kinds; walking onto gold or gems leaves the seam for a dig order.
///
/// Returns the new position and whether opening the tile broke into another
/// player's ground, which the caller counts as a wall breach.
pub fn burrow_step(
    grid: &mut Grid,
    from: (i32, i32),
    to: (i32, i32),
    side: u8,
    damage: u16,
) -> ((i32, i32), bool) {
    if from == to {
        return (from, false);
    }
    let dx = (to.0 - from.0).signum();
    let dy = (to.1 - from.1).signum();
    let candidates = if (to.0 - from.0).abs() >= (to.1 - from.1).abs() {
        [(from.0 + dx, from.1), (from.0, from.1 + dy)]
    } else {
        [(from.0, from.1 + dy), (from.0 + dx, from.1)]
    };

    for next in candidates {
        match grid.get(next.0, next.1) {
            None | Some(Tile::Heart) | Some(Tile::HeroGate) => continue,
            Some(Tile::Rock) => {
                if !grid.weaken_wall(next.0, next.1, damage.max(1)).unwrap_or(true) {
                    return (from, false);
                }
                let open = terrain_collapse(grid.terrain_code(next.0, next.1))
                    .unwrap_or(Tile::Dirt);
                grid.set(next.0, next.1, open);
                if open == Tile::Rock {
                    // A reinforced wall shed its facing and left rock: the imp
                    // stays beside it and works the next layer.
                    grid.set_terrain_code(next.0, next.1, 2);
                    return (from, false);
                }
                // The neighbours are what border the rival's ground, so read
                // the breach before the wall itself turns to dirt.
                let breached = borders_other_player(grid, next, side);
                return (next, breached);
            }
            Some(_) => return (next, false),
        }
    }
    (from, false)
}

/// Cost of stepping into a walkable tile on a hero's dig route.
const DIG_STEP_COST: u32 = 1;
/// Cost of a wall on a hero's dig route: roughly the swings one tile takes at
/// the heroes' digging rate.
const DIG_WALL_COST: u32 = 6;
/// Cost of a closed door on a hero's dig route: fewer swings than a wall, but
/// the door leg of the walk handles it first when it is reachable.
const DIG_DOOR_COST: u32 = 3;

/// Distance, in tiles of work, from every tile to `target` over ground a hero
/// can dig through.
///
/// Water and lava are impassable — a hero does not swim — so a route around a
/// moat has to be found, which greedy stepping cannot do. Walls are passable
/// at [`DIG_WALL_COST`], because a hero with no road breaks its way in. Tiles
/// are costed on entry, and the target itself costs nothing.
fn hero_dig_field(grid: &Grid, target: (i32, i32)) -> Vec<u32> {
    let width = grid.width();
    let height = grid.height();
    let total = (width * height) as usize;
    let mut dist = vec![u32::MAX; total];
    if grid.get(target.0, target.1).is_none() {
        return dist;
    }
    let index = |at: (i32, i32)| (at.1 * width + at.0) as usize;
    dist[index(target)] = 0;
    let mut queue: BinaryHeap<Reverse<(u32, (i32, i32))>> = BinaryHeap::new();
    queue.push(Reverse((0, target)));
    while let Some(Reverse((cost, at))) = queue.pop() {
        if cost > dist[index(at)] {
            continue;
        }
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let next = (at.0 + dx, at.1 + dy);
            let Some(tile) = grid.get(next.0, next.1) else {
                continue;
            };
            let step = match tile {
                Tile::Water | Tile::Lava => continue,
                Tile::Rock | Tile::Gold | Tile::Gems => DIG_WALL_COST,
                Tile::Door => DIG_DOOR_COST,
                _ => DIG_STEP_COST,
            };
            let total_cost = cost.saturating_add(step);
            if total_cost < dist[index(next)] {
                dist[index(next)] = total_cost;
                queue.push(Reverse((total_cost, next)));
            }
        }
    }
    dist
}

/// One step along a hero's dig route: the neighbour the field marks as closest
/// to the heart. A wall on the way is broken at `damage` and the step is taken
/// once it opens.
fn hero_route_step(
    grid: &mut Grid,
    field: &[u32],
    from: (i32, i32),
    damage: u16,
) -> Option<(i32, i32)> {
    let width = grid.width();
    let index = |at: (i32, i32)| (at.1 * width + at.0) as usize;
    let here = field.get(index(from)).copied().unwrap_or(u32::MAX);
    let mut best: Option<((i32, i32), u32)> = None;
    for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
        let next = (from.0 + dx, from.1 + dy);
        let Some(&cost) = field.get(index(next)) else {
            continue;
        };
        match grid.get(next.0, next.1) {
            None | Some(Tile::Water) | Some(Tile::Lava) => continue,
            _ => {}
        }
        if cost < here && best.map_or(true, |(_, best_cost)| cost < best_cost) {
            best = Some((next, cost));
        }
    }
    let (next, _) = best?;
    if grid.get(next.0, next.1) == Some(Tile::Rock) {
        if !grid.weaken_wall(next.0, next.1, damage.max(1)).unwrap_or(true) {
            // The rock holds; this turn is spent on it.
            return None;
        }
        let open = terrain_collapse(grid.terrain_code(next.0, next.1)).unwrap_or(Tile::Dirt);
        grid.set(next.0, next.1, open);
        if open == Tile::Rock {
            grid.set_terrain_code(next.0, next.1, 2);
            return None;
        }
    }
    Some(next)
}

/// The creature types available to the Keeper. Names are the shipped DK2
/// creature names; the statistics are FreeDKII's own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CreatureKind {
    /// Digs, mines and claims floor.
    Imp,
    /// Cheap melee brawler.
    Goblin,
    /// Cheap melee undead.
    Skeleton,
    /// Ranged caster.
    Warlock,
    /// Ranged archer.
    DarkElf,
    /// Ranged lightning caster.
    Mistress,
    /// Heavy melee.
    Troll,
    /// Mid-range fire breather.
    Salamander,
    /// Melee drainer that heals as it strikes.
    Vampire,
    /// Very heavy melee.
    BileDemon,
    /// Elite melee.
    BlackKnight,
    /// Elite ranged flyer.
    DarkAngel,
    /// The Horned Reaper.
    Horny,
}

impl CreatureKind {
    /// Every summonable creature, cheapest first.
    pub const ALL: [CreatureKind; 13] = [
        CreatureKind::Imp,
        CreatureKind::Goblin,
        CreatureKind::Skeleton,
        CreatureKind::Warlock,
        CreatureKind::DarkElf,
        CreatureKind::Mistress,
        CreatureKind::Troll,
        CreatureKind::Salamander,
        CreatureKind::Vampire,
        CreatureKind::BileDemon,
        CreatureKind::BlackKnight,
        CreatureKind::DarkAngel,
        CreatureKind::Horny,
    ];

    /// Maximum hit points at level 1.
    ///
    /// These are the shipped DK2 values, recovered from `Creatures.kwd`
    /// record offset `0x0F0C` (a `u16` in tenths) and verified against the
    /// published creature table for all thirteen Keeper creatures.
    pub fn base_hp(self) -> i32 {
        match self {
            CreatureKind::Imp => 50,
            CreatureKind::Goblin => 150,
            CreatureKind::Skeleton => 150,
            CreatureKind::Warlock => 100,
            CreatureKind::DarkElf => 100,
            CreatureKind::Mistress => 200,
            CreatureKind::Troll => 100,
            CreatureKind::Salamander => 150,
            CreatureKind::Vampire => 250,
            CreatureKind::BileDemon => 600,
            CreatureKind::BlackKnight => 400,
            CreatureKind::DarkAngel => 300,
            CreatureKind::Horny => 600,
        }
    }

    /// Damage per attack at level 1.
    ///
    /// Recovered from `Creatures.kwd` record offset `0x0F14` (`u16`, tenths);
    /// the stored 66.6 and 52.5 are the game's own truncations of 67 and 53.
    pub fn base_damage(self) -> i32 {
        match self {
            CreatureKind::Imp => 3,
            CreatureKind::Goblin => 17,
            CreatureKind::Skeleton => 28,
            CreatureKind::Warlock => 13,
            CreatureKind::DarkElf => 14,
            CreatureKind::Mistress => 48,
            CreatureKind::Troll => 13,
            CreatureKind::Salamander => 20,
            CreatureKind::Vampire => 67,
            CreatureKind::BileDemon => 53,
            CreatureKind::BlackKnight => 40,
            CreatureKind::DarkAngel => 84,
            CreatureKind::Horny => 70,
        }
    }

    /// Shipped payday wage in gold, recovered from `Creatures.kwd` offset
    /// `0x0F1C`. Zero-wage creatures (imps, skeletons, Horny) are free to keep.
    pub fn pay(self) -> u32 {
        match self {
            CreatureKind::Imp | CreatureKind::Skeleton | CreatureKind::Horny => 0,
            CreatureKind::Goblin | CreatureKind::Troll | CreatureKind::Salamander => 500,
            CreatureKind::Warlock
            | CreatureKind::DarkElf
            | CreatureKind::Mistress
            | CreatureKind::BileDemon => 600,
            CreatureKind::Vampire | CreatureKind::BlackKnight | CreatureKind::DarkAngel => 750,
        }
    }

    /// Shipped gold capacity, recovered from the `Creatures.kwd` record's word
    /// at `+0xF1E` (the block's definition field at `+0x69C`).
    ///
    /// Condition 37 compares the gold the creature carries with this capacity
    /// scaled by the level's gold row. Skeletons and Horny ship zero; a
    /// creature of either kind cannot satisfy a gold-held condition because
    /// any carried amount is infinitely more than nothing — the original
    /// would divide by zero, so the port treats the record as false.
    pub fn gold_capacity(self) -> u32 {
        match self {
            CreatureKind::Imp => 1400,
            CreatureKind::Goblin | CreatureKind::Troll | CreatureKind::Salamander => 5000,
            CreatureKind::Warlock
            | CreatureKind::DarkElf
            | CreatureKind::Mistress
            | CreatureKind::BileDemon => 6000,
            CreatureKind::Vampire | CreatureKind::BlackKnight | CreatureKind::DarkAngel => 7500,
            CreatureKind::Skeleton | CreatureKind::Horny => 0,
        }
    }

    /// Attack range in tiles.
    pub fn range(self) -> i32 {
        match self {
            CreatureKind::Warlock => 4,
            CreatureKind::DarkElf => 5,
            CreatureKind::Mistress => 3,
            CreatureKind::Salamander => 3,
            CreatureKind::DarkAngel => 4,
            _ => 1,
        }
    }

    /// The creature's three shipped spell slots, in the order
    /// `Creatures.kwd` stores them at record `+0xDC4`.
    ///
    /// Each slot names a 1-based `CreatureSpells.kwd` record and the creature
    /// level from which the slot opens: the Warlock's `[1,14,2]` at levels
    /// `[1,2,8]` is Fireball, Heal Creature, Firebomb; the Mistress's
    /// `[4,3,11]` at `[4,8,10]` is Lightning, Freeze, Hail Storm. Slots whose
    /// spell the port has no effect for are left out rather than given an
    /// invented effect, so the Imp (Haste, Teleport), the Vampire's Raise
    /// Dead, the Dark Elf's Knives, the Dark Angel's Skeleton Army and the
    /// Elven Archer's arrows do not appear. The Bile Demon's two gas rows and
    /// the Vampire's Slow do appear: the gas is shipped as a sleep (`Effects`
    /// row 66, `Snorring z's`) and Slow as a pace change whose shipped power
    /// carries both its percentage and its duration. The gas sleep's length is
    /// still port policy. The generic damaging rows Drain, Disruption and Reaper
    /// Fireball do appear where the shipped table slots them, because each
    /// one's damage is a shipped `Shots.kwd` value. What remains is what the
    /// caster AI can actually cast.
    pub fn spell_slots(self) -> &'static [SpellSlot] {
        match self {
            CreatureKind::Warlock => WARLOCK_SPELLS,
            CreatureKind::DarkElf => DARK_ELF_SPELLS,
            CreatureKind::Mistress => MISTRESS_SPELLS,
            CreatureKind::Salamander => SALAMANDER_SPELLS,
            CreatureKind::BileDemon => BILE_DEMON_SPELLS,
            CreatureKind::DarkAngel => DARK_ANGEL_SPELLS,
            CreatureKind::Vampire => VAMPIRE_SPELLS,
            CreatureKind::Horny => HORNY_SPELLS,
            _ => &[],
        }
    }

    /// The shipped walk speed, the definition word `+0x5B4`.
    ///
    /// The record copier `0x48A150` fills it from `Creatures.kwd` `+0xEB4`:
    /// it divides the row's dword by the level cadence (`0x48A304`) and keeps
    /// the low 16 bits, so the value is 12.12 tile units per engine turn. The
    /// freeze and speed handlers read the same field as the creature's base
    /// pace (`0x485010` restores it when a speed change ends), and the Imp's
    /// 1884 is 2.17 turns a tile.
    pub fn walk_speed(self) -> u32 {
        match self {
            CreatureKind::Imp => 1884,
            CreatureKind::BileDemon => 409,
            CreatureKind::Mistress
            | CreatureKind::DarkElf
            | CreatureKind::Goblin
            | CreatureKind::Vampire
            | CreatureKind::Skeleton
            | CreatureKind::DarkAngel => 716,
            CreatureKind::Warlock
            | CreatureKind::Troll
            | CreatureKind::Salamander => 614,
            CreatureKind::BlackKnight => 512,
            CreatureKind::Horny => 819,
        }
    }

    /// Ticks per tile of movement, from the shipped walk speed.
    ///
    /// A tile is [`TILE_UNITS`] of the same 12.12 units, so the engine needs
    /// `4096 / speed` turns for one; one turn is a quarter of a game second,
    /// or [`TICKS_PER_ENGINE_TURN`] port ticks. The quotient is rounded to the
    /// nearest tick, so the Imp's 1884 is 6.5 and the port walks it in 7.
    pub fn move_cooldown(self) -> u32 {
        ticks_per_tile(self.walk_speed())
    }

    /// Mana cost to summon.
    pub fn mana_cost(self) -> u32 {
        match self {
            // Attracting a creature is FreeDKII's stand-in for the original's
            // portal queues, so these are the costs on the 200000-mana
            // scale, not shipped values.
            CreatureKind::Imp => 2_000,
            CreatureKind::Goblin => 3_500,
            CreatureKind::Skeleton => 4_000,
            CreatureKind::Warlock => 6_000,
            CreatureKind::DarkElf => 5_500,
            CreatureKind::Mistress => 8_500,
            CreatureKind::Troll => 9_000,
            CreatureKind::Salamander => 9_500,
            CreatureKind::Vampire => 11_000,
            CreatureKind::BileDemon => 13_000,
            CreatureKind::BlackKnight => 16_000,
            CreatureKind::DarkAngel => 18_500,
            CreatureKind::Horny => 30_000,
        }
    }

    /// Chickens it takes to give this kind a square meal, from
    /// `Creatures.kwd` `+0xF4E` and printed by the Prima guide as
    /// `Chickens to Fill`.
    ///
    /// The byte is the hunger step the settings filler lands in `+0x66d`: one
    /// hunger period adds it to the creature's `HungerNeed`, the hungry check
    /// compares the counter with the same step, and `Make Hungry` adds one.
    /// **Zero switches the check off**, so the Imp, the undead (Skeleton and
    /// Vampire) and Horny never eat; their `health_per_chicken` is zero for
    /// the same reason. The shipped values for the Keeper's kinds are Goblin,
    /// Dark Elf and Salamander 1, Mistress, Warlock, Black Knight and Dark
    /// Angel 2, Troll 3 and Bile Demon 5.
    pub fn hunger_step(self) -> u8 {
        match self {
            CreatureKind::Imp
            | CreatureKind::Skeleton
            | CreatureKind::Vampire
            | CreatureKind::Horny => 0,
            CreatureKind::DarkElf | CreatureKind::Goblin | CreatureKind::Salamander => 1,
            CreatureKind::Mistress
            | CreatureKind::Warlock
            | CreatureKind::BlackKnight
            | CreatureKind::DarkAngel => 2,
            CreatureKind::Troll => 3,
            CreatureKind::BileDemon => 5,
        }
    }

    /// Fear threshold at level 1, from `Creatures.kwd` `+0xF10`.
    ///
    /// The definition fills `+0x696`; the panic check `FUN_0045df40` compares
    /// the creature's accumulated dread with this value scaled by the level
    /// curve (row 2). The Imp's 5 is the shipped minimum and the two skeletons'
    /// 30000 the maximum.
    pub fn fear(self) -> i32 {
        match self {
            CreatureKind::Imp => 5,
            CreatureKind::Goblin => 50,
            CreatureKind::Skeleton => 30_000,
            CreatureKind::Warlock => 50,
            CreatureKind::DarkElf => 50,
            CreatureKind::Mistress => 267,
            CreatureKind::Troll => 50,
            CreatureKind::Salamander => 113,
            CreatureKind::Vampire => 267,
            CreatureKind::BileDemon => 300,
            CreatureKind::BlackKnight => 533,
            CreatureKind::DarkAngel => 700,
            CreatureKind::Horny => 1_400,
        }
    }

    /// Threat at level 1, from `Creatures.kwd` `+0xF12`.
    ///
    /// The broadcast `FUN_0045d8f0` adds `threat / neighbours` to each nearby
    /// creature's dread, scaled by the level curve (row 3).
    pub fn threat(self) -> i32 {
        match self {
            CreatureKind::Imp => 2,
            CreatureKind::Goblin => 37,
            CreatureKind::Skeleton => 60,
            CreatureKind::Warlock => 20,
            CreatureKind::DarkElf => 20,
            CreatureKind::Mistress => 107,
            CreatureKind::Troll => 20,
            CreatureKind::Salamander => 45,
            CreatureKind::Vampire => 107,
            CreatureKind::BileDemon => 120,
            CreatureKind::BlackKnight => 213,
            CreatureKind::DarkAngel => 280,
            CreatureKind::Horny => 560,
        }
    }

    /// The shipped group-fear byte, `Creatures.kwd` record `+0xF03`.
    ///
    /// The definition filler `0x55f765`/`0x55f783` copies `+0xF02` and
    /// `+0xF03` into the creature settings block, and `0x48b214` copies the
    /// latter to definition `+0x67e`. `FUN_0045df40` runs its group check only
    /// when that byte is zero; among the forty-four shipped rows only the Imp
    /// carries zero, so only an Imp is frightened outright by another side's
    /// creature standing beside it. The values below are the shipped bytes,
    /// kept rather than reduced to a bool so a level override can differ.
    pub fn group_fear(self) -> u8 {
        match self {
            CreatureKind::Imp => 0,
            CreatureKind::Goblin => 3,
            CreatureKind::Skeleton => 3,
            CreatureKind::Warlock => 4,
            CreatureKind::DarkElf => 4,
            CreatureKind::Mistress => 1,
            CreatureKind::Troll => 2,
            CreatureKind::Salamander => 3,
            CreatureKind::Vampire => 1,
            CreatureKind::BileDemon => 2,
            CreatureKind::BlackKnight => 2,
            CreatureKind::DarkAngel => 1,
            CreatureKind::Horny => 1,
        }
    }

    /// Health one chicken restores, in whole hit points.
    ///
    /// All four eating paths heal by definition `+0x694`, which the settings
    /// copier fills from the `Creatures.kwd` word at `+0xF0E` (tenths of a hit
    /// point), capped by the missing health. Rounded to the nearest point that
    /// is the Prima guide's `Health/Chicken` column: Goblin, Salamander and
    /// Dark Angel 38, Warlock 13, Dark Elf and Mistress 25, Troll 8, Bile Demon
    /// 20, Black Knight 50; the Imp, Skeleton, Vampire and Horny do not eat, so
    /// their row is 0.
    pub fn health_per_chicken(self) -> i32 {
        match self {
            CreatureKind::Imp => 0,
            CreatureKind::Goblin => 38,
            CreatureKind::Skeleton => 0,
            CreatureKind::Warlock => 13,
            CreatureKind::DarkElf => 25,
            CreatureKind::Mistress => 25,
            CreatureKind::Troll => 8,
            CreatureKind::Salamander => 38,
            CreatureKind::Vampire => 0,
            CreatureKind::BileDemon => 20,
            CreatureKind::BlackKnight => 50,
            CreatureKind::DarkAngel => 38,
            CreatureKind::Horny => 0,
        }
    }

    /// Research points this kind banks each second while studying.
    ///
    /// The original's library tick (`0x475ce0`) reads the researcher's
    /// definition at `+0x6bb`; `FUN_0048a150` fills that field from the
    /// settings block `+0x12f8`, which `FUN_0055f170` copies from the
    /// creature's `Creatures.kwd` record at `+0xF08`, divided by the level's
    /// cadence word at record `+0x1182` (the `game+0x40` divisor, 4 in all
    /// 56 shipped levels) and raised to 1 when a nonzero value divides to
    /// zero. The shipped `+0xF08` skills are Skeleton 1, Warlock 5, Vampire
    /// 5 and Dark Angel 3; every other Keeper kind is 0, so only those four
    /// can research. Dividing by four and flooring at one leaves all four at
    /// one point per second at level 1; the library tick then multiplies it by
    /// the level's row 17 percentage, so a level-10 researcher banks seven.
    pub fn research_rate(self) -> u32 {
        match self {
            CreatureKind::Skeleton
            | CreatureKind::Warlock
            | CreatureKind::Vampire
            | CreatureKind::DarkAngel => 1,
            _ => 0,
        }
    }

    /// Experience a training room pays this kind on each update.
    ///
    /// The training tick `0x475f90` reads definition `+0x6b9`, which the
    /// settings copier fills with the `Creatures.kwd` word at `+0xF06`
    /// divided by the level cadence (4 in every shipped level), a nonzero
    /// value floored at one. The tick then scales it by level row 16, which
    /// is 100 % at every level, so the row's quarter is the award: Imp 7,
    /// Goblin 10, Skeleton 10, Warlock 7, Dark Elf 7, Mistress 5, Troll 7,
    /// Salamander 10, Vampire 7, Bile Demon 5, Black Knight 5, Dark Angel 5
    /// and Horny 3.
    pub fn training_rate(self) -> u32 {
        match self {
            CreatureKind::Imp => 7,
            CreatureKind::Goblin => 10,
            CreatureKind::Skeleton => 10,
            CreatureKind::Warlock => 7,
            CreatureKind::DarkElf => 7,
            CreatureKind::Mistress => 5,
            CreatureKind::Troll => 7,
            CreatureKind::Salamander => 10,
            CreatureKind::Vampire => 7,
            CreatureKind::BileDemon => 5,
            CreatureKind::BlackKnight => 5,
            CreatureKind::DarkAngel => 5,
            CreatureKind::Horny => 3,
        }
    }

    /// Manufacturing points this kind banks in a workshop each second.
    ///
    /// The workshop tick `0x475e50` reads definition `+0x6bd`, which the
    /// settings copier fills with the `Creatures.kwd` word at `+0xF0A`
    /// divided by the level cadence (4 in every shipped level), a nonzero
    /// value floored at one: the Bile Demon's 50 becomes 12 and the Troll's
    /// 60 becomes 15. The tick scales that by level row 18 and
    /// `FUN_004b9560` adds the result to the workshop's point word once every
    /// cadence ticks, so a worker adds three times its rate a second.
    pub fn manufacturing_rate(self) -> u32 {
        match self {
            CreatureKind::BileDemon => 12,
            CreatureKind::Troll => 15,
            _ => 0,
        }
    }

    /// Research needed before this creature can be summoned.
    pub fn research_tier(self) -> u32 {
        match self {
            CreatureKind::Imp
            | CreatureKind::Goblin
            | CreatureKind::Skeleton
            | CreatureKind::Warlock => 0,
            CreatureKind::DarkElf => 20,
            CreatureKind::Troll => 30,
            CreatureKind::Mistress => 40,
            CreatureKind::Salamander => 60,
            CreatureKind::Vampire => 80,
            CreatureKind::BileDemon => 100,
            CreatureKind::BlackKnight => 140,
            CreatureKind::DarkAngel => 180,
            CreatureKind::Horny => 250,
        }
    }

    /// A room this creature requires, if any.
    pub fn required_room(self) -> Option<RoomKind> {
        match self {
            CreatureKind::Vampire => Some(RoomKind::Graveyard),
            CreatureKind::DarkAngel => Some(RoomKind::Temple),
            CreatureKind::Horny => Some(RoomKind::CombatPit),
            _ => None,
        }
    }

    /// Display glyph.
    pub fn glyph(self) -> char {
        match self {
            CreatureKind::Imp => 'i',
            CreatureKind::Goblin => 'g',
            CreatureKind::Skeleton => 's',
            CreatureKind::Warlock => 'w',
            CreatureKind::DarkElf => 'e',
            CreatureKind::Mistress => 'm',
            CreatureKind::Troll => 't',
            CreatureKind::Salamander => 'a',
            CreatureKind::Vampire => 'v',
            CreatureKind::BileDemon => 'b',
            CreatureKind::BlackKnight => 'k',
            CreatureKind::DarkAngel => 'n',
            CreatureKind::Horny => 'Z',
        }
    }

    /// Display name.
    pub fn name(self) -> &'static str {
        match self {
            CreatureKind::Imp => "imp",
            CreatureKind::Goblin => "goblin",
            CreatureKind::Skeleton => "skeleton",
            CreatureKind::Warlock => "warlock",
            CreatureKind::DarkElf => "dark elf",
            CreatureKind::Mistress => "mistress",
            CreatureKind::Troll => "troll",
            CreatureKind::Salamander => "salamander",
            CreatureKind::Vampire => "vampire",
            CreatureKind::BileDemon => "bile demon",
            CreatureKind::BlackKnight => "black knight",
            CreatureKind::DarkAngel => "dark angel",
            CreatureKind::Horny => "horny",
        }
    }

    /// This creature's 1-based `Creatures.kwd` record, the id the trigger
    /// editor writes for a GUI button.
    pub fn kwd_index(self) -> u8 {
        match self {
            CreatureKind::Imp => 1,
            CreatureKind::BileDemon => 3,
            CreatureKind::Mistress => 4,
            CreatureKind::Warlock => 5,
            CreatureKind::DarkElf => 6,
            CreatureKind::Goblin => 7,
            CreatureKind::Vampire => 8,
            CreatureKind::Skeleton => 9,
            CreatureKind::Troll => 10,
            CreatureKind::Salamander => 11,
            CreatureKind::BlackKnight => 22,
            CreatureKind::DarkAngel => 23,
            CreatureKind::Horny => 27,
        }
    }

    /// The creature a `Creatures.kwd` record names, if the Keeper can have it.
    ///
    /// The shipped sacrifice table names records 12 to 24 as well — Firefly,
    /// Knight, Dwarf, Monk, Rogue — and those are heroes, not Keeper
    /// creatures, so they answer `None` here.
    pub fn from_kwd_index(index: u8) -> Option<CreatureKind> {
        CreatureKind::ALL
            .iter()
            .copied()
            .find(|kind| kind.kwd_index() == index)
    }

    /// Stable save token.
    pub fn token(self) -> &'static str {
        match self {
            CreatureKind::Imp => "imp",
            CreatureKind::Goblin => "goblin",
            CreatureKind::Skeleton => "skeleton",
            CreatureKind::Warlock => "warlock",
            CreatureKind::DarkElf => "darkelf",
            CreatureKind::Mistress => "mistress",
            CreatureKind::Troll => "troll",
            CreatureKind::Salamander => "salamander",
            CreatureKind::Vampire => "vampire",
            CreatureKind::BileDemon => "biledemon",
            CreatureKind::BlackKnight => "blackknight",
            CreatureKind::DarkAngel => "darkangel",
            CreatureKind::Horny => "horny",
        }
    }

    /// Parse a creature name, ignoring case, spaces and punctuation.
    pub fn parse(text: &str) -> Option<CreatureKind> {
        let key: String = text
            .chars()
            .filter(|c| !matches!(c, ' ' | '_' | '-' | '\t'))
            .collect::<String>()
            .to_ascii_lowercase();
        CreatureKind::ALL
            .iter()
            .copied()
            .find(|kind| kind.token() == key || kind.name().replace(' ', "") == key)
    }
}

/// What a creature is doing when it is not fighting.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Job {
    /// Nothing pressing; the creature waits for a task.
    Idle,
    /// Walking to, or using, a hatchery.
    Eat,
    /// Walking to, or using, a lair.
    Sleep,
    /// Walking to, or using, a training room.
    Train,
    /// Studying in a library.
    Research,
    /// Making traps and doors in a workshop.
    Manufacture,
    /// Fighting a hero.
    Fight,
    /// Giving up: walking to the portal to leave the dungeon.
    Leaving,
}

impl Job {
    /// Short label for tooltips and status lines.
    pub fn name(self) -> &'static str {
        match self {
            Job::Idle => "idle",
            Job::Eat => "eating",
            Job::Sleep => "sleeping",
            Job::Train => "training",
            Job::Research => "researching",
            Job::Manufacture => "manufacturing",
            Job::Fight => "fighting",
            Job::Leaving => "leaving",
        }
    }

    /// Stable save token.
    pub fn token(self) -> &'static str {
        match self {
            Job::Idle => "idle",
            Job::Eat => "eat",
            Job::Sleep => "sleep",
            Job::Train => "train",
            Job::Research => "research",
            Job::Manufacture => "manufacture",
            Job::Fight => "fight",
            Job::Leaving => "leaving",
        }
    }

    /// Parse a saved job token.
    pub fn parse(text: &str) -> Option<Job> {
        [
            Job::Idle,
            Job::Eat,
            Job::Sleep,
            Job::Train,
            Job::Research,
            Job::Manufacture,
            Job::Fight,
            Job::Leaving,
        ]
        .into_iter()
        .find(|job| job.token() == text)
    }
}

/// One of a creature's three shipped spell slots, with the level it opens
/// at, as `Creatures.kwd` stores it at record `+0xDC4`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SpellSlot {
    /// The `CreatureSpells.kwd` row this slot names.
    pub spell: CreatureSpell,
    /// Minimum creature level that may use the slot.
    pub level: u8,
    /// Shot cooldown from the slot's dword at entry `+0x10`, in 12.12 seconds.
    pub cooldown: u16,
}

impl SpellSlot {
    /// Ticks between casts of this slot, from the shipped 12.12 value.
    ///
    /// The engine runs twelve ticks per game second, so the fraction is
    /// multiplied by twelve and rounded up, with a nonzero slot never below
    /// one tick. The Warlock's 11345 is 2.77 s, or 34 ticks; the Mistress's
    /// 2170 is 0.53 s, or 7 ticks.
    pub fn cooldown_ticks(self) -> u32 {
        if self.cooldown == 0 {
            return 0;
        }
        ((u32::from(self.cooldown) * TICKS_PER_SECOND + 4095) / 4096).max(1)
    }
}

const WARLOCK_SPELLS: &[SpellSlot] = &[
    SpellSlot { spell: CreatureSpell::Fireball, level: 1, cooldown: 11_345 },
    SpellSlot { spell: CreatureSpell::HealCreature, level: 2, cooldown: 11_345 },
    SpellSlot { spell: CreatureSpell::Firebomb, level: 8, cooldown: 11_345 },
];
const DARK_ELF_SPELLS: &[SpellSlot] = &[
    SpellSlot { spell: CreatureSpell::Arrow, level: 1, cooldown: 6_021 },
    SpellSlot { spell: CreatureSpell::GuidedBolt, level: 8, cooldown: 6_021 },
];
const MISTRESS_SPELLS: &[SpellSlot] = &[
    SpellSlot { spell: CreatureSpell::Lightning, level: 4, cooldown: 2_170 },
    SpellSlot { spell: CreatureSpell::Freeze, level: 8, cooldown: 2_170 },
    SpellSlot { spell: CreatureSpell::HailStorm, level: 10, cooldown: 2_170 },
];
// The Bile Demon's shipped slots are Gas Cloud from level 4 and Gas Missile
// from level 8 (`Creatures.kwd` slot ids 5 and 6), both paced at 2744 (nine
// ticks). Both are modelled as its gas: the target sleeps for
// [`SLEEP_DURATION`] ticks. That is port policy - `Effects.kwd` row 66 is
// literally `Snorring z's`, so the gas is a sleep, but no shipped file holds
// its duration.
const BILE_DEMON_SPELLS: &[SpellSlot] = &[
    SpellSlot { spell: CreatureSpell::GasCloud, level: 4, cooldown: 2_744 },
    SpellSlot { spell: CreatureSpell::GasMissile, level: 8, cooldown: 2_744 },
];
const SALAMANDER_SPELLS: &[SpellSlot] = &[
    SpellSlot { spell: CreatureSpell::SalamanderSpit, level: 4, cooldown: 4_382 },
    SpellSlot { spell: CreatureSpell::SalamanderFireball, level: 8, cooldown: 4_382 },
];
// The Dark Angel's shipped rows are Disruption, `Dark Angel Hail Storm`
// (record 31, its own row beside the Mistress's record 11) and Skeleton Army at
// levels 4, 8 and 10. Skeleton Army has no modelled effect, so a level-10 Dark
// Angel keeps the Hail Storm, the last row the port can cast. The shipped
// cooldown word is 4505 on the first row and 0 on the other two, so the port
// gives all three the species' 4505 pace instead of casting every tick.
const DARK_ANGEL_SPELLS: &[SpellSlot] = &[
    SpellSlot { spell: CreatureSpell::Disruption, level: 4, cooldown: 4_505 },
    SpellSlot { spell: CreatureSpell::DarkAngelHailStorm, level: 8, cooldown: 4_505 },
];
// The Vampire's rows are Slow, Drain and Raise Dead at levels 4, 8 and 10.
// Slow holds the target at a quarter pace for [`SLOW_DURATION`] ticks: the
// shipped effect's own 20 power is both its percentage and its duration, and
// the engine clamps the percentage up to a quarter of the base speed.
const VAMPIRE_SPELLS: &[SpellSlot] = &[
    SpellSlot { spell: CreatureSpell::Slow, level: 4, cooldown: 2_990 },
    SpellSlot { spell: CreatureSpell::Drain, level: 8, cooldown: 2_990 },
];
// Horny carries one row, Reaper Fireball, open from level 1.
const HORNY_SPELLS: &[SpellSlot] =
    &[SpellSlot { spell: CreatureSpell::ReaperFireball, level: 1, cooldown: 2_539 }];

/// A `CreatureSpells.kwd` row whose shipped name names its caster.
///
/// The table has 39 rows and no creature column: the record's own id is the
/// low byte at `+0xE6`, its power the dword at `+0xC8`, and the rows
/// whose names begin with a creature's name (`Warlock Fireball`, `Mistress
/// Freeze`, ...) are that creature's spells. Rows with generic names (`Gas
/// Cloud`, `Slow`, `Drain`, ...) name no caster in themselves; the creature's
/// own slot table at `Creatures.kwd` `+0xDC4` does (`Vampire [8, 10, 20]`,
/// `Horny [38]`, `Dark Angel [19, 31, 22]`), so a generic row appears here
/// only where a shipped slot names it and its damage is in `Shots.kwd`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CreatureSpell {
    /// `Warlock Fireball`, record 1.
    Fireball,
    /// `Warlock Firebomb`, record 2.
    Firebomb,
    /// `Mistress Freeze`, record 3.
    Freeze,
    /// `Mistress Lightning`, record 4.
    Lightning,
    /// `Dark Elf Guided Bolt`, record 7.
    GuidedBolt,
    /// `Mistress Hail Storm`, record 11.
    HailStorm,
    /// `Dark Angel Hail Storm`, record 31.
    DarkAngelHailStorm,
    /// `Dark Elf Arrow`, record 12.
    Arrow,
    /// `Warlock Heal Creature`, record 14.
    HealCreature,
    /// `Dark Angel Firebomb`, record 35.
    DarkAngelFirebomb,
    /// `Salamander Fireball`, record 26.
    SalamanderFireball,
    /// `Salamander Spit`, record 39.
    SalamanderSpit,
    /// `Drain`, record 10.
    Drain,
    /// `Disruption`, record 19.
    Disruption,
    /// `Reaper Fireball`, record 38.
    ReaperFireball,
    /// `Gas Cloud`, record 5.
    GasCloud,
    /// `Gas Missile`, record 6.
    GasMissile,
    /// `Slow`, record 8.
    Slow,
    /// `Wizard Fireball`, record 25.
    WizardFireball,
    /// `Wizard Firebomb 1`, record 27.
    WizardFirebomb1,
    /// `Wizard Firebomb 2`, record 28.
    WizardFirebomb2,
    /// `Elf Archer Arrow`, record 24.
    ElfArcherArrow,
    /// `Elven Archer Guided Bolt`, record 30.
    ElvenArcherGuidedBolt,
    /// `Grenade`, record 9.
    Grenade,
    /// `Monk Heal Creature`, record 32.
    MonkHealCreature,
    /// `Fairy Lightning`, record 34.
    FairyLightning,
}

impl CreatureSpell {
    /// 1-based `CreatureSpells.kwd` record.
    pub fn record(self) -> u8 {
        match self {
            CreatureSpell::Fireball => 1,
            CreatureSpell::Firebomb => 2,
            CreatureSpell::Freeze => 3,
            CreatureSpell::Lightning => 4,
            CreatureSpell::GuidedBolt => 7,
            CreatureSpell::HailStorm => 11,
            CreatureSpell::DarkAngelHailStorm => 31,
            CreatureSpell::Arrow => 12,
            CreatureSpell::HealCreature => 14,
            CreatureSpell::SalamanderFireball => 26,
            CreatureSpell::DarkAngelFirebomb => 35,
            CreatureSpell::SalamanderSpit => 39,
            CreatureSpell::Drain => 10,
            CreatureSpell::Disruption => 19,
            CreatureSpell::ReaperFireball => 38,
            CreatureSpell::GasCloud => 5,
            CreatureSpell::GasMissile => 6,
            CreatureSpell::Slow => 8,
            CreatureSpell::WizardFireball => 25,
            CreatureSpell::WizardFirebomb1 => 27,
            CreatureSpell::WizardFirebomb2 => 28,
            CreatureSpell::ElfArcherArrow => 24,
            CreatureSpell::ElvenArcherGuidedBolt => 30,
            CreatureSpell::Grenade => 9,
            CreatureSpell::MonkHealCreature => 32,
            CreatureSpell::FairyLightning => 34,
        }
    }

    /// Display name, as the shipped row spells it.
    pub fn name(self) -> &'static str {
        match self {
            CreatureSpell::Fireball => "Warlock Fireball",
            CreatureSpell::Firebomb => "Warlock Firebomb",
            CreatureSpell::Freeze => "Mistress Freeze",
            CreatureSpell::Lightning => "Mistress Lightning",
            CreatureSpell::GuidedBolt => "Dark Elf Guided Bolt",
            CreatureSpell::HailStorm => "Mistress Hail Storm",
            CreatureSpell::DarkAngelHailStorm => "Dark Angel Hail Storm",
            CreatureSpell::Arrow => "Dark Elf Arrow",
            CreatureSpell::HealCreature => "Warlock Heal Creature",
            CreatureSpell::SalamanderFireball => "Salamander Fireball",
            CreatureSpell::DarkAngelFirebomb => "Dark Angel Firebomb",
            CreatureSpell::SalamanderSpit => "Salamander Spit",
            CreatureSpell::Drain => "Drain",
            CreatureSpell::Disruption => "Disruption",
            CreatureSpell::ReaperFireball => "Reaper Fireball",
            CreatureSpell::GasCloud => "Gas Cloud",
            CreatureSpell::GasMissile => "Gas Missile",
            CreatureSpell::Slow => "Slow",
            CreatureSpell::WizardFireball => "Wizard Fireball",
            CreatureSpell::WizardFirebomb1 => "Wizard Firebomb 1",
            CreatureSpell::WizardFirebomb2 => "Wizard Firebomb 2",
            CreatureSpell::ElfArcherArrow => "Elf Archer Arrow",
            CreatureSpell::ElvenArcherGuidedBolt => "Elven Archer Guided Bolt",
            CreatureSpell::Grenade => "Grenade",
            CreatureSpell::MonkHealCreature => "Monk Heal Creature",
            CreatureSpell::FairyLightning => "Fairy Lightning",
        }
    }

    /// The spell's own power, the shipped dword at record `+0xC8`.
    ///
    /// The `CreatureSpells.kwd` copier `0x5608a0` copies it to its object's
    /// `+0x118` (`0x5609b2`), and the spell-record builder `0x4ec440` moves
    /// that to the 70-byte spell record's `+0x1F` (`0x4ec62f`, guarded by the
    /// row's presence word at `+0x34`). The cast `0x490550` then writes the
    /// spell record's `+0x1F`/`+0x23` into the spawned shot's `+0x13C`/`+0x140`
    /// (`0x490777`), overwriting the shot definition's own `Data1`/`Data2`.
    /// So a creature spell deals its own number, not the `Shots.kwd` row's
    /// `+0x98`, and the same number is what the effect handlers read as
    /// `Data1`: the freeze timer `0x4a5150` multiplies it by the cadence, and
    /// the drain `0x4a6c30` reads it as a percentage.
    ///
    /// The port's economy never charges it, because the original spends
    /// nothing here: the field is the effect's magnitude, not a price.
    pub fn power(self) -> u32 {
        match self {
            CreatureSpell::Fireball | CreatureSpell::Lightning | CreatureSpell::GuidedBolt => 300,
            CreatureSpell::Firebomb | CreatureSpell::DarkAngelFirebomb => 600,
            CreatureSpell::Freeze => 10,
            CreatureSpell::HailStorm => 10,
            CreatureSpell::DarkAngelHailStorm => 12,
            CreatureSpell::Arrow => 300,
            CreatureSpell::HealCreature => 1000,
            CreatureSpell::SalamanderFireball => 225,
            CreatureSpell::SalamanderSpit => 150,
            CreatureSpell::Drain => 25,
            CreatureSpell::Disruption => 990,
            CreatureSpell::ReaperFireball => 300,
            CreatureSpell::GasCloud => 60,
            CreatureSpell::GasMissile => 100,
            CreatureSpell::Slow => 20,
            CreatureSpell::WizardFireball => 300,
            CreatureSpell::WizardFirebomb1 => 450,
            CreatureSpell::WizardFirebomb2 => 600,
            CreatureSpell::ElfArcherArrow => 225,
            CreatureSpell::ElvenArcherGuidedBolt => 150,
            CreatureSpell::Grenade => 60,
            CreatureSpell::MonkHealCreature => 1_000,
            CreatureSpell::FairyLightning => 600,
        }
    }

    /// Damage the spell's impact deals.
    ///
    /// A creature spell's shot is stamped with the spell record's power at
    /// cast time (`0x490777`, see [`CreatureSpell::power`]), and the generic
    /// impact path passes `-Data1` to `0x4a33f0`, so the amount is the shipped
    /// `+0xC8` dword: Fireball 300, Firebomb 600, Lightning 300, Guided Bolt
    /// 300, Arrow 300, Salamander Fireball 225, Dark Angel Firebomb 600,
    /// Salamander Spit 150, Disruption 990 and Reaper Fireball 300. The two
    /// Hail Storm rows are the exception: their `+0xC8` is 10 and 12, smaller
    /// than the 25 their `Shots.kwd` row carries, so the cloud the spell spawns
    /// is what deals the 25 and the port keeps that row's number. `Drain`
    /// reads `Data1` as a percentage instead of damage (see
    /// [`CreatureSpell::drains`]), and Freeze, Heal, the gas clouds and Slow are
    /// effect spells.
    pub fn damage(self) -> i32 {
        match self {
            CreatureSpell::Fireball
            | CreatureSpell::Lightning
            | CreatureSpell::GuidedBolt
            | CreatureSpell::Arrow
            | CreatureSpell::ReaperFireball => 300,
            CreatureSpell::Firebomb | CreatureSpell::DarkAngelFirebomb => 600,
            CreatureSpell::SalamanderFireball => 225,
            CreatureSpell::SalamanderSpit => 150,
            CreatureSpell::Disruption => 990,
            CreatureSpell::Drain => 25,
            CreatureSpell::HailStorm | CreatureSpell::DarkAngelHailStorm => 25,
            CreatureSpell::WizardFireball => 300,
            CreatureSpell::WizardFirebomb1 => 450,
            CreatureSpell::WizardFirebomb2 => 600,
            CreatureSpell::ElfArcherArrow => 225,
            CreatureSpell::ElvenArcherGuidedBolt => 150,
            CreatureSpell::Grenade => 60,
            CreatureSpell::FairyLightning => 600,
            CreatureSpell::Freeze
            | CreatureSpell::HealCreature
            | CreatureSpell::MonkHealCreature
            | CreatureSpell::GasCloud
            | CreatureSpell::GasMissile
            | CreatureSpell::Slow => 0,
        }
    }

    /// Health one heal restores: the shipped `+0xC8` power, 1000.
    ///
    /// `Warlock Heal Creature` (row 14) and `Monk Heal Creature` (row 32) both
    /// carry 1000, and the impact's `Modify Health` slot lands it on the target.
    pub fn heal_amount(self) -> i32 {
        if self.heals() {
            self.power() as i32
        } else {
            0
        }
    }

    /// Whether the spell mends its caster instead of striking a target.
    pub fn heals(self) -> bool {
        matches!(self, CreatureSpell::HealCreature | CreatureSpell::MonkHealCreature)
    }

    /// Whether the spell freezes its target.
    pub fn freezes(self) -> bool {
        self == CreatureSpell::Freeze
    }

    /// Ticks a freeze holds its target.
    ///
    /// The freeze handler `0x4a5150` multiplies the shot's `Data1` by the
    /// level cadence (`ds:0x6dd618`, shipped 4) and stores the product in the
    /// creature's freeze timer, so a creature cast freezes for the spell's own
    /// power in turns: Mistress Freeze's 10 is 40 turns, ten game seconds at
    /// the cadence (the Fairy row the port does not cast carries 15). On the
    /// port's clock that is [`CreatureSpell::power`] seconds.
    pub fn freeze_ticks(self) -> u32 {
        if self.freezes() {
            self.power() * TICKS_PER_SECOND
        } else {
            0
        }
    }

    /// Whether the spell is Bile Demon sleep gas. `Effects.kwd` row 66, the
    /// Gas Missile's effect, is `Snorring z's`, so the target sleeps.
    pub fn sleeps(self) -> bool {
        matches!(self, CreatureSpell::GasCloud | CreatureSpell::GasMissile)
    }

    /// Whether the spell is the Vampire's Slow.
    pub fn slows(self) -> bool {
        self == CreatureSpell::Slow
    }

    /// Whether the spell drains health from its target into its caster.
    ///
    /// Slot 35 of the shot-impact table (`0x4a6c30`) is `Drain`: it moves
    /// `Data1` percent of the caster's level-scaled health out of the target
    /// and into the caster, clamped to what the target still has. `Data1` is the
    /// spell record's power, so the shipped `Drain` row's `+0xC8` of 25 is the
    /// percentage; [`CreatureSpell::damage`] reports it as the amount, and it is
    /// never a flat hit.
    pub fn drains(self) -> bool {
        self == CreatureSpell::Drain
    }

    /// How much of the caster's health a drain moves, in percent of its
    /// level-scaled maximum. Zero for every other spell.
    pub fn drain_percent(self) -> i32 {
        if self.drains() {
            self.power() as i32
        } else {
            0
        }
    }
}

/// What a cast in flight is aimed at.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CastTarget {
    /// A hero, by stable id.
    Hero(u32),
    /// A creature of the caster's own Keeper, by stable id.
    Creature(u32),
    /// An enemy creature, by stable id.
    EnemyCreature(u32),
}

/// A cast the caster has issued but not yet released.
///
/// The engine keeps both halves on the creature: the action's slot index at
/// `+0x398` and its target thing at `+0x39c`, stamped by the action starter
/// `0x48e430`. `0x490550` spawns the shot only once
/// `now > creature+0x3a4 + row[+2]`, where `+0x3a4` is the tick the action was
/// issued and `row[+2]` the slot's 12.12 cooldown; [`Creature::spell_cooldown`]
/// counts that wait down.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cast {
    /// The slot's spell.
    pub spell: CreatureSpell,
    /// What the shot is aimed at.
    pub target: CastTarget,
}

/// The shipped value of the spell target picker's cone, from
/// `GlobalVariables.kwd` record 187, in degrees.
///
/// The picker `0x509080` seeds its best score with `cone * 0x800 / 0x168`
/// (`0x5090a1`..`0x5090c5`). The shipped global row carries 45, so the seed is
/// 256 of 4096: a thing is only eligible when `0x1000 - dot` is smaller than
/// that, which is about twenty degrees either side of the caster's facing. A
/// level's own `Variables.kld` overrides the row like any other rule - the
/// shipped `Sec` and `Secret2` maps set it to 0, which refuses every target -
/// and [`World::spell_cone`] carries the value in play.
pub const SPELL_TARGET_CONE: i32 = 45;

/// The wide squared-distance gate on the engine's thing lists, `0x5b000` in
/// 12.12 units: 91 tile-squared, just under 9.55 tiles.
pub const SPELL_TARGET_RANGE_SQUARED: i32 = 0x5b000 / 4096;

/// The tight squared-distance gate on the inner lists, `0x31000`: 49
/// tile-squared, exactly 7 tiles. `0x509080` refuses a thing when the sum is
/// at or past the gate (`jae`), so the port compares with `<`.
pub const SPELL_TARGET_NEAR_SQUARED: i32 = 0x31000 / 4096;

fn squared_distance(from: (i32, i32), to: (i32, i32)) -> i32 {
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    dx * dx + dy * dy
}

/// `0x50a480`, the bearing gate the picker runs before scoring a candidate.
///
/// It takes the direction from the caster to the candidate (`0x6500d4`), folds
/// it into the caster's facing by a half turn, and accepts only
/// `facing - 0x155 .. facing + 0x155` of the 2048-unit circle - about sixty
/// degrees either side (`0x50a4bd`..`0x50a4ef`). The port compares the same
/// window with whole numbers: `|cross|^2 < 3 * dot^2` with `dot > 0` is exactly
/// `-60 < angle < 60` degrees.
fn ahead_of_facing(from: (i32, i32), facing: (i32, i32), at: (i32, i32)) -> bool {
    let dir = (at.0 - from.0, at.1 - from.1);
    let dot = facing.0 * dir.0 + facing.1 * dir.1;
    let cross = facing.0 * dir.1 - facing.1 * dir.0;
    dot > 0 && cross * cross < 3 * dot * dot
}

/// `0x449e70(from, to, 0, 1)`: the engine walks the cells between the two
/// 16.16 points and asks `0x449d20` about each.
///
/// That query reads a second, byte-per-cell map the level keeps beside its
/// 16-byte cell table, at `[level+0x18] + 4`: width at `+4`, height at `+8`,
/// one byte per cell at `+0xc`. Three facts about that byte are pinned. Bit
/// `0x8` of the low nibble is the cell's "blocks the walk" flag - `0x449d20`
/// refuses the cell on it (`test byte[cell],0x8` at `0x449d43`) before it looks
/// at any thing, and `0x8` is the only bit that changes a walk decision:
/// the tile writer `0x448a40` stores codes 0, `8`, `1`, `3`, the creature hook
/// `0x49d590` ors `0x4` and `0x2` on, the occupancy accessor `0x4c7b60` masks
/// only `0xf0`, and the pathing notification `0x4c4970` applies no mask. Codes
/// `1` and `3` are the water and lava cells - bit `0x80` of `+0x17b` is set
/// only on `Terrain.kwd` row 4, Water, and bit `0x100` only on row 5, Lava -
/// and the only whole-byte comparison, in the magic-shot line walker
/// `FUN_004a8c00` at `0x4a8e69`, tests for `4`, so neither can change a walk.
/// `0x2` and `0x4` are read, but never for a walk: the lighting pass calls
/// `0x4bec70` through `[0x6935c0]`, and that predicate rejects an edge on the
/// cell's `0x8`, its owner nibble, `0x2`, `0x4` and its liquid code. The port
/// has no per-cell lighting, so it models none of those bits.
/// The high nibble is the
/// occupant's owner number: `0x4a75f0` reads `[[thing+0x2a]+0x1000]` straight
/// into a comparison with a player index (`0x4a760a`..`0x4a7617`), and `+0x2a`
/// is the owner pointer kept beside the owner id at `+0x28` (`0x4ab7a0` stores
/// both from a 16-bit id in the table at `0x6d95c8`; `0x4ab8b0` clears both).
/// Those ids resolve to the seven player records the player manager allocates
/// (`0x4b80f0`: 7 x `0x1029` bytes at `[manager+0xa]`), and its constructor
/// writes the 1-based number into `+0x1000` of each (`0x4b8192`), so a real
/// owner's nibble is 1..7. A creature stores that byte shifted
/// up by four bits, so the nibble also answers "is a creature here":
/// `0x4c7b60` returns `(byte & 0xf0) != 0`, and both `0x44b430` (the "creature
/// at (x, y)" lookup) and the area scan `0x4490c0` answer "nothing here"
/// without reading the thing chain when it is zero. The resting `8` the level
/// constructor leaves has a zero high nibble, so an empty cell reads as
/// unoccupied. Neither field is the `.kld` tile's own flag byte: the shipped
/// maps write only 1..7 there, so bit `0x8` is never set in the file and the
/// byte is runtime state built from the map, not a file column.
///
/// The map is written through two setters on that object: `0x4c7a70` stores
/// and then notifies `0x4c4970`, so the pathing map can follow the change, and
/// `0x4c7ab0` stores silently; `0x4c7980` allocates the byte array and zeroes
/// it. Three callers supply every byte. The level constructor `0x447fa0`
/// writes `8` into every cell (`0x447ffa`) before anything is carved, so
/// "blocks the walk" is the resting state. Placing a map thing rewrites the
/// byte from the thing's `+0x17b` bits (`0x448a40`..`0x448a83`): bit 0 gives
/// `8`, bit `0x80` gives `1`, bit `0x100` gives `3`, and the level flag
/// `[level+0x62b9] & 0x40` picks the silent setter over the notifying one. A
/// creature owns its cell on spawn and despawn (`0x49d590`, called from the
/// constructor at `0x49c077` and the `Things.kld` path at `0x49d4c7`): with a
/// nonzero argument it stores `[[creature+0x2a]+0x1000] << 4`, ors `0x4` when
/// `[class+0x8b] & 0x40` or `[creature+0x110]` is set, and ors `0x2` when
/// `0x449b50` answers yes; with a zero argument it writes `0` over a cell whose
/// high nibble is set, and `0x49d660` later toggles just bit `0x4` as
/// `[creature+0x110]` comes and goes.
///
/// Past the cell flag the query walks the thing chain on the cell (`0x44b430`
/// asks the level's `[+0x1d8](x, y)` for the 16-byte cell record, takes the
/// word at its `+0` as the handle, then follows the `+0xc` link through the
/// table at `0x6d95c8`) and stops the line on a
/// class-4 thing (`[thing+0x12]`) whose class record byte `[thing+0xf6]+0x8b`
/// carries `0x40`. That byte is a per-class trait byte - `0x20` and `0x80` are
/// tested elsewhere - and `0x40` is pinned to the behaviour rather than to a
/// name: `0x44b4f0` replaces its per-shape footprint test with a plain
/// `<= 0x1800` (1.5-tile) radius when the bit is set, and `0x4ac370` refuses
/// to treat such a creature as an ordinary critter, and the constructor
/// branches on it (`0x49bffb`) to pick the `+0x36` or `+0x6c` footprint block.
/// No shipped creature can carry it. The class record is built with the byte
/// cleared, inside the `0x8a`..`0x96` block the loader zeroes (`0x4ed0b5`),
/// and nothing in the image sets bit `0x40` on a `+0x8b` byte: no instruction
/// ors it, and the only other stores to that offset belong to path records,
/// which keep coordinates there (`0x4f0fa2`..`0x4f658f`). `line_is_clear`
/// therefore ignores creatures entirely, as the original does for shipped
/// data, and still blocks undug rock and closed doors. The caster's and the
/// target's own cells are not tested, since both stand on them.
fn line_is_clear(grid: &Grid, from: (i32, i32), to: (i32, i32)) -> bool {
    let (mut x, mut y) = from;
    let dx = (to.0 - from.0).abs();
    let dy = (to.1 - from.1).abs();
    let step_x = if from.0 < to.0 { 1 } else { -1 };
    let step_y = if from.1 < to.1 { 1 } else { -1 };
    let mut error = dx - dy;
    while (x, y) != to {
        let walk = 2 * error;
        if walk > -dy {
            error -= dy;
            x += step_x;
        }
        if walk < dx {
            error += dx;
            y += step_y;
        }
        if (x, y) == to {
            break;
        }
        match grid.get(x, y) {
            Some(Tile::Rock) | Some(Tile::Door) => return false,
            None => return false,
            _ => {}
        }
    }
    true
}

/// The engine's alignment score for one point: `0x1000` minus the cosine
/// between the facing and the direction to the point, in 12.12 units.
///
/// `0x509080` normalises both vectors to 12.12 (`0x50913d`..`0x50918f`) and
/// subtracts their dot product from `0x1000` (`0x509317`..`0x50932b`), so a
/// lower score is straighter ahead. A degenerate direction scores `0x1000`,
/// which no cone beats.
fn facing_score(from: (i32, i32), facing: (i32, i32), to: (i32, i32)) -> i32 {
    let dot = match (unit_12(facing), unit_12((to.0 - from.0, to.1 - from.1))) {
        (Some(facing), Some(to)) => ((facing.0 * to.0 + facing.1 * to.1) / 4096) as i32,
        _ => 0,
    };
    0x1000 - dot
}

/// One direction in the engine's 12.12 fixed point, or `None` for zero length.
///
/// `0x509080` normalises in 16.16 and keeps four bits of the length beyond the
/// tile grid: it squares the direction, shifts the square left by four
/// (`0x50915e`), takes the root and shifts the root back right by four
/// (`0x50916f`), then divides the shifted components by it, so one tile
/// normalises to `0x1000`. The port writes the same thing in tile units -
/// `isqrt((x*x + y*y) << 16)` and `(x << 20) / length` - because flooring the
/// length to whole tiles made short diagonals read straighter than they are:
/// `(5, 4)` scored 683 and slipped inside a cone the engine keeps it out of,
/// while the engine's length gives 898. The engine's root `0x650060` is a
/// bit-scan and table estimate that rounds (`(3, 2)` has length 923, not 922),
/// so the port rounds the root too.
fn unit_12(vector: (i32, i32)) -> Option<(i64, i64)> {
    let (x, y) = (i64::from(vector.0), i64::from(vector.1));
    let length = rounded_sqrt(((x * x + y * y) as u64) << 16) as i64;
    (length > 0).then(|| ((x << 20) / length, (y << 20) / length))
}

/// `0x650060` to the nearest integer; its table estimate rounds up when the
/// next root is closer than the floor.
fn rounded_sqrt(value: u64) -> u64 {
    let root = integer_sqrt(value);
    let above = (root + 1) * (root + 1) - value;
    let below = value - root * root;
    if above < below {
        root + 1
    } else {
        root
    }
}

fn integer_sqrt(value: u64) -> u64 {
    let mut root = 0;
    while (root + 1) * (root + 1) <= value {
        root += 1;
    }
    root
}

/// The engine's target pick: the eligible thing with the lowest
/// [`facing_score`], keeping the earlier one on a tie, since `0x50932b` only
/// replaces the best on a strictly smaller score.
///
/// Things outside the cone are skipped, and `None` means the caster starts no
/// action at all (`0x508e0c` jumps past the action starter).
fn pick_along_facing<I>(
    cone: i32,
    from: (i32, i32),
    facing: (i32, i32),
    candidates: I,
) -> Option<u32>
where
    I: IntoIterator<Item = (u32, (i32, i32))>,
{
    pick_along_facing_with(
        cone,
        from,
        facing,
        candidates.into_iter().map(|(id, at)| (id, at, ())),
    )
    .map(|(id, ())| id)
}

/// [`pick_along_facing`] with a caller's tag carried back beside the winner.
///
/// The engine's picker scores every eligible thing alike; only the friend/foe
/// test differs between a hero and a rival Keeper's creature, so the port needs
/// to know which namespace the winning id came from.
fn pick_along_facing_with<I, T>(
    cone: i32,
    from: (i32, i32),
    facing: (i32, i32),
    candidates: I,
) -> Option<(u32, T)>
where
    I: IntoIterator<Item = (u32, (i32, i32), T)>,
{
    let seed = cone * 0x800 / 0x168;
    let mut best: Option<(i32, u32, T)> = None;
    for (id, at, tag) in candidates {
        if !ahead_of_facing(from, facing, at) {
            continue;
        }
        let score = facing_score(from, facing, at);
        if score >= seed {
            continue;
        }
        if best.as_ref().map_or(true, |(known, _, _)| score < *known) {
            best = Some((score, id, tag));
        }
    }
    best.map(|(_, id, tag)| (id, tag))
}

/// A creature loyal to the Keeper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Creature {
    /// Stable id.
    pub id: u32,
    /// Type.
    pub kind: CreatureKind,
    /// The `Players.kld` id of the Keeper that owns it: zero for the human
    /// Keeper, and the level's own id for a rival computer Keeper placed by
    /// its author.
    pub owner: u8,
    /// The `Triggers.kld` condition this creature's own tree starts at: the
    /// `Things.kld` keeper-creature record's word at +24, stored as the
    /// behaviour's `TriggerRoot` (`+0x418`). Zero runs no tree. The original's
    /// creature update calls `FUN_00491b30` with this root every tick, so its
    /// top-layer actions run with the creature as their subject.
    pub trigger: u16,
    /// Tile.
    pub at: (i32, i32),
    /// The direction this creature last faced, as a step vector in tiles.
    ///
    /// The engine keeps a facing at `+0xf3` as a 16-bit angle on a 2048-step
    /// circle - `0x200` is a quarter turn - and `0x509080` builds the look
    /// direction as `(sin yaw, -cos yaw)`, so angle 0 is north and `0x200`
    /// east. The creature constructor `0x49bf10` writes `0x200` into `+0xf3`
    /// when its flag byte is zero and 0 for any other value, and the
    /// `Things.kld` spawn path `0x4ad3e8` passes `1`, so a map-placed creature
    /// starts on angle 0; the records carry no angle to read. The port has no
    /// 16-bit angle, so it stores the direction at the grid's resolution: a
    /// creature turns to the way it walks and to the hero it engages, and a
    /// cast aims along this vector rather than at a freshly looked-up hero.
    /// Storing the step and not the angle loses nothing either gate reads:
    /// both are homogeneous in the facing. `0x50a480` compares `cross^2` with
    /// `3 * dot^2`, and `0x509080` divides by the normalised length, so any
    /// positive multiple of a step names the same ray as the unit vector the
    /// angle word's sine and cosine tables build.
    pub facing: (i32, i32),
    /// Current hit points.
    pub hp: i32,
    /// Experience; level is derived from it.
    pub xp: u32,
    /// The level's percentage curves, copied at spawn.
    pub curves: LevelCurves,
    /// Heroes this creature has killed.
    pub kills: u32,
    /// Ticks until the next attack.
    pub cooldown: u32,
    /// Ticks until the next move.
    pub move_cooldown: u32,
    /// Hunger, 0 to 100. High hunger sends the creature to a hatchery.
    pub hunger: u8,
    /// Fatigue, 0 to 100. High fatigue sends the creature to a lair.
    pub fatigue: u8,
    /// Current autonomous job.
    pub job: Job,
    /// Ticks left stunned after being dropped; imps are never stunned when
    /// dropped.
    pub stun: u8,
    /// Ticks left frozen by a freeze trap (`FreezeTimer`, `+0x446`). A frozen
    /// creature neither moves nor fights, and takes a quarter more damage.
    pub frozen: u32,
    /// Ticks until this creature can cast its next `CreatureSpells.kwd` spell,
    /// or until the cast it has already issued leaves its hand.
    pub spell_cooldown: u32,
    /// The cast this creature has issued and is still winding up. The engine's
    /// action 16 holds the same slot and target until the slot's cooldown has
    /// run out from issue (`0x490550`), so the shot lands then, not at once.
    pub casting: Option<Cast>,
    /// Where the level script has ordered this creature to go.
    pub objective: Option<(i32, i32)>,
    /// Loyalty, 0 to 100. Unpaid paydays drive it down; a creature at zero
    /// morale leaves the dungeon.
    pub morale: u8,
    /// Ticks left fleeing from a fear trap or from dread.
    pub fear: u32,
    /// Consecutive dread checks this creature has failed, 0 to 3.
    ///
    /// `creature+0x51b` in the original. `FUN_0045df40` increments it when the
    /// creature's sampled dread exceeds its level-scaled fear threshold and
    /// resets it to zero otherwise, then clamps it: 0 above 5, 3 above 3. A
    /// creature at 3 is what the rest of the engine treats as scared. The Imp
    /// alone has the shipped group-fear byte `+0x67e` of zero, so it jumps
    /// straight to 3 when another side's thing stands next to it.
    pub panic: u8,
    /// Ticks left slowed by a Vampire's Slow. A slowed creature walks at a
    /// quarter pace, the shipped effect's floor.
    pub slow: u32,
    /// Gold dropped on it as a treat. It pays its own wage out of this
    /// before the treasury is asked, which is the manual's "paid in
    /// advance" (7.6.2.3).
    pub purse: u32,
    /// Waiting in the temple as a sacrifice. The original holds such
    /// creatures in the Temple's FIFO queue (`room+0x58`) and three item
    /// slots (`room+0x49`); FreeDKII keeps the creature itself so the player
    /// can always lift it back out.
    pub sacrificing: bool,
}

impl Creature {
    /// Level from experience, 1 to [`MAX_LEVEL`].
    ///
    /// Ten is the original's ceiling too: the level-up method at `0x483630`
    /// compares the level byte with 10 and returns without touching it.
    pub fn level(&self) -> u32 {
        let mut level = 1;
        while level < MAX_LEVEL && self.xp >= self.curves.total_xp_for(level + 1) {
            level += 1;
        }
        level
    }

    /// Maximum hit points at the current level.
    pub fn max_hp(&self) -> i32 {
        self.max_hp_at(self.level())
    }

    /// Maximum hit points at an arbitrary level, 1 to [`MAX_LEVEL`].
    ///
    /// Level 1 is the definition's health (`def + 0x692`, e.g. `0x407b9c`);
    /// every higher level multiplies it by the percentage at
    /// `settings + 0xe1 + 2 * level` and divides by 100 (`0x407bb5`). The
    /// shipped row 1 of `GlobalVariables.kwd` climbs from 125 % at level 2 to
    /// 600 % at level 10, so a creature's maximum hit points grow with it;
    /// a level file may override any cell.
    pub fn max_hp_at(&self, level: u32) -> i32 {
        (self.kind.base_hp() * self.curves.health_percent(level) as i32 / 100).max(1)
    }

    /// The dread this creature must exceed before it panics.
    ///
    /// `FUN_0045df40` reads definition `+0x696` at level 1 and multiplies it
    /// by the level cell at `+0xf3` otherwise; [`Creature::curves`] carries
    /// both shipped rows, so the same product is available here.
    pub fn fear_threshold(&self) -> i32 {
        self.kind.fear() * self.curves.fear_percent(self.level()) as i32 / 100
    }

    /// The threat this creature broadcasts, scaled to its level by the
    /// shipped row 3 (`+0x105` in the original's table).
    pub fn threat(&self) -> i32 {
        self.kind.threat() * self.curves.threat_percent(self.level()) as i32 / 100
    }

    /// Add experience, the way `0x4501b0` does.
    ///
    /// That function adds to the creature's ExperiencePoints (`+0x3fe`) and,
    /// when the total reaches the threshold for its level, levels it up **once**
    /// and then zeroes the counter — so a single grant is never worth two
    /// levels and the surplus above the threshold is thrown away. The level-up
    /// itself (`0x483630`) keeps the creature's *fraction* of the health bar:
    /// it takes `floor(health * 4096 / max_hp_at(level))` as a 12-bit ratio
    /// (`FUN_0043ab00` is `(this << 12) / divisor`), multiplies the new level's
    /// maximum by it and truncates again (`FUN_0042f650` is `(a * b) >> 12`),
    /// applying the difference through the health entrance. Returns the number
    /// of levels gained, which is never more than one.
    pub fn add_xp(&mut self, amount: u32) -> u32 {
        let before = self.level();
        self.xp = self.xp.saturating_add(amount);
        if self.level() <= before {
            return 0;
        }
        let level = (before + 1).min(MAX_LEVEL);
        self.xp = self.curves.total_xp_for(level);
        let old_max = self.max_hp_at(before);
        if old_max > 0 && self.hp > 0 {
            let ratio = ((self.hp as i64) << 12) / old_max as i64;
            self.hp = ((ratio * self.max_hp_at(level) as i64) >> 12) as i32;
        }
        level - before
    }

    /// Damage per attack.
    ///
    /// `FUN_00483bc0` scales the definition's `+0x69a` by the percentage at
    /// `settings + 0x129 + 2 * level`. Shipped row 5 of `GlobalVariables.kwd`
    /// climbs from 100 at level 1 to 105, 110, 115, 120, 130, 140, 150, 180 and
    /// 250, so a level-10 creature hits for two and a half times its table
    /// damage.
    pub fn damage(&self) -> i32 {
        (self.kind.base_damage() * self.curves.damage_percent(self.level()) as i32 / 100).max(1)
    }

    /// Gold this creature can carry, the denominator of condition 37.
    ///
    /// Level 1 uses the definition's shipped capacity; higher levels scale it
    /// by the level's gold row (`settings + 0x13b + 2 * level`). Zero means the
    /// creature cannot hold gold at all.
    pub fn gold_capacity(&self) -> u32 {
        let base = self.kind.gold_capacity();
        let level = self.level();
        if level <= 1 {
            return base;
        }
        base.saturating_mul(self.curves.gold_percent(level)) / 100
    }

    /// Gold carried as a percentage of capacity, the number condition 37
    /// compares. `None` when the creature cannot carry gold, which the
    /// original would answer by dividing by zero.
    pub fn gold_held_percent(&self) -> Option<u32> {
        let capacity = self.gold_capacity();
        if capacity == 0 {
            return None;
        }
        Some(self.purse.saturating_mul(100) / capacity)
    }

    /// Call a creature new: level 1, full health.
    pub fn new(id: u32, kind: CreatureKind, at: (i32, i32)) -> Creature {
        Creature {
            id,
            kind,
            owner: 0,
            trigger: 0,
            at,
            // The map spawn path leaves the engine's facing word on angle 0,
            // which `0x509080` reads as north.
            facing: (0, -1),
            hp: kind.base_hp(),
            xp: 0,
            curves: LevelCurves::default(),
            kills: 0,
            cooldown: 0,
            move_cooldown: 0,
            hunger: 20,
            fatigue: 10,
            job: Job::Idle,
            stun: 0,
            frozen: 0,
            spell_cooldown: 0,
            casting: None,
            objective: None,
            morale: STARTING_MORALE,
            fear: 0,
            panic: 0,
            slow: 0,
            purse: 0,
            sacrificing: false,
        }
    }

    /// Whether this creature belongs to another Keeper. Zero is the human
    /// Keeper, so saves and tests that never set an owner stay the player's.
    pub fn is_rival(&self, keeper: u8) -> bool {
        self.owner != 0 && self.owner != keeper
    }

    /// Apply the original's drop stun. Imps pick themselves up at once;
    /// heavy creatures take longest.
    pub fn drop_stun(&mut self) {
        self.stun = match self.kind {
            CreatureKind::Imp => 0,
            CreatureKind::BileDemon => 36,
            CreatureKind::BlackKnight | CreatureKind::DarkAngel => 26,
            CreatureKind::Horny => 20,
            _ => 14,
        };
        self.job = Job::Idle;
        self.cooldown = self.stun as u32;
        self.move_cooldown = self.stun as u32;
    }

    /// Take damage, the way `FUN_004a98b0` applies a negative amount.
    ///
    /// Only creatures scale: the amount is multiplied by a factor over 128
    /// ([`DAMAGE_SCALE`]), and a frozen creature uses
    /// [`FROZEN_DAMAGE_SCALE`] instead. The exe also halves an armoured or
    /// possessed creature's damage and shifts a Combat Pit fighter's, which
    /// FreeDKII has no state for yet, so those stay recorded rather than
    /// guessed here. A creature that is already down takes nothing more, and
    /// the result is clamped at zero instead of carrying the overkill.
    pub fn take_damage(&mut self, amount: i32) -> i32 {
        if amount <= 0 || self.hp <= 0 {
            return self.hp;
        }
        let scale = if self.frozen > 0 {
            FROZEN_DAMAGE_SCALE
        } else {
            DAMAGE_SCALE
        };
        self.hp = (self.hp - scale * amount / DAMAGE_SCALE).max(0);
        self.hp
    }
}

/// Hero types the forces of good send against you.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HeroKind {
    /// Basic soldier.
    Guard,
    /// Fast, lightly armed.
    Thief,
    /// Tough infantry.
    Dwarf,
    /// Ranged archer.
    ElvenArcher,
    /// Armoured knight.
    Knight,
    /// Healer.
    Monk,
    /// Ranged wizard.
    Wizard,
    /// Fragile flyer.
    Fairy,
    /// Huge melee brute.
    Giant,
    /// Elite knight.
    BlackKnight,
    /// Small flyer that casts from a distance.
    Firefly,
    /// Lightly armed skirmisher.
    Rogue,
    /// A hero transformed by the Chicken spell.
    Chicken,
}

// The hero rows at `Creatures.kwd +0xDC4`, in shipped order: spell id,
// minimum level and the 12.12 cooldown. Only the rows the port can carry out
// are listed; see [`HeroKind::spell_slots`].
const WIZARD_SPELLS: [SpellSlot; 3] = [
    SpellSlot { spell: CreatureSpell::WizardFireball, level: 1, cooldown: 11_345 },
    SpellSlot { spell: CreatureSpell::WizardFirebomb1, level: 4, cooldown: 11_345 },
    SpellSlot { spell: CreatureSpell::WizardFirebomb2, level: 8, cooldown: 11_345 },
];
const ELVEN_ARCHER_SPELLS: [SpellSlot; 3] = [
    SpellSlot { spell: CreatureSpell::ElfArcherArrow, level: 1, cooldown: 2_867 },
    SpellSlot { spell: CreatureSpell::ElvenArcherGuidedBolt, level: 4, cooldown: 2_867 },
    SpellSlot { spell: CreatureSpell::Grenade, level: 8, cooldown: 2_867 },
];
const MONK_SPELLS: [SpellSlot; 1] =
    [SpellSlot { spell: CreatureSpell::MonkHealCreature, level: 1, cooldown: 3_563 }];
const FAIRY_SPELLS: [SpellSlot; 1] =
    [SpellSlot { spell: CreatureSpell::FairyLightning, level: 4, cooldown: 4_096 }];

impl HeroKind {
    /// The `Creatures.kwd` record this hero uses.
    ///
    /// The sacrifice recipes name heroes by these records: Firefly 12, Knight
    /// 13, Dwarf 14, Giant 15, Wizard 16, Elven Archer 17, Thief 18, Monk 19,
    /// Fairy 20, Black Knight 22, Rogue 24 and Guard 25. `Chicken` is a spell
    /// form, not a record.
    pub fn kwd_index(self) -> u8 {
        match self {
            HeroKind::Guard => 25,
            HeroKind::Thief => 18,
            HeroKind::Dwarf => 14,
            HeroKind::ElvenArcher => 17,
            HeroKind::Knight => 13,
            HeroKind::Monk => 19,
            HeroKind::Wizard => 16,
            HeroKind::Fairy => 20,
            HeroKind::Giant => 15,
            HeroKind::BlackKnight => 22,
            HeroKind::Firefly => 12,
            HeroKind::Rogue => 24,
            HeroKind::Chicken => 0,
        }
    }

    /// The hero a `Creatures.kwd` record names, if this port models it.
    pub fn from_kwd_index(index: u8) -> Option<HeroKind> {
        HeroKind::ALL
            .iter()
            .copied()
            .find(|kind| kind.kwd_index() == index)
    }

    /// Every real hero type.
    pub const ALL: [HeroKind; 12] = [
        HeroKind::Guard,
        HeroKind::Thief,
        HeroKind::Dwarf,
        HeroKind::ElvenArcher,
        HeroKind::Knight,
        HeroKind::Monk,
        HeroKind::Wizard,
        HeroKind::Fairy,
        HeroKind::Giant,
        HeroKind::BlackKnight,
        HeroKind::Firefly,
        HeroKind::Rogue,
    ];

    /// Base hit points at level 1.
    ///
    /// Recovered from `Creatures.kwd` record offset `0x0F0C` (a `u16` in
    /// tenths), the same field the Keeper creatures use. Each type takes its
    /// own base record: Knight 13, Dwarf 14, Giant 15, Wizard 16, Elven
    /// Archer 17, Thief 18, Monk 19, Fairy 20, Black Knight 22, Guard 25. The
    /// named lords and `Unique` variants share their closest type and so use
    /// that type's record; the game gives each of them its own row, which the
    /// level data only reaches through the lord's own id.
    pub fn base_hp(self) -> i32 {
        match self {
            HeroKind::Guard => 300,
            HeroKind::Thief => 150,
            HeroKind::Dwarf => 100,
            HeroKind::ElvenArcher => 100,
            HeroKind::Knight => 400,
            HeroKind::Monk => 250,
            HeroKind::Wizard => 150,
            HeroKind::Fairy => 150,
            HeroKind::Giant => 400,
            HeroKind::BlackKnight => 400,
            HeroKind::Firefly => 100,
            HeroKind::Rogue => 165,
            // The Chicken spell's form is not a `Creatures.kwd` record.
            HeroKind::Chicken => 12,
        }
    }

    /// Damage per attack at level 1, recovered from the same records'
    /// `0x0F14` field (`u16`, tenths).
    pub fn damage(self) -> i32 {
        match self {
            HeroKind::Guard => 40,
            HeroKind::Thief => 23,
            HeroKind::Dwarf => 13,
            HeroKind::ElvenArcher => 14,
            HeroKind::Knight => 40,
            HeroKind::Monk => 15,
            HeroKind::Wizard => 17,
            HeroKind::Fairy => 22,
            HeroKind::Giant => 45,
            HeroKind::BlackKnight => 40,
            HeroKind::Firefly => 13,
            HeroKind::Rogue => 40,
            HeroKind::Chicken => 0,
        }
    }

    /// Fear threshold at level 1, from the hero's `Creatures.kwd` row at
    /// `+0xF10`, the same column the Keeper creatures use.
    pub fn fear(self) -> i32 {
        match self {
            HeroKind::Guard => 300,
            HeroKind::Thief => 113,
            HeroKind::Dwarf => 50,
            HeroKind::ElvenArcher => 50,
            HeroKind::Knight => 533,
            HeroKind::Monk => 75,
            HeroKind::Wizard => 75,
            HeroKind::Fairy => 113,
            HeroKind::Giant => 400,
            HeroKind::BlackKnight => 533,
            HeroKind::Firefly => 19,
            HeroKind::Rogue => 190,
            HeroKind::Chicken => 0,
        }
    }

    /// The shipped group-fear byte, `Creatures.kwd` record `+0xF03`.
    ///
    /// The same byte the Keeper creatures read. Every shipped hero row is
    /// non-zero (1 to 4), so no hero skips the dread-versus-fear comparison
    /// the way the Imp does.
    pub fn group_fear(self) -> u8 {
        match self {
            HeroKind::Firefly => 3,
            HeroKind::Knight => 2,
            HeroKind::Dwarf => 3,
            HeroKind::Giant => 2,
            HeroKind::Wizard => 4,
            HeroKind::ElvenArcher => 4,
            HeroKind::Thief => 3,
            HeroKind::Monk => 3,
            HeroKind::Fairy => 3,
            HeroKind::BlackKnight => 2,
            HeroKind::Rogue => 3,
            HeroKind::Guard => 2,
            // The Chicken spell's form is not a `Creatures.kwd` record.
            HeroKind::Chicken => 1,
        }
    }

    /// Threat at level 1, from the hero's `Creatures.kwd` row at `+0xF12`.
    pub fn threat(self) -> i32 {
        match self {
            HeroKind::Guard => 120,
            HeroKind::Thief => 45,
            HeroKind::Dwarf => 20,
            HeroKind::ElvenArcher => 20,
            HeroKind::Knight => 213,
            HeroKind::Monk => 30,
            HeroKind::Wizard => 30,
            HeroKind::Fairy => 45,
            HeroKind::Giant => 160,
            HeroKind::BlackKnight => 213,
            HeroKind::Firefly => 8,
            HeroKind::Rogue => 80,
            HeroKind::Chicken => 0,
        }
    }

    /// Attack range in tiles.
    pub fn range(self) -> i32 {
        match self {
            HeroKind::ElvenArcher => 4,
            HeroKind::Wizard => 4,
            HeroKind::Fairy | HeroKind::Firefly => 3,
            _ => 1,
        }
    }

    /// The hero's three `Creatures.kwd` spell rows at `+0xDC4`.
    ///
    /// The engine fills every creature's three rows from this table, heroes
    /// included. The port keeps only the rows whose effects it models:
    /// Wizard Fireball/Firebomb, the Elven Archer's arrows and Grenade, the
    /// Monk's heal and the Fairy's Lightning. The shipped Haste, Armour,
    /// Invisible, Wind and Teleport rows have no port effect, so they are
    /// left out rather than cast for nothing.
    pub fn spell_slots(self) -> &'static [SpellSlot] {
        match self {
            HeroKind::Wizard => &WIZARD_SPELLS,
            HeroKind::ElvenArcher => &ELVEN_ARCHER_SPELLS,
            HeroKind::Monk => &MONK_SPELLS,
            HeroKind::Fairy => &FAIRY_SPELLS,
            _ => &[],
        }
    }

    /// The shipped walk speed, `Creatures.kwd` `+0xEB4` divided by the
    /// cadence, the same field a Keeper creature walks by.
    pub fn walk_speed(self) -> u32 {
        match self {
            HeroKind::Chicken => 1884,
            HeroKind::Guard => 512,
            HeroKind::Thief => 614,
            HeroKind::Dwarf => 921,
            HeroKind::ElvenArcher => 716,
            HeroKind::Knight => 512,
            HeroKind::Monk => 614,
            HeroKind::Wizard => 614,
            HeroKind::Fairy => 819,
            HeroKind::Giant => 512,
            HeroKind::BlackKnight => 512,
            HeroKind::Firefly => 1146,
            HeroKind::Rogue => 716,
        }
    }

    /// Ticks per tile of movement, from the shipped walk speed.
    pub fn move_cooldown(self) -> u32 {
        ticks_per_tile(self.walk_speed())
    }

    /// Gold awarded when this hero falls.
    pub fn bounty(self) -> u32 {
        match self {
            HeroKind::Guard => 10,
            HeroKind::Thief => 15,
            HeroKind::Dwarf => 20,
            HeroKind::ElvenArcher => 25,
            HeroKind::Knight => 35,
            HeroKind::Monk => 25,
            HeroKind::Wizard => 40,
            HeroKind::Fairy => 30,
            HeroKind::Giant => 60,
            HeroKind::BlackKnight => 70,
            HeroKind::Firefly => 30,
            HeroKind::Rogue => 15,
            HeroKind::Chicken => 0,
        }
    }

    /// Display glyph.
    pub fn glyph(self) -> char {
        if self == HeroKind::Chicken {
            'c'
        } else {
            'W'
        }
    }

    /// Display name.
    pub fn name(self) -> &'static str {
        match self {
            HeroKind::Guard => "guard",
            HeroKind::Thief => "thief",
            HeroKind::Dwarf => "dwarf",
            HeroKind::ElvenArcher => "elven archer",
            HeroKind::Knight => "knight",
            HeroKind::Monk => "monk",
            HeroKind::Wizard => "wizard",
            HeroKind::Fairy => "fairy",
            HeroKind::Giant => "giant",
            HeroKind::BlackKnight => "black knight",
            HeroKind::Firefly => "firefly",
            HeroKind::Rogue => "rogue",
            HeroKind::Chicken => "chicken",
        }
    }

    /// Stable save token.
    pub fn token(self) -> &'static str {
        match self {
            HeroKind::Guard => "guard",
            HeroKind::Thief => "thief",
            HeroKind::Dwarf => "dwarf",
            HeroKind::ElvenArcher => "elvenarcher",
            HeroKind::Knight => "knight",
            HeroKind::Monk => "monk",
            HeroKind::Wizard => "wizard",
            HeroKind::Fairy => "fairy",
            HeroKind::Giant => "giant",
            HeroKind::BlackKnight => "blackknight",
            HeroKind::Firefly => "firefly",
            HeroKind::Rogue => "rogue",
            HeroKind::Chicken => "chicken",
        }
    }

    /// Parse a hero token.
    pub fn parse(text: &str) -> Option<HeroKind> {
        HeroKind::ALL
            .iter()
            .copied()
            .chain(std::iter::once(HeroKind::Chicken))
            .find(|kind| kind.token() == text.to_ascii_lowercase())
    }
}

/// A hero attacking the dungeon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hero {
    /// Stable id.
    pub id: u32,
    /// Type.
    pub kind: HeroKind,
    /// Experience level, 1 to [`MAX_LEVEL`].
    ///
    /// A level author or a hero-party record supplies it; heroes the port
    /// generates for a wave enter at level 1. It selects the shipped spell
    /// slot the hero casts, by the same rule Keeper creatures use: walk the
    /// three `Creatures.kwd` rows in order, drop a row whose minimum level is
    /// above the hero's, and keep the last row that passes.
    pub level: u32,
    /// Tile.
    pub at: (i32, i32),
    /// Current hit points.
    pub hp: i32,
    /// Maximum hit points, including the wave and boss scaling.
    pub max_hp: i32,
    /// Whether this is the realm's Portal Gem guardian.
    pub boss: bool,
    /// Damage per attack.
    pub damage: i32,
    /// Gold awarded when it falls.
    pub bounty: u32,
    /// Ticks until the next attack.
    pub cooldown: u32,
    /// Ticks until the next move.
    pub move_cooldown: u32,
    /// Ticks of alarm-induced rage.
    pub enraged: u32,
    /// Ticks of poison remaining.
    pub poison: u32,
    /// Ticks left frozen by a freeze trap.
    pub frozen: u32,
    /// Ticks left fleeing from a fear trap.
    pub fear: u32,
    /// Consecutive dread checks this hero has failed, 0 to 3.
    ///
    /// Heroes are creature things in the original: a Dwarf on a retail map
    /// occupies a slot in the same 448-entry creature table as a Keeper
    /// creature, and `FUN_0045df40` reads `+0x51b` from whatever thing it is
    /// handed. The port keeps heroes in their own list, so the same recovered
    /// counter lives here. At 3 the hero falls back on its gate, the branch a
    /// fear trap already uses for it.
    pub panic: u8,
    /// Ticks left slowed by a Vampire's Slow spell. A slowed hero walks at a
    /// quarter pace, the shipped effect's floor.
    pub slow: u32,
    /// Ticks left asleep in a Bile Demon's gas. A sleeping hero neither moves
    /// nor fights. Port policy, like [`Hero::slow`].
    pub sleep: u32,
}

impl Hero {
    /// The dread this hero must exceed before it panics.
    ///
    /// Same arithmetic as [`Creature::fear_threshold`]: definition `+0x696`
    /// (`Creatures.kwd` `+0xF10`) times the row-2 cell for the hero's level.
    pub fn fear_threshold(&self, curves: &LevelCurves) -> i32 {
        self.kind.fear() * curves.fear_percent(self.level) as i32 / 100
    }

    fn damage_now(&self) -> i32 {
        self.damage + if self.enraged > 0 { 2 } else { 0 }
    }
}

/// A buildable room. Sizes are whatever the player builds; bigger is better.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RoomKind {
    /// Stores gold.
    Treasury,
    /// Heals creatures.
    Lair,
    /// Trains creatures over time.
    TrainingRoom,
    /// Feeds creatures.
    Hatchery,
    /// Produces research.
    Library,
    /// Strengthens defenders nearby.
    GuardRoom,
    /// Unlocks traps and doors.
    Workshop,
    /// Produces gold.
    Casino,
    /// Heals the heart and raises the dead.
    Temple,
    /// Holds captured heroes.
    Prison,
    /// Trains creatures faster.
    CombatPit,
    /// Required for vampires.
    Graveyard,
    /// Extracts prisoners faster.
    TortureChamber,
    /// Crosses water; laid on the water it spans.
    WoodenBridge,
    /// Crosses water or lava.
    StoneBridge,
}

impl RoomKind {
    /// Every room, in build-menu order.
    pub const ALL: [RoomKind; 15] = [
        RoomKind::Treasury,
        RoomKind::Lair,
        RoomKind::TrainingRoom,
        RoomKind::Hatchery,
        RoomKind::Library,
        RoomKind::GuardRoom,
        RoomKind::Workshop,
        RoomKind::Casino,
        RoomKind::Temple,
        RoomKind::Prison,
        RoomKind::CombatPit,
        RoomKind::Graveyard,
        RoomKind::TortureChamber,
        RoomKind::WoodenBridge,
        RoomKind::StoneBridge,
    ];

    /// Gold cost per tile.
    ///
    /// These are the shipped `Rooms.kwd` values, read from record offset
    /// `0x378` (a `u16` at `0x376` in the 84-byte-`ArtResource` layout).
    /// The shipped order is Treasury 200, Lair 300, Hatchery 300, Library
    /// 600, Training Room 500, Guard Room 600, Work Shop 600, Prison 750,
    /// Torture Chamber 1500, Temple 3000, Graveyard 2000, Casino 750,
    /// Combat Pit 750.
    pub fn cost(self) -> u32 {
        match self {
            RoomKind::Treasury => 200,
            RoomKind::Lair => 300,
            RoomKind::TrainingRoom => 500,
            RoomKind::Hatchery => 300,
            RoomKind::Library => 600,
            RoomKind::GuardRoom => 600,
            RoomKind::Workshop => 600,
            RoomKind::Casino => 750,
            RoomKind::Temple => 3000,
            RoomKind::Prison => 750,
            RoomKind::CombatPit => 750,
            RoomKind::Graveyard => 2000,
            RoomKind::TortureChamber => 1500,
            RoomKind::WoodenBridge => 200,
            RoomKind::StoneBridge => 500,
        }
    }

    /// Whether this is a bridge, built over water or lava instead of ground.
    pub fn is_bridge(self) -> bool {
        matches!(self, RoomKind::WoodenBridge | RoomKind::StoneBridge)
    }

    /// Tile this room becomes.
    pub fn tile(self) -> Tile {
        match self {
            RoomKind::Treasury => Tile::Treasury,
            RoomKind::Lair => Tile::Lair,
            RoomKind::TrainingRoom => Tile::TrainingRoom,
            RoomKind::Hatchery => Tile::Hatchery,
            RoomKind::Library => Tile::Library,
            RoomKind::GuardRoom => Tile::GuardRoom,
            RoomKind::Workshop => Tile::Workshop,
            RoomKind::Casino => Tile::Casino,
            RoomKind::Temple => Tile::Temple,
            RoomKind::Prison => Tile::Prison,
            RoomKind::CombatPit => Tile::CombatPit,
            RoomKind::Graveyard => Tile::Graveyard,
            RoomKind::TortureChamber => Tile::TortureChamber,
            RoomKind::WoodenBridge => Tile::WoodenBridge,
            RoomKind::StoneBridge => Tile::StoneBridge,
        }
    }

    /// Display glyph.
    pub fn glyph(self) -> char {
        self.tile().glyph()
    }

    /// Display name.
    pub fn name(self) -> &'static str {
        match self {
            RoomKind::Treasury => "treasury",
            RoomKind::Lair => "lair",
            RoomKind::TrainingRoom => "training room",
            RoomKind::Hatchery => "hatchery",
            RoomKind::Library => "library",
            RoomKind::GuardRoom => "guard room",
            RoomKind::Workshop => "workshop",
            RoomKind::Casino => "casino",
            RoomKind::Temple => "temple",
            RoomKind::Prison => "prison",
            RoomKind::CombatPit => "combat pit",
            RoomKind::Graveyard => "graveyard",
            RoomKind::TortureChamber => "torture chamber",
            RoomKind::WoodenBridge => "wooden bridge",
            RoomKind::StoneBridge => "stone bridge",
        }
    }

    /// One-line description used by the room list.
    pub fn effect(self) -> &'static str {
        match self {
            RoomKind::Treasury => "stores gold",
            RoomKind::Lair => "heals your creatures",
            RoomKind::TrainingRoom => "creatures gain experience",
            RoomKind::Hatchery => "feeds 2 creatures per tile",
            RoomKind::Library => "produces research, unlocking summons",
            RoomKind::GuardRoom => "defenders within 5 tiles hit harder",
            RoomKind::Workshop => "makes traps; banks door points",
            RoomKind::Casino => "+1 gold / 40 ticks per tile (port stand-in)",
            RoomKind::Temple => "heals the heart and raises fallen creatures",
            RoomKind::Prison => "captures heroes; they convert to skeletons",
            RoomKind::CombatPit => "trains past the cap, required for Horny",
            RoomKind::Graveyard => "required to summon vampires",
            RoomKind::TortureChamber => "faster conversion, bonus mana",
            RoomKind::WoodenBridge => "crosses water",
            RoomKind::StoneBridge => "crosses water and lava",
        }
    }

    /// Stable save token.
    pub fn token(self) -> &'static str {
        match self {
            RoomKind::Treasury => "treasury",
            RoomKind::Lair => "lair",
            RoomKind::TrainingRoom => "training",
            RoomKind::Hatchery => "hatchery",
            RoomKind::Library => "library",
            RoomKind::GuardRoom => "guard",
            RoomKind::Workshop => "workshop",
            RoomKind::Casino => "casino",
            RoomKind::Temple => "temple",
            RoomKind::Prison => "prison",
            RoomKind::CombatPit => "combatpit",
            RoomKind::Graveyard => "graveyard",
            RoomKind::TortureChamber => "torture",
            RoomKind::WoodenBridge => "woodenbridge",
            RoomKind::StoneBridge => "stonebridge",
        }
    }

    /// The room a 1-based `Rooms.kwd` record names, when FreeDKII models it.
    ///
    /// The shipped records are 1 Treasury, 2 Lair, 3 Portal, 4 Hatchery,
    /// 5 Dungeon Heart, 6 Library, 7 Training Room, 8 Wooden Bridge,
    /// 9 Guard Room, 10 Workshop, 11 Prison, 12 Torture Chamber, 13 Temple,
    /// 14 Graveyard, 15 Casino, 16 Combat Pit and 17 Stone Bridge. The portal
    /// and heart are tiles rather than buildable rooms; the two bridges are
    /// rooms built on water or lava.
    pub fn from_kwd_index(index: u32) -> Option<RoomKind> {
        Some(match index {
            1 => RoomKind::Treasury,
            2 => RoomKind::Lair,
            4 => RoomKind::Hatchery,
            6 => RoomKind::Library,
            7 => RoomKind::TrainingRoom,
            9 => RoomKind::GuardRoom,
            10 => RoomKind::Workshop,
            11 => RoomKind::Prison,
            12 => RoomKind::TortureChamber,
            13 => RoomKind::Temple,
            8 => RoomKind::WoodenBridge,
            14 => RoomKind::Graveyard,
            15 => RoomKind::Casino,
            16 => RoomKind::CombatPit,
            17 => RoomKind::StoneBridge,
            _ => return None,
        })
    }

    /// This room's 1-based `Rooms.kwd` record, the id the trigger editor
    /// writes for a GUI button.
    pub fn kwd_index(self) -> u8 {
        match self {
            RoomKind::Treasury => 1,
            RoomKind::Lair => 2,
            RoomKind::Hatchery => 4,
            RoomKind::Library => 6,
            RoomKind::TrainingRoom => 7,
            RoomKind::GuardRoom => 9,
            RoomKind::Workshop => 10,
            RoomKind::Prison => 11,
            RoomKind::TortureChamber => 12,
            RoomKind::Temple => 13,
            RoomKind::Graveyard => 14,
            RoomKind::Casino => 15,
            RoomKind::CombatPit => 16,
            RoomKind::WoodenBridge => 8,
            RoomKind::StoneBridge => 17,
        }
    }

    /// Parse a room name, ignoring case, spaces and punctuation.
    pub fn parse(text: &str) -> Option<RoomKind> {
        let key: String = text
            .chars()
            .filter(|c| !matches!(c, ' ' | '_' | '-' | '\t'))
            .collect::<String>()
            .to_ascii_lowercase();
        RoomKind::ALL
            .iter()
            .copied()
            .find(|room| room.token() == key || room.name().replace(' ', "") == key)
    }
}

/// A Keeper spell that is not a summon. Summons use
/// [`World::summon`](World::summon).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Spell {
    /// Reveals the composition of the next wave.
    SightOfEvil,
    /// Teleports every creature to the heart.
    CallToArms,
    /// Strikes the nearest hero.
    Thunderbolt,
    /// A single, devastating strike.
    OneShotReaper,
    /// Heals every creature.
    Heal,
    /// Shakes the ground near the landing point; deals no health damage.
    Tremor,
    /// Turns the nearest hero into a chicken.
    Chicken,
    /// Conjures gold from mana.
    CreateGold,
    /// Sears heroes around the landing point.
    Inferno,
    /// Turns the nearest hero to your side.
    Turncoat,
    /// Summons the Horned Reaper.
    SummonHorny,
    /// Takes direct control of one of your creatures.
    Possession,
    /// Calls a new Imp into being.
    CreateImp,
}

impl Spell {
    /// Every spell, in menu order.
    pub const ALL: [Spell; 13] = [
        Spell::SightOfEvil,
        Spell::CallToArms,
        Spell::Thunderbolt,
        Spell::OneShotReaper,
        Spell::Heal,
        Spell::Tremor,
        Spell::Chicken,
        Spell::CreateGold,
        Spell::Inferno,
        Spell::Turncoat,
        Spell::SummonHorny,
        Spell::Possession,
        Spell::CreateImp,
    ];

    /// Mana cost, as shipped.
    ///
    /// These are `KeeperSpells.kwd` record offset `0x011C` (`i32`) for the
    /// spells the original sells: Sight of Evil 5000, Call to Arms 10000,
    /// Thunderbolt 6000, Heal 5000, Chicken 10000, Create Gold 15000,
    /// Tremor 30000, Turncoat 20000, Inferno 50000, Summon Horny 100000,
    /// Possession 500 and Create Imp 1500.
    /// `OneShotReaper` is priced 0 in the table because the original never
    /// offers it; FreeDKII keeps it playable at 5000 rather than free.
    pub fn cost(self) -> u32 {
        match self {
            Spell::SightOfEvil => 5_000,
            Spell::CallToArms => 10_000,
            Spell::Thunderbolt => 6_000,
            Spell::OneShotReaper => 5_000,
            Spell::Heal => 5_000,
            Spell::Tremor => 30_000,
            Spell::Chicken => 10_000,
            Spell::CreateGold => 15_000,
            Spell::Inferno => 50_000,
            Spell::Turncoat => 20_000,
            Spell::SummonHorny => 100_000,
            Spell::Possession => 500,
            Spell::CreateImp => 1_500,
        }
    }

    /// The spell a `KeeperSpells.kwd` record names.
    ///
    /// The ids are the table's own order, not the menu's.
    pub fn from_kwd_index(index: u8) -> Option<Spell> {
        Some(match index {
            1 => Spell::SightOfEvil,
            2 => Spell::Possession,
            3 => Spell::CallToArms,
            4 => Spell::CreateImp,
            5 => Spell::SummonHorny,
            6 => Spell::Thunderbolt,
            7 => Spell::Turncoat,
            8 => Spell::Tremor,
            9 => Spell::Inferno,
            10 => Spell::Heal,
            11 => Spell::Chicken,
            12 => Spell::CreateGold,
            13 => Spell::OneShotReaper,
            _ => return None,
        })
    }

    /// Research needed before the spell is available.
    pub fn research_tier(self) -> u32 {
        match self {
            Spell::SightOfEvil
            | Spell::CallToArms
            | Spell::Thunderbolt
            | Spell::Heal
            | Spell::CreateGold
            | Spell::Possession
            | Spell::CreateImp => 0,
            Spell::Chicken => 30,
            Spell::OneShotReaper => 40,
            Spell::Tremor => 60,
            Spell::Turncoat => 100,
            Spell::Inferno => 120,
            Spell::SummonHorny => 250,
        }
    }

    /// Display name.
    pub fn name(self) -> &'static str {
        match self {
            Spell::SightOfEvil => "sight of evil",
            Spell::CallToArms => "call to arms",
            Spell::Thunderbolt => "thunderbolt",
            Spell::OneShotReaper => "one shot reaper",
            Spell::Heal => "heal",
            Spell::Tremor => "tremor",
            Spell::Chicken => "chicken",
            Spell::CreateGold => "create gold",
            Spell::Inferno => "inferno",
            Spell::Turncoat => "turncoat",
            Spell::SummonHorny => "summon horny",
            Spell::Possession => "possession",
            Spell::CreateImp => "create imp",
        }
    }

    /// This spell's 1-based `KeeperSpells.kwd` record, the id the trigger
    /// editor writes for a pressed spell button or a cast-spell condition.
    pub fn kwd_index(self) -> u8 {
        match self {
            Spell::SightOfEvil => 1,
            Spell::Possession => 2,
            Spell::CallToArms => 3,
            Spell::CreateImp => 4,
            Spell::SummonHorny => 5,
            Spell::Thunderbolt => 6,
            Spell::Turncoat => 7,
            Spell::Tremor => 8,
            Spell::Inferno => 9,
            Spell::Heal => 10,
            Spell::Chicken => 11,
            Spell::CreateGold => 12,
            Spell::OneShotReaper => 13,
        }
    }

    /// Stable save token.
    pub fn token(self) -> &'static str {
        match self {
            Spell::SightOfEvil => "sightofevil",
            Spell::CallToArms => "calltoarms",
            Spell::Thunderbolt => "thunderbolt",
            Spell::OneShotReaper => "oneshotreaper",
            Spell::Heal => "heal",
            Spell::Tremor => "tremor",
            Spell::Chicken => "chicken",
            Spell::CreateGold => "creategold",
            Spell::Inferno => "inferno",
            Spell::Turncoat => "turncoat",
            Spell::SummonHorny => "summonhorny",
            Spell::Possession => "possession",
            Spell::CreateImp => "createimp",
        }
    }

    /// One-line description used by the help text.
    pub fn effect(self) -> &'static str {
        match self {
            Spell::SightOfEvil => "scout the next wave",
            Spell::CallToArms => "pull every creature to the clicked tile (heart when bare)",
            Spell::Thunderbolt => "200 damage to a clicked hero, 150 otherwise",
            Spell::OneShotReaper => "99 damage to the nearest hero",
            Spell::Heal => "restore your creatures' health",
            Spell::Tremor => "shakes heroes near the landing point",
            Spell::Chicken => "turn the nearest hero into a chicken",
            Spell::CreateGold => "conjure a 300-gold pile",
            Spell::Possession => "take control of one of your creatures",
            Spell::CreateImp => "summon a new imp",
            Spell::Inferno => "sears heroes around the landing point",
            Spell::Turncoat => "the nearest hero joins you",
            Spell::SummonHorny => "summon the Horned Reaper",
        }
    }

    /// Parse a spell name, ignoring case, spaces and punctuation.
    pub fn parse(text: &str) -> Option<Spell> {
        let key: String = text
            .chars()
            .filter(|c| !matches!(c, ' ' | '_' | '-' | '\t'))
            .collect::<String>()
            .to_ascii_lowercase();
        Spell::ALL
            .iter()
            .copied()
            .find(|spell| spell.token() == key || spell.name().replace(' ', "") == key)
    }
}

/// The campaign's good player. Heroes fight for it, and its authored doors
/// and traps are set against the Keeper.
pub const GOOD_PLAYER: u8 = 1;

/// The neutral player. A map's free-roaming creatures (record 198) carry this
/// owner, so they answer to no Keeper and fight whatever comes near.
pub const NEUTRAL_PLAYER: u8 = 2;

/// A trap the Keeper can place on floor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrapKind {
    /// Heavy damage.
    Spike,
    /// Electrical damage.
    Lightning,
    /// Damage over time.
    Gas,
    /// Damage and enrages the whole wave.
    Fireburst,
    /// Crushes a hero.
    Boulder,
    /// Warns the dungeon; enrages heroes but does no damage.
    Alarm,
    /// Fires a bolt at the nearest intruder within range.
    Sentry,
    /// Paralyses intruders in an icy blast; the weak shatter.
    Freeze,
    /// Sends intruders fleeing in dread.
    Fear,
    /// Sets off the trap on the next tile.
    Trigger,
    /// Rouses the defenders about it when it spots an intruder.
    GuardPost,
}

impl TrapKind {
    /// Every trap.
    pub const ALL: [TrapKind; 11] = [
        TrapKind::Spike,
        TrapKind::Lightning,
        TrapKind::Gas,
        TrapKind::Fireburst,
        TrapKind::Boulder,
        TrapKind::Alarm,
        TrapKind::Sentry,
        TrapKind::Freeze,
        TrapKind::Fear,
        TrapKind::Trigger,
        TrapKind::GuardPost,
    ];

    /// Gold cost, from the manual's trap table: 750 spike, 3000 lightning,
    /// 600 gas, 6000 fireburst, 1500 boulder, 500 alarm, 1000 sentry and
    /// 300 guard post.
    pub fn cost(self) -> u32 {
        match self {
            TrapKind::Spike => 750,
            TrapKind::Lightning => 3000,
            TrapKind::Gas => 600,
            TrapKind::Fireburst => 6000,
            TrapKind::Boulder => 1500,
            TrapKind::Alarm => 500,
            TrapKind::Sentry => 1000,
            TrapKind::Freeze => 1500,
            TrapKind::Fear => 750,
            TrapKind::Trigger => 300,
            TrapKind::GuardPost => 300,
        }
    }

    /// Uses before the trap is spent.
    pub fn charges(self) -> u8 {
        match self {
            TrapKind::Spike => 4,
            TrapKind::Lightning => 3,
            TrapKind::Gas => 4,
            TrapKind::Fireburst => 3,
            TrapKind::Boulder => 2,
            TrapKind::Alarm => 3,
            TrapKind::Sentry => 8,
            TrapKind::Freeze => 3,
            TrapKind::Fear => 3,
            // Four uses, like a line of four triggers walking a trap four
            // tiles away, as the manual's example places them.
            TrapKind::Trigger => 4,
            // A guard post is never spent; one charge marks it standing.
            TrapKind::GuardPost => 1,
        }
    }

    /// Tiles from the trap at which it senses intruders. Every trap but the
    /// freeze and fear blasts waits for a foot on its own tile; a guard post
    /// watches its sphere and passes the sighting to the defenders about it.
    pub fn radius(self) -> i32 {
        match self {
            TrapKind::Freeze | TrapKind::Fear => AREA_TRAP_RADIUS,
            TrapKind::GuardPost => GUARD_POST_RADIUS,
            _ => 0,
        }
    }

    /// Display name.
    pub fn name(self) -> &'static str {
        match self {
            TrapKind::Spike => "spike trap",
            TrapKind::Lightning => "lightning trap",
            TrapKind::Gas => "gas trap",
            TrapKind::Fireburst => "fireburst trap",
            TrapKind::Boulder => "boulder trap",
            TrapKind::Alarm => "alarm trap",
            TrapKind::Sentry => "sentry trap",
            TrapKind::Freeze => "freeze trap",
            TrapKind::Fear => "fear trap",
            TrapKind::Trigger => "trigger trap",
            TrapKind::GuardPost => "guard post",
        }
    }

    /// This trap's 1-based `Traps.kwd` record, the id the trigger editor
    /// writes for a GUI button.
    pub fn kwd_index(self) -> u8 {
        match self {
            TrapKind::Spike => 10,
            TrapKind::Lightning => 6,
            TrapKind::Gas => 1,
            TrapKind::Fireburst => 5,
            TrapKind::Boulder => 2,
            TrapKind::Alarm => 4,
            TrapKind::Sentry => 3,
            TrapKind::Freeze => 7,
            TrapKind::Fear => 8,
            TrapKind::Trigger => 9,
            TrapKind::GuardPost => 11,
        }
    }

    /// The `Shots.kwd` row this trap fires, as the shot table's 1-based
    /// index, or `None` for a trap with no shot.
    ///
    /// `Traps.kwd` holds it as a byte at `+0x20D`; the trap copier `0x566410`
    /// moves it to definition `+0x2B5`, the object builder at `0x4A0E56` stores
    /// it in the trap's settings at `+0xBB`, and `0x49E400` spawns that row
    /// through `0x4ADC30` when the trap fires. Every record names the row of
    /// its own name: 27 `Spike`, 59 `Lightning Trap Shot`, 58 `Gas Trap Cloud`,
    /// 14 `Fireburst`, 26 `Boulder`, 13 `Alarm`, 44 `Cannon Ball` for the
    /// sentry, 45 `Freeze Trap Shot`, 25 `Fear`, 39 `Trigger Trap`, and none
    /// for the guard post, whose record stores 0.
    pub fn shot(self) -> Option<u8> {
        match self {
            TrapKind::Spike => Some(27),
            TrapKind::Lightning => Some(59),
            TrapKind::Gas => Some(58),
            TrapKind::Fireburst => Some(14),
            TrapKind::Boulder => Some(26),
            TrapKind::Alarm => Some(13),
            TrapKind::Sentry => Some(44),
            TrapKind::Freeze => Some(45),
            TrapKind::Fear => Some(25),
            TrapKind::Trigger => Some(39),
            TrapKind::GuardPost => None,
        }
    }

    /// Damage the trap's shot carries, from the `Shots.kwd` damage column at
    /// `+0x98` (which the shot copier moves to `Data1`): 50 spike, 25
    /// lightning, 50 gas, 50 fireburst, 5 alarm, 50 cannon ball, 12 freeze.
    /// The boulder, fear and trigger rows carry 0. The boulder trap's shot only
    /// spawns the rolling `Boulder` object (handler `0x4A5AF0`), whose spawn
    /// impact destroys the thing on the tile and whose roll then damages each
    /// thing it meets by that thing's own maximum health (`0x4979B0` feeding
    /// `0x4A98B0`, with `0x49BF7D` proving `+0x91` is the health a thing is
    /// born with). That crush is a rule, not a scalar, so the damage column
    /// stays 0.
    pub fn damage(self) -> i32 {
        match self {
            TrapKind::Spike => 50,
            TrapKind::Lightning => 25,
            TrapKind::Gas => 50,
            TrapKind::Fireburst => 50,
            TrapKind::Boulder => 0,
            TrapKind::Alarm => 5,
            TrapKind::Sentry => SENTRY_DAMAGE,
            TrapKind::Freeze => 12,
            TrapKind::Fear | TrapKind::Trigger | TrapKind::GuardPost => 0,
        }
    }

    /// The trap a `Traps.kwd` record names.
    ///
    /// Records 1 to 11 are the buildable traps; the table's later rows are
    /// doors, which the door palette handles instead.
    pub fn from_kwd_index(index: u8) -> Option<TrapKind> {
        TrapKind::ALL
            .iter()
            .copied()
            .find(|kind| kind.kwd_index() == index)
    }

    /// Stable save token.
    pub fn token(self) -> &'static str {
        match self {
            TrapKind::Spike => "spike",
            TrapKind::Lightning => "lightning",
            TrapKind::Gas => "gas",
            TrapKind::Fireburst => "fireburst",
            TrapKind::Boulder => "boulder",
            TrapKind::Alarm => "alarm",
            TrapKind::Sentry => "sentry",
            TrapKind::Freeze => "freeze",
            TrapKind::Fear => "fear",
            TrapKind::Trigger => "trigger",
            TrapKind::GuardPost => "guardpost",
        }
    }

    /// Parse a trap name.
    pub fn parse(text: &str) -> Option<TrapKind> {
        let key: String = text
            .chars()
            .filter(|c| !matches!(c, ' ' | '_' | '-' | '\t'))
            .collect::<String>()
            .to_ascii_lowercase();
        TrapKind::ALL.iter().copied().find(|trap| {
            trap.token() == key
                || trap.name().replace(' ', "") == key
                || format!("{}trap", trap.token()) == key
        })
    }
}

/// A door the Keeper can place, or one the maps author for another player.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DoorKind {
    /// Cheap and fragile.
    Wooden,
    /// Very tough.
    Steel,
    /// Reinforced wood.
    Braced,
    /// Toughest, and spits fireballs at attackers.
    Magic,
    /// Looks like wall until its owner passes.
    Secret,
    /// A fence, not a gate: blocks every land creature.
    Barricade,
    /// The heroes' barricade; only the maps place it.
    HeroBarricade,
    /// The heroes' portcullis; only the maps place it.
    HeroPortcullis,
}

impl DoorKind {
    /// The doors a workshop can make, in palette order.
    pub const ALL: [DoorKind; 6] = [
        DoorKind::Wooden,
        DoorKind::Steel,
        DoorKind::Braced,
        DoorKind::Magic,
        DoorKind::Secret,
        DoorKind::Barricade,
    ];

    /// Every `Doors.kwd` row the core models, including the heroes' own.
    /// The maps author all eight; only [`DoorKind::ALL`] can be built.
    pub const ALL_ROWS: [DoorKind; 8] = [
        DoorKind::Wooden,
        DoorKind::Steel,
        DoorKind::Braced,
        DoorKind::Magic,
        DoorKind::Secret,
        DoorKind::Barricade,
        DoorKind::HeroBarricade,
        DoorKind::HeroPortcullis,
    ];

    /// Whether the Keeper's workshop can make this door.
    pub fn buildable(self) -> bool {
        Self::ALL.contains(&self)
    }

    /// Gold cost, as the shipped `Doors.kwd` record holds it in the `u16` at
    /// offset `0x22E`. The six buildable rows read 500, 1500, 1000, 6000, 3000
    /// and 400; the heroes' rows read 1500.
    ///
    /// The neighbouring word at `0x22C` is health, not the fractional half of
    /// a 16.16 price, so the cost sits at `0x22E`. Reading `0x22C` as a 16.16
    /// number only looked right because its fraction lands on the health word.
    pub fn cost(self) -> u32 {
        match self {
            DoorKind::Wooden => 500,
            DoorKind::Steel => 1500,
            DoorKind::Braced => 1000,
            DoorKind::Magic => 6000,
            DoorKind::Secret => 3000,
            DoorKind::Barricade => 400,
            DoorKind::HeroBarricade | DoorKind::HeroPortcullis => 1500,
        }
    }

    /// Hit points, from the Prima strategy guide's door table, which the
    /// shipped records agree with: the `u16` at `Doors.kwd +0x22C` holds ten
    /// times these values (2000, 8000, 6000, 12000, 3000, 3000, 3000 and 8000
    /// for the eight rows), the unit the engine's health counter uses.
    /// Manufacturing points are a separate word at `0x234`.
    pub fn hp(self) -> i32 {
        match self {
            DoorKind::Wooden => 200,
            DoorKind::Steel => 800,
            DoorKind::Braced => 600,
            DoorKind::Magic => 1200,
            DoorKind::Secret => 300,
            DoorKind::Barricade | DoorKind::HeroBarricade => 300,
            DoorKind::HeroPortcullis => 800,
        }
    }

    /// Hit points a damaged door regains every
    /// [`DOOR_REPAIR_PERIOD_TICKS`] ticks.
    ///
    /// This is the `u16` at `Doors.kwd +0x21C`: 2 wooden, 5 steel, 3 braced, 20
    /// magic, 10 secret, 1 barricade, 16 hero barricade and 17 hero
    /// portcullis. The engine adds that word to a thing's health on every
    /// update once it is below its maximum, which is why a damaged door heals
    /// itself back to full; with health in tenths the port applies one tenth
    /// per tick.
    pub fn repair(self) -> i32 {
        match self {
            DoorKind::Wooden => 2,
            DoorKind::Steel => 5,
            DoorKind::Braced => 3,
            DoorKind::Magic => 20,
            DoorKind::Secret => 10,
            DoorKind::Barricade => 1,
            DoorKind::HeroBarricade => 16,
            DoorKind::HeroPortcullis => 17,
        }
    }

    /// Manufacturing points the workshop must bank before this door can be
    /// hung.
    ///
    /// The `Doors.kwd` record holds the word at `0x234`: the shipped rows read
    /// 3000, 9000, 6000, 12000, 9000 and 1500, which are the manufacturing
    /// points in tenths (300, 900, 600, 1200, 900 and 150). The two hero rows
    /// carry 1500 and 9000 but the Keeper never builds them.
    pub fn manufacturing_points(self) -> u32 {
        match self {
            DoorKind::Wooden => 300,
            DoorKind::Steel => 900,
            DoorKind::Braced => 600,
            DoorKind::Magic => 1200,
            DoorKind::Secret => 900,
            DoorKind::Barricade => 150,
            DoorKind::HeroBarricade | DoorKind::HeroPortcullis => 0,
        }
    }

    /// Whether this door stops its owner too. A barricade blocks every land
    /// creature, so its owner must break it down to pass.
    pub fn blocks_everyone(self) -> bool {
        matches!(self, DoorKind::Barricade | DoorKind::HeroBarricade)
    }

    /// Display name.
    pub fn name(self) -> &'static str {
        match self {
            DoorKind::Wooden => "wooden door",
            DoorKind::Steel => "steel door",
            DoorKind::Braced => "braced door",
            DoorKind::Magic => "magic door",
            DoorKind::Secret => "secret door",
            DoorKind::Barricade => "barricade",
            DoorKind::HeroBarricade => "hero barricade",
            DoorKind::HeroPortcullis => "hero portcullis",
        }
    }

    /// This door's 1-based `Doors.kwd` record, the id the trigger editor
    /// writes for a GUI button.
    pub fn kwd_index(self) -> u8 {
        match self {
            DoorKind::Wooden => 1,
            DoorKind::Steel => 2,
            DoorKind::Braced => 3,
            DoorKind::Magic => 4,
            DoorKind::Secret => 5,
            DoorKind::Barricade => 6,
            DoorKind::HeroBarricade => 7,
            DoorKind::HeroPortcullis => 8,
        }
    }

    /// The door a `Doors.kwd` record names.
    ///
    /// Only the first six rows can be built; the two hero rows belong to
    /// hero garrisons and are never in a Keeper's palette, so they answer
    /// `None`.
    pub fn from_kwd_index(index: u8) -> Option<DoorKind> {
        DoorKind::ALL
            .iter()
            .copied()
            .find(|kind| kind.kwd_index() == index)
    }

    /// Stable save token.
    pub fn token(self) -> &'static str {
        match self {
            DoorKind::Wooden => "wooden",
            DoorKind::Steel => "steel",
            DoorKind::Braced => "braced",
            DoorKind::Magic => "magic",
            DoorKind::Secret => "secret",
            DoorKind::Barricade => "barricade",
            DoorKind::HeroBarricade => "herobarricade",
            DoorKind::HeroPortcullis => "heroportcullis",
        }
    }

    /// Parse a door name. The heroes' rows parse so saves round-trip, but
    /// [`World::place_door`] refuses to build them.
    pub fn parse(text: &str) -> Option<DoorKind> {
        let key: String = text
            .chars()
            .filter(|c| !matches!(c, ' ' | '_' | '-' | '\t'))
            .collect::<String>()
            .to_ascii_lowercase();
        DoorKind::ALL_ROWS.iter().copied().find(|door| {
            door.token() == key
                || door.name().replace(' ', "") == key
                || format!("{}door", door.token()) == key
        })
    }
}

/// A placed trap.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trap {
    /// Tile.
    pub at: (i32, i32),
    /// Type.
    pub kind: TrapKind,
    /// Uses left.
    pub charges: u8,
    /// The player whose side it defends. A trap fires for the other side.
    pub owner: u8,
    /// Ticks until a sentry can fire again; 0 when ready.
    pub cooldown: u32,
}

/// A rolling `Boulder` object, the thing a boulder trap spawns.
///
/// The spawn impact crushes the thing on the trap tile; after that the object
/// runs state 17 (`0x4983D0`) every tick: `0x497E70` moves it at the blended
/// speed and turns it where the tile ahead is blocked, `0x498110` wears it on
/// the ground it crosses, and the state destroys it once the wear reaches its
/// health.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RollingBoulder {
    /// Tile it stands on.
    pub at: (i32, i32),
    /// Direction, one of the four axes.
    pub dir: (i32, i32),
    /// World units walked into the next tile, 0..TILE_UNITS.
    pub step: i32,
    /// Maximum health, variable 157.
    pub health: i32,
    /// Wear (state 17's `+0x155`); the boulder breaks at `health`.
    pub wear: i32,
    /// The side that laid the trap; the boulder spares it.
    pub owner: u8,
}

/// A placed door.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Door {
    /// Tile.
    pub at: (i32, i32),
    /// Type.
    pub kind: DoorKind,
    /// Hit points left.
    pub hp: i32,
    /// The player whose side passes through it; every other side must break
    /// it down.
    pub owner: u8,
    /// Ticks until a magic door can spit another fireball; 0 when ready.
    pub retaliate: u32,
}

/// A captured hero waiting in a prison.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prisoner {
    /// What the hero was.
    pub kind: HeroKind,
    /// Where it is held.
    pub at: (i32, i32),
    /// Conversion progress, 0..=2.
    pub progress: u8,
}

/// How the game ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// Every wave was destroyed.
    Victory,
    /// The dungeon heart fell.
    Defeat,
}

/// Deterministic xorshift generator; no allocation, no platform state.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Rng(u64);

impl Rng {
    fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x >> 32) as u32
    }

    /// Inclusive range.
    fn range(&mut self, low: i32, high: i32) -> i32 {
        if high <= low {
            return low;
        }
        low + (self.next_u32() % ((high - low + 1) as u32)) as i32
    }

    /// Inclusive 0..=99 roll.
    fn percent(&mut self) -> u32 {
        self.next_u32() % 100
    }
}

/// Difficulty settings. Harder settings make heroes tougher and start you
/// with less.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Difficulty {
    /// Fewer, weaker heroes.
    Easy,
    /// The intended campaign.
    Normal,
    /// More, tougher heroes and a leaner start.
    Hard,
}

impl Difficulty {
    /// Every difficulty.
    pub const ALL: [Difficulty; 3] = [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard];

    /// Display name.
    pub fn name(self) -> &'static str {
        match self {
            Difficulty::Easy => "easy",
            Difficulty::Normal => "normal",
            Difficulty::Hard => "hard",
        }
    }

    /// Stable save token.
    pub fn token(self) -> &'static str {
        self.name()
    }

    /// Parse a difficulty name.
    pub fn parse(text: &str) -> Option<Difficulty> {
        Difficulty::ALL
            .iter()
            .copied()
            .find(|difficulty| difficulty.token() == text.to_ascii_lowercase())
    }

    /// Percentage applied to hero hit points.
    pub fn hero_hp_percent(self) -> i32 {
        match self {
            Difficulty::Easy => 80,
            Difficulty::Normal => 100,
            Difficulty::Hard => 125,
        }
    }

    /// Percentage applied to hero damage.
    pub fn hero_damage_percent(self) -> i32 {
        match self {
            Difficulty::Easy => 80,
            Difficulty::Normal => 100,
            Difficulty::Hard => 125,
        }
    }

    /// Extra heroes per wave, negative or positive.
    pub fn wave_bonus(self) -> i32 {
        match self {
            Difficulty::Easy => -1,
            Difficulty::Normal => 0,
            Difficulty::Hard => 1,
        }
    }

    /// Starting gold.
    pub fn start_gold(self) -> u32 {
        match self {
            Difficulty::Easy => 1000,
            Difficulty::Normal => STARTING_GOLD,
            Difficulty::Hard => 650,
        }
    }

    /// Starting mana.
    pub fn start_mana(self) -> u32 {
        match self {
            Difficulty::Easy => 15_000,
            Difficulty::Normal => STARTING_MANA,
            Difficulty::Hard => 10_000,
        }
    }

    /// Paydays of wages a rival keeps in hand before buying a defence.
    ///
    /// Part of the port's rival plan, like the placement rules themselves:
    /// an easy rival is more careful with its treasury.
    pub fn rival_reserve_paydays(self) -> u32 {
        match self {
            Difficulty::Easy => 2,
            Difficulty::Normal | Difficulty::Hard => 1,
        }
    }

    /// Defences a rival may buy in one building decision.
    ///
    /// A hard rival hangs its door and still has the decision to lay a trap;
    /// the other settings buy one.
    pub fn rival_defence_attempts(self) -> u32 {
        match self {
            Difficulty::Easy | Difficulty::Normal => 1,
            Difficulty::Hard => 2,
        }
    }

    /// Whether a rival lays traps at all. An easy rival only hangs doors.
    pub fn rival_uses_traps(self) -> bool {
        self != Difficulty::Easy
    }

    /// Ticks between a rival's spell decisions.
    ///
    /// The easy rival thinks at half speed and the hard one at double speed;
    /// [`RIVAL_SPELL_INTERVAL`] is the normal cadence.
    pub fn rival_spell_interval(self) -> u64 {
        match self {
            Difficulty::Easy => RIVAL_SPELL_INTERVAL * 2,
            Difficulty::Normal => RIVAL_SPELL_INTERVAL,
            Difficulty::Hard => (RIVAL_SPELL_INTERVAL / 2).max(1),
        }
    }
}

/// Sound-relevant moments. The terminal front end turns these into cues; the
/// core itself never touches audio devices.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GameEvent {
    /// An imp was ordered to dig.
    Dig,
    /// A tile was cleared or mined.
    Mined,
    /// A room, trap or door was built.
    Build,
    /// A creature joined the dungeon.
    Summon,
    /// A spell was cast.
    Cast,
    /// A hero died.
    HeroFell,
    /// A trap went off.
    Trap,
    /// The level was won.
    Victory,
    /// The heart was destroyed.
    Defeat,
}

/// Level names, one per campaign level, in the original campaign's order.
pub const LEVEL_NAMES: [&str; 20] = [
    "Warcry — Smilesville",
    "Enchantments — Sing-Song",
    "Greed — Ramshackle",
    "Snipers — Shadygrove",
    "Fear — Elmshadow",
    "Besieged — Sweetwater",
    "Caverns — Emberglow",
    "Aftermath — Snapdragon",
    "Ambush — Silverstream",
    "Smash — Woodsong",
    "Carnage — Sparklydell",
    "Scavenge — Goldenglade",
    "Conversion — Cherish",
    "Reap — Peachtree",
    "Crusade — Fluttershine",
    "Creep — Stonekeep",
    "Angelic — Moonshine",
    "Brotherhood — Cherry Blossom",
    "Interception — Butterscotch",
    "Regicide — Heartland",
];

/// The first realm's guardian is named in the walkthroughs; the last is the
/// king. Other realms keep the generic original title.
fn guardian_name(level: u32) -> &'static str {
    match level {
        0 => "Lord Antonius",
        19 => "King Reginald",
        _ => "the Lord of the Land",
    }
}

/// What a library research step unlocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResearchTarget {
    /// A `Rooms.kwd` record.
    Room(RoomKind),
    /// A `Creatures.kwd` record.
    Creature(CreatureKind),
    /// A `Traps.kwd` record.
    Trap(TrapKind),
    /// A `KeeperSpells.kwd` record.
    Spell(Spell),
}

/// One step of the realm's library research order.
///
/// The realm's `RESEARCH_ORDER` table (variable id 17, shipped in
/// `GlobalVariables.kwd`; no level overrides it) stores these as
/// `[type i32][id i32][points i32]`, where type 1 is a room, 2 a creature, 3 a
/// trap and 4 a spell — the availability table numbers doors 4 and spells 5,
/// so the two id spaces are not interchangeable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResearchStep {
    /// What the step unlocks.
    pub target: ResearchTarget,
    /// Research points the step costs.
    pub points: u32,
}

/// One ingredient slot of a temple sacrifice recipe (`SACRIFICES_ID`, id 43).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SacrificeItem {
    /// 0 none, 1 creature, 2 object, 3 spell.
    pub kind: u8,
    /// Record id inside that kind's table.
    pub id: u8,
}

/// Ingredient kind: a `Creatures.kwd` record.
pub const SACRIFICE_CREATURE: u8 = 1;
/// Reward kind: a `Creatures.kwd` record.
pub const SACRIFICE_REWARD_CREATURE: u8 = 1;
/// Reward kind: an `Objects.kwd` record (the `Special [ ... ]` rewards).
pub const SACRIFICE_REWARD_OBJECT: u8 = 2;

impl SacrificeItem {
    /// The slot for a Keeper creature, as the shipped recipes write them.
    pub fn creature(kind: CreatureKind) -> SacrificeItem {
        SacrificeItem {
            kind: SACRIFICE_CREATURE,
            id: kind.kwd_index(),
        }
    }

    /// Whether the slot is unused.
    pub fn is_empty(self) -> bool {
        self.kind == 0
    }

    /// The Keeper creature this slot names, if any.
    pub fn creature_kind(self) -> Option<CreatureKind> {
        if self.kind != SACRIFICE_CREATURE {
            return None;
        }
        CreatureKind::from_kwd_index(self.id)
    }

    /// The hero this slot names, if any.
    ///
    /// The shipped recipes name hero records this way too, which is why a
    /// captured hero can fill a slot. Firefly (12) and Rogue (24) are modelled
    /// separately from Fairy and Thief, so every named hero resolves.
    pub fn hero_kind(self) -> Option<HeroKind> {
        if self.kind != SACRIFICE_CREATURE {
            return None;
        }
        HeroKind::from_kwd_index(self.id)
    }

    /// The offering this slot accepts, if this port can hold it.
    fn offering_key(self) -> Option<OfferingKey> {
        self.creature_kind()
            .map(OfferingKey::Creature)
            .or_else(|| self.hero_kind().map(OfferingKey::Hero))
    }
}

/// One thing waiting in the temple, as the recipes compare it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OfferingKey {
    /// A Keeper creature.
    Creature(CreatureKind),
    /// A captured hero, by its `Creatures.kwd` type.
    Hero(HeroKind),
}

/// One temple sacrifice recipe (`SACRIFICES_ID`, variable 43).
///
/// The shipped record is
/// `[type1][id1][type2][id2][type3][id3][reward][speech]` plus an `i32` reward
/// value. The original widens it into a 31-byte entry in the world's table at
/// `world+0x2e00` (`world+0x639b` holds the count): three slots of a `u32`
/// type and a `u8` id, the item count, the reward and its data. All sixteen
/// shipped recipes ask for creatures; ten of them grant a creature and six
/// grant an `Objects.kwd` `Special [ ... ]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SacrificeRecipe {
    /// Up to three ingredients.
    pub items: [SacrificeItem; 3],
    /// 1 grants a creature, 2 an `Objects.kwd` special.
    pub reward: u8,
    /// `Creatures.kwd` or `Objects.kwd` record the reward names.
    pub reward_id: i32,
    /// Speech line id.
    pub speech: u8,
}

impl SacrificeRecipe {
    /// How many ingredients the recipe asks for.
    pub fn item_count(&self) -> usize {
        self.items.iter().filter(|item| !item.is_empty()).count()
    }

    /// The creature the recipe grants, if it grants one this port knows.
    pub fn reward_creature(&self) -> Option<CreatureKind> {
        if self.reward != SACRIFICE_REWARD_CREATURE {
            return None;
        }
        u8::try_from(self.reward_id)
            .ok()
            .and_then(CreatureKind::from_kwd_index)
    }

    /// The `Objects.kwd` special this recipe grants, if any.
    pub fn reward_object(&self) -> Option<TempleReward> {
        if self.reward != SACRIFICE_REWARD_OBJECT {
            return None;
        }
        TempleReward::from_object_id(self.reward_id)
    }

    /// Whether this port can carry the recipe out: every ingredient is one
    /// this port can hold and the reward is one it can pay.
    ///
    /// A Keeper creature or a captured hero fills a slot, and every hero
    /// record the recipes name has a [`HeroKind`]. An `Objects.kwd` reward is
    /// playable when it is one of the four specials the shipped recipes grant,
    /// all of which have a recovered effect (see [`TempleReward`]).
    pub fn is_playable(&self) -> bool {
        self.item_count() >= 2
            && self
                .items
                .iter()
                .all(|item| item.is_empty() || item.offering_key().is_some())
            && (self.reward_creature().is_some() || self.reward_object().is_some())
    }

    /// Whether `keys` are exactly this recipe's ingredients, in any order.
    fn accepts(&self, keys: &[OfferingKey]) -> bool {
        self.item_count() == keys.len() && self.accepts_prefix(keys)
    }

    /// Whether `keys` can be extended to this recipe's full set.
    fn accepts_prefix(&self, keys: &[OfferingKey]) -> bool {
        if self.item_count() < keys.len() {
            return false;
        }
        let mut slots = self.items;
        for key in keys {
            let Some(slot) = slots
                .iter_mut()
                .find(|item| item.offering_key() == Some(*key))
            else {
                return false;
            };
            *slot = SacrificeItem::default();
        }
        true
    }
}

/// Mana a `Mana Boost` reward or special object restores.
///
/// The special's body `0x49affd` adds the global `DAT_006dd640` to the
/// player's mana (`+0xff2`). That global is variable 28 (setter `0x510b9f`),
/// which `GlobalVariables.kwd` ships as 50000 and no level overrides. The
/// port clamps the result to the realm's mana ceiling.
pub const TEMPLE_MANA_BOOST: u32 = 50_000;

/// Imps a `Receive Imps` reward brings.
///
/// The body `0x49b810` spawns the byte `DAT_006dd9fa`, which is variable 188
/// (setter `0x5111be`); `GlobalVariables.kwd` ships it as 10 and no level
/// overrides it. The body levels each arrival four times, which is level 5.
pub const TEMPLE_RECEIVE_IMPS: u32 = 10;
/// Level a `Receive Imps` arrival starts at: one, raised four times.
pub const TEMPLE_IMP_LEVEL: u8 = 5;
/// Gold a placed `Increase Gold` special adds, unless the level's variable
/// 27 overrides it.
///
/// The special's body `0x49b5a0` holds a budget of `DAT_006dd63c` and spends
/// it topping up each treasury room (tiles times the gold-per-tile global
/// `DAT_006dd62c`) and the heart (`0x6dd630 << 4`), handing any leftover
/// straight to the player. `DAT_006dd63c` is variable 27 (setter `0x510b92`),
/// shipped as 10000; `Level17` overrides it to 50000. FreeDKII has no treasury
/// capacity model, so it adds the whole budget in one go.
pub const SPECIAL_GOLD: u32 = 10_000;
/// Ticks a placed `Stun Imps` special leaves every enemy imp jobless.
///
/// The original gives the imp job `0xce`; the port has no that job, so it
/// holds the imp's stun timer instead. Ten seconds matches the shipped fear,
/// freeze and guard-post durations.
pub const SPECIAL_STUN_TICKS: u8 = 10 * TICKS_PER_SECOND as u8;

/// A temple reward that is an `Objects.kwd` `Special [ ... ]` object.
///
/// Five of the shipped sixteen recipes grant an object; between them they name
/// four specials: Reveal Map (118), Make Safe (119), Mana Boost (122) and
/// Receive Imps (124, in two recipes). Their bodies are recovered from the
/// object method `FUN_0049aee0`; this enum is the subset a recipe can pay, and
/// [`World::apply_temple_reward`] applies each with the port's own machinery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TempleReward {
    /// 118 `Special [ Reveal Map ]`.
    RevealMap,
    /// 119 `Special [ Make Safe ]`.
    MakeSafe,
    /// 122 `Special [ Mana Boost ]`.
    ManaBoost,
    /// 124 `Special [ Receive Imps ]`.
    ReceiveImps,
}

impl TempleReward {
    /// Every special a shipped recipe grants.
    pub const ALL: [TempleReward; 4] = [
        TempleReward::RevealMap,
        TempleReward::MakeSafe,
        TempleReward::ManaBoost,
        TempleReward::ReceiveImps,
    ];

    /// Its 1-based `Objects.kwd` record.
    pub fn object_id(self) -> u8 {
        match self {
            TempleReward::RevealMap => 118,
            TempleReward::MakeSafe => 119,
            TempleReward::ManaBoost => 122,
            TempleReward::ReceiveImps => 124,
        }
    }

    /// The special an `Objects.kwd` record names, if a recipe can grant it.
    pub fn from_object_id(id: i32) -> Option<TempleReward> {
        u8::try_from(id).ok().and_then(|id| {
            TempleReward::ALL
                .iter()
                .copied()
                .find(|reward| reward.object_id() == id)
        })
    }

    /// Display name, as `Objects.kwd` spells it.
    pub fn name(self) -> &'static str {
        match self {
            TempleReward::RevealMap => "Reveal Map",
            TempleReward::MakeSafe => "Make Safe",
            TempleReward::ManaBoost => "Mana Boost",
            TempleReward::ReceiveImps => "Receive Imps",
        }
    }

    /// What the reward does in this port, for the log and the temple panel.
    pub fn description(self) -> &'static str {
        match self {
            TempleReward::RevealMap => "the map is revealed",
            TempleReward::MakeSafe => "your dungeon's walls are made safe",
            TempleReward::ManaBoost => "your mana is restored",
            TempleReward::ReceiveImps => "imps arrive to serve you",
        }
    }
}

/// What the temple did with an offering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SacrificeOutcome {
    /// The temple is holding the creatures until a recipe is complete.
    Waiting {
        /// How many creatures are waiting, up to the three slots.
        offered: usize,
    },
    /// A recipe completed and the temple granted its creature reward.
    Granted {
        /// The creature that appeared.
        creature: CreatureKind,
    },
    /// A recipe completed and the temple granted one of its `Objects.kwd`
    /// specials.
    GrantedSpecial {
        /// The special the temple applied.
        object: TempleReward,
    },
    /// No shipped recipe can use these creatures; nothing was consumed.
    Refused,
}

/// What the possessed creature's attack order names, the target its group
/// turns on.
///
/// The executable's possession click handler (`0x5083e0`) has an attack path
/// beside the add-to-group branch: it resolves a thing id through player
/// vtable slot `+0x334`, stamps it with the `0x50b3c0` tick and stores both
/// in the player record (`PossessedTargetTag` at `+0x4c3`,
/// `PossessedTargetAttackTime` at `+0x4c5`), the shipped manual's "will
/// attack anything that you attack" (15.3.1). The port models heroes and
/// rival creatures, so those are the two namable things. The tag does not
/// stand forever: the per-player update (`FUN_00480e40`, gated on
/// `player+0x3e5 & 0x80`) clears it once `PossessedTargetAttackTime +
/// DAT_006dd618 * 3 < FUN_0050b3c0()`, thirteen counter ticks past the
/// click (see [`POSSESSED_TARGET_WINDOW`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PossessedTarget {
    /// A hero, by stable id.
    Hero(u32),
    /// A rival Keeper's creature, by stable id.
    Creature(u32),
}

/// How long a named attack target stands, in world ticks.
///
/// The per-player update (`FUN_00480e40`, gated on `player+0x3e5 & 0x80`)
/// clears `PossessedTargetTag` once `PossessedTargetAttackTime +
/// DAT_006dd618 * 3 < FUN_0050b3c0()`. The cadence word is the level's
/// `+0x1182` (`FUN_00562440` copies it to the settings block's `+0x12b6`,
/// whence `FUN_005123a0` loads the global), 4 in every shipped level, so
/// the window is 3 × 4 = 12; the strict comparison clears the tag on the
/// thirteenth tick past the stamp. The port's [`World::tick`] is its own
/// per-step turn counter, the analogue of `0x50b3c0`, so the same count
/// applies. Level (re)init zeroes both fields (`FUN_0047f730`), and only
/// the click handler writes them; the remaining reader (`FUN_00488270`) is
/// the debug dump, so nothing else consumes the tag.
pub const POSSESSED_TARGET_WINDOW: u64 = 12;

/// The game.
#[derive(Clone, Debug)]
pub struct World {
    /// Campaign level, 0-based.
    pub level: u32,
    /// The retail map's own code — `20`, `11c`, `6a` — once the level was read
    /// from `Data/editor/maps`, for the install's high-score table.
    pub level_code: Option<String>,
    /// The shipped map's name when this game is a single map rather than a
    /// campaign level: the Setup screen's skirmish maps and the secret
    /// levels, which are not part of the twenty-realm campaign. `None` in
    /// the campaign.
    pub map_name: Option<String>,
    /// Which part of a split campaign level this map is: 0 for the first and
    /// unsuffixed map, 1 for `b`, 2 for `c`. The original's realm 6 is two
    /// maps, 11 is three and 15 is two; every part is a mission of its own.
    pub map_part: u8,
    /// Whether this is a campaign game.
    pub campaign: bool,
    /// Difficulty setting.
    pub difficulty: Difficulty,
    /// Seed this world was generated from.
    pub seed: u64,
    /// Ticks elapsed.
    pub tick: u64,
    /// Treasury.
    pub gold: u32,
    /// Total gold mined, for the end-of-level report.
    pub gold_mined: u32,
    /// Keeper mana.
    pub mana: u32,
    /// Full mana bar, from the level's variables.
    pub mana_max: u32,
    /// Ticks between paydays, from the level's variables.
    pub payday_interval: u64,
    /// Gold a placed `Increase Gold` special adds, variable 27.
    pub special_gold: u32,
    /// Imps the free-imp rule keeps in the dungeon.
    pub imp_minimum: u32,
    /// Ticks between free imps while below [`World::imp_minimum`].
    pub free_imp_interval: u64,
    /// Highest level the training room teaches, from variable 126. The combat
    /// pit is not capped, and neither is an experience-granting object or the
    /// Increase Level spell.
    pub training_max_level: u32,
    /// The level's authored trigger tree, once a real level supplies one.
    pub script: Option<script::Script>,
    /// Flags, timers and messages the script has produced.
    pub script_state: script::ScriptState,
    /// Research accumulated.
    pub research: u32,
    /// Manufacturing points the workshops have banked.
    ///
    /// The original keeps the word on the room itself (`room+0x217`); the
    /// core has no room entities, so every workshop feeds one pool.
    pub manufacturing: u32,
    /// The realm's library research order, in table order.
    pub research_order: Vec<ResearchStep>,
    /// Index of the step the library is working on.
    pub research_step: usize,
    /// Research points banked toward the current step.
    pub research_progress: u32,
    /// The realm's temple sacrifice recipes, in table order.
    pub sacrifices: Vec<SacrificeRecipe>,
    /// Sacrifices the temple has completed this level.
    pub sacrifices_made: u32,
    /// Rooms the realm lets the Keeper build, in menu order.
    pub available_rooms: Vec<RoomKind>,
    /// Creatures a claimed portal may recruit in this realm.
    pub available_creatures: Vec<CreatureKind>,
    /// The level's `CREATURE_POOL` rows for the Keeper: the creatures its
    /// portal still owes, one entry per creature, in table order. `None` when
    /// the realm ships no pool (generated campaign levels), which leaves the
    /// room-and-availability table to choose.
    pub portal_roster: Option<Vec<CreatureKind>>,
    /// Traps the realm's workshop may make.
    pub available_traps: Vec<TrapKind>,
    /// Doors the realm's workshop may make.
    pub available_doors: Vec<DoorKind>,
    /// Spells the realm's spell book offers.
    pub available_spells: Vec<Spell>,
    /// Dungeon heart hit points.
    pub heart_hp: i32,
    /// Dungeon heart maximum; later levels have a tougher heart.
    pub heart_max: i32,
    /// The side whose creature struck the Keeper's heart last, and therefore
    /// the side that felled it. The original keeps the attacker's owner word on
    /// the heart (`+0x36`, written by the damage entry `0x4a98b0`) and the
    /// heart's type-change cleanup copies it onto the owner's
    /// `KilledByPlayerId` (`+0x132`, `0x49290b`) — the same writer that hands a
    /// rival Keeper its killer. `None` while the heart stands; `Some(GOOD_PLAYER)`
    /// when the heroes felled it, `Some(id)` for a rival or wild side. Not
    /// saved: a fallen heart ends the game.
    pub heart_killed_by: Option<u8>,
    /// Map.
    pub grid: Grid,
    /// Creatures.
    pub creatures: Vec<Creature>,
    /// The attacker's combat list: up to [`COMBAT_LINK_SLOTS`] opponents, in
    /// the order they were engaged.
    ///
    /// This is the port's half of the recovered ring: the original keeps two
    /// eight-word lists and its attack pass (`0x480772`) walks them in order,
    /// taking the first live id. What the original uses to *choose* an id is
    /// one of the five category target-finders dispatched on definition
    /// `+0x67e`, only partly decoded, so the port fills the list with the
    /// opponent it picks by proximity and then prefers a live entry over a
    /// fresh pick. That keeps an engagement stable the way the ring does,
    /// without claiming the original's population rule. Not saved.
    pub combat_links: BTreeMap<u32, [Option<CombatTarget>; COMBAT_LINK_SLOTS]>,
    /// The Keeper's selected creature group, in selection order.
    ///
    /// The original keeps a per-player set (`player+0x24d`) plus a cached
    /// count (`+0x47b`) that condition 73 compares against. Only the human
    /// Keeper's set is modelled, as there is no AI grouping.
    pub group: Vec<u32>,
    /// Most creatures one group may hold, from variable 223
    /// `MAXIMUM_GROUP_NUMBER_OF_FOLLOWERS` (shipped 8).
    pub group_cap: u32,
    /// Heroes.
    pub heroes: Vec<Hero>,
    /// Trigger chain each hero runs, by hero id.
    ///
    /// A placed good creature and every party member carry a condition id at
    /// +24 of their `Things.kld` record, the same word a keeper creature
    /// keeps its `TriggerRoot` in. The original stores it on the behaviour;
    /// [`Hero`] is a combat record with no tree, so the world keeps it here.
    /// A chain runs every tick with that hero as the subject.
    pub hero_trees: std::collections::BTreeMap<u32, u16>,
    /// The creatures and heroes holding a realm's Portal Gem.
    ///
    /// Action 20 `Attach Portal Gem` gives the thing whose tree fired it a
    /// carried object (class 0x1c) and stores its id at the thing's `+0x3c2`.
    /// The core keeps no carried-object things; it records the holder here so
    /// the Gem falls with it. The shipped campaign gives the Gem to a good
    /// creature or party member this way in fourteen of its map files.
    pub gem_carriers: std::collections::BTreeSet<script::Subject>,
    /// Computer Keepers the level placed.
    pub rivals: Vec<RivalKeeper>,
    /// Traps.
    pub traps: Vec<Trap>,
    /// Rolling boulders a boulder trap has spawned.
    pub rolling_boulders: Vec<RollingBoulder>,
    /// Doors.
    pub doors: Vec<Door>,
    /// Loose gold piles, each waiting for an imp to haul it in.
    pub gold_piles: Vec<GoldPile>,
    /// Loose Portal Gems placed by action 2 or by `Things.kld` object 28.
    pub portal_gems: Vec<PortalGem>,
    /// `Objects.kwd` specials the map placed and the Hand has not used.
    pub specials: Vec<PlacedSpecial>,
    /// `Objects.kwd` spell books the map placed and the Hand has not read.
    pub spellbooks: Vec<PlacedSpellbook>,
    /// Trap and door crates, each waiting for an imp to haul it to the
    /// workshop.
    pub crates: Vec<Crate>,
    /// Crates an imp has hauled in, each one free placement of what it holds.
    pub spares: Vec<CrateKind>,
    /// Every bridge the Keeper built, with the water or lava beneath it.
    /// Selling a bridge puts that hazard back.
    pub bridge_under: Vec<((i32, i32), Tile)>,
    /// Captured heroes.
    pub prisoners: Vec<Prisoner>,
    /// Where the heart is.
    pub heart_at: (i32, i32),
    /// Where heroes arrive.
    pub gate_at: (i32, i32),
    /// The level's per-level percentage curves.
    pub curves: LevelCurves,
    /// The spell target picker's cone in degrees, `GlobalVariables.kwd`
    /// variable 187 overlaid with the level's own `Variables.kld`.
    pub spell_cone: i32,
    /// Waves released so far.
    pub waves_spawned: u32,
    /// Waves this level sends in total.
    pub waves_total: u32,
    /// How many of the heroes at the front of [`World::heroes`] the realm
    /// placed, rather than a wave spawning. Counted when the scenario loads,
    /// and the split the garrison is released by.
    pub placed_heroes: u32,
    /// Ticks until the next summon may be called.
    pub summon_cooldown: u32,
    /// The heroes' dig route to the heart: the cost, in tiles of work, of
    /// reaching the heart from every tile a hero could dig its way from.
    ///
    /// Worked out the first time a hero has no road, then reused: walls only
    /// come down, so a route through them stays good. It is derived state, not
    /// part of the save — a reloaded game works it out again when it needs it.
    pub hero_dig_field: Option<Vec<u32>>,
    /// Recent events, newest last.
    pub log: Vec<String>,
    /// Set once the game ends.
    pub outcome: Option<Outcome>,
    /// Set when the final campaign level is won.
    pub campaign_complete: bool,
    /// The realm's guardian has fallen and its Portal Gem is unguarded.
    pub gem_claimed: bool,
    /// The guardian was defeated this level.
    pub boss_slain: bool,
    /// Creatures that have come through the portal.
    pub portal_arrivals: u32,
    /// Ticks left on the draw block a departure sets (`0x4510e0`).
    pub portal_block: u32,
    /// Each claimed portal room's walk record, keyed by the room's first
    /// tile in scan order. `FUN_004d10a0` keeps the stamp and the counted
    /// admissions on the portal room thing itself (`+0x49`, `+0x4d`:
    /// `0x4d1080` clears both when the room is set up and `0x4d1a31` bumps
    /// the count after `0x4d1de0` builds a creature through it), so every
    /// portal walks on its own schedule and squares only its own admissions.
    /// A room that goes away takes its record with it; the records ride in
    /// the save's `portal_walks` line.
    pub portal_walks: BTreeMap<(i32, i32), PortalWalk>,
    /// The level's walk base (`+ setting slot 3`): `GlobalVariables.kwd`
    /// record 3, 25 shipped, overridden by five levels (level 1 uses 18,
    /// `Secret1` 10000 — its portal never walks). The loader adopts the
    /// merged value; generated levels keep [`PORTAL_WALK_BASE`].
    pub portal_walk_base: u32,
    /// The level's walk interval (`x setting slot 19`): the level's cadence
    /// word every shipped level ships as 4, not a file variable. Same
    /// adoption as the base.
    pub portal_walk_interval: u32,
    /// Chickens wandering the dungeon's hatcheries, laid by
    /// [`World::run_hatcheries`] and eaten whole by hungry creatures.
    pub chickens: Vec<Chicken>,
    /// The level's hatchery base (`x setting slot 18`): record 20, 25
    /// shipped, overridden nowhere. Same adoption as the portal base.
    pub hatchery_base: u32,
    /// Per-side live-chicken ceiling (`GlobalVariables.kwd` record 86): 12
    /// shipped, overridden nowhere. Same adoption as the hatchery base; the
    /// original gates `[player + 0x1c1] < 0x6dd953` at `0x4d3726`.
    pub chicken_cap: u32,
    /// The level clock each Keeper's hatchery last laid on: the port's
    /// per-owner `+0x49` stamp. The original stamps each room separately;
    /// one clock per owner is the port's simplification.
    hatchery_last: std::collections::BTreeMap<u8, u64>,
    /// Heroes slain (captured heroes do not count).
    pub heroes_slain: u32,
    /// Campaign score.
    pub score: u32,
    /// Recent sound cues, oldest first. Front ends may drain this.
    pub events: Vec<GameEvent>,
    /// Tiles imps have been told to dig, in order.
    pub dig_orders: Vec<(i32, i32)>,
    /// The creature the player is possessing, while possession lasts.
    possessed: Option<u32>,
    /// The enemy the possessed creature's attack order named, while it stands.
    possessed_target: Option<PossessedTarget>,
    /// The [`World::tick`] the attack order was named on. The original
    /// stores the `0x50b3c0` tick beside its tag (`+0x4c5`) and its update
    /// clears the tag thirteen ticks later; this is the port's stamp.
    possessed_target_tick: u64,
    next_id: u32,
    rng: Rng,
}

/// A creature the level author placed in the dungeon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedCreature {
    /// Creature type.
    pub kind: CreatureKind,
    /// Starting experience level, 1 to [`MAX_LEVEL`].
    pub level: u32,
    /// Tile the level places it on.
    pub at: (i32, i32),
    /// Hit points as a percentage of the maximum, as `Things.kld` stores it.
    pub health_percent: u32,
    /// Gold the author gave it, the thing record's gold field. The original
    /// starts the creature's carried gold (`+0x3fa`) with it, which condition
    /// 37 reads and payday spends before the treasury.
    pub gold: u32,
    /// The creature's own trigger tree, the thing record's word at +24; zero
    /// runs none. The port walks it every tick with this creature as the
    /// subject.
    pub trigger: u16,
}

/// A computer Keeper a level places, with the army its author gave it.
///
/// Nine campaign maps ship rival dungeons: their `Players.kld` names the
/// Keeper and its 5x5 heart is painted on the map, and `Things.kld` places
/// creatures for it. The names are the originals — Gormagon, Asmodeus,
/// Belial, Kronos, Morgana, Raksha, Malachai, Malleus, Harkan, Carrion,
/// Nemesis, Fabian and Faust.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacedKeeper {
    /// The player's `Players.kld` id, 4 and up in the campaign.
    pub id: u8,
    /// The name the file gives it.
    pub name: String,
    /// `Players.kld` AI personality byte.
    pub personality: u8,
    /// Gold the author gave it.
    pub gold: u32,
    /// Mana the author gave it.
    pub mana: u32,
    /// The centre of its dungeon heart, from the map's owned heart tiles.
    pub heart_at: (i32, i32),
    /// The creatures the file places for it.
    pub creatures: Vec<PlacedCreature>,
    /// The creatures its own `Variables.kld` `CREATURE_POOL` rows name, in
    /// table order. The original's portal consumes those rows for that
    /// player, so a rival's army can grow from its shipped record.
    pub roster: Vec<CreatureKind>,
}

/// One portal room's walk record.
///
/// The original keeps both words on the room thing: `0x4d1080` clears them
/// when the room is set up, `0x4d10a0` restamps `+0x49` whenever a walk is
/// due, and `0x4d1a31` bumps the admitted count `+0x4d` after `0x4d1de0`
/// builds a creature through that room. The wait is squared on the room's
/// own admissions, so two portals of one Keeper walk independently.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PortalWalk {
    /// The level clock the room's walk last fired on (`+0x49`).
    pub stamp: u64,
    /// Creatures this room has admitted (`+0x4d`).
    pub admitted: u32,
}

/// A computer Keeper in the running game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RivalKeeper {
    /// `Players.kld` id.
    pub id: u8,
    /// Name, for the log and the HUD.
    pub name: String,
    /// AI personality byte from `Players.kld`.
    pub personality: u8,
    /// Its purse: the gold `Players.kld` gave it, then what its Casino tiles
    /// yield through [`World::run_rival_economy`], less what its builders,
    /// doors, traps and paydays spend. The rooms it builds are instant, so it
    /// keeps no workshop points and pays only gold for a defence (see
    /// `PORTING.md`).
    pub gold: u32,
    /// Mana the file gave it.
    pub mana: u32,
    /// Centre of its heart chamber.
    pub heart_at: (i32, i32),
    /// Its heart's hit points.
    pub heart_hp: i32,
    /// Its heart's maximum hit points.
    pub heart_max: i32,
    /// The player id that struck its heart last, which is the side that fells
    /// it. The original keeps that word on the heart itself: the damage entry
    /// `0x4a98b0` stores the attacker's owner id at heart`+0x36` (`0x4a98c3`),
    /// and when a thing of type `0x0d` leaves its type (`0x49290b`, inside
    /// `0x4927b0`) the cleanup copies it onto the owner thing's
    /// `KilledByPlayerId` at `+0x132`. `None` while the heart stands; `Some(0)`
    /// is the Keeper, whose own creatures own as id 0 here.
    pub killed_by: Option<u8>,
    /// The creatures its `CREATURE_POOL` rows still hold, in table order.
    pub roster: Vec<CreatureKind>,
    /// How many of [`RivalKeeper::roster`] its portal has already drawn.
    pub roster_next: usize,
    /// This rival's portal walk records, keyed like the Keeper's (see
    /// [`World::portal_walks`]).
    pub portal_walks: BTreeMap<(i32, i32), PortalWalk>,
    /// The rooms its own `AVAILABILITY` rows open.
    pub available_rooms: Vec<RoomKind>,
    /// The spells its own rows offer.
    pub available_spells: Vec<Spell>,
    /// The traps its own rows let its workshop make.
    pub available_traps: Vec<TrapKind>,
    /// The doors its own rows let it hang.
    pub available_doors: Vec<DoorKind>,
    /// The library steps its own researchable rows allow, in realm order.
    pub research_order: Vec<ResearchStep>,
    /// Index of the step its library studies next.
    pub research_step: usize,
    /// Research points banked toward that step.
    pub research_progress: u32,
}

impl RivalKeeper {
    /// Whether its dungeon heart still stands.
    pub fn alive(&self) -> bool {
        self.heart_hp > 0
    }

    /// Whether this Keeper's own availability rows let it raise the room.
    /// Bridges are not in the level's room list, so they stay open to it.
    pub fn room_available(&self, room: RoomKind) -> bool {
        room.is_bridge() || self.available_rooms.contains(&room)
    }

    /// Whether its own spell book offers the spell.
    pub fn spell_available(&self, spell: Spell) -> bool {
        self.available_spells.contains(&spell)
    }

    /// The library step it studies next, if its rows leave one.
    pub fn research_target(&self) -> Option<ResearchStep> {
        self.research_order.get(self.research_step).copied()
    }

    /// Percent of the current step's points banked, 0 to 100.
    pub fn research_percent(&self) -> u32 {
        match self.research_target() {
            Some(step) if step.points > 0 => {
                let percent = u64::from(self.research_progress) * 100 / u64::from(step.points);
                (percent as u32).min(100)
            }
            Some(_) => 100,
            None => 0,
        }
    }
}

/// A hero the level author placed in the dungeon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedHero {
    /// Hero type.
    pub kind: HeroKind,
    /// Experience level, 1 to [`MAX_LEVEL`].
    pub level: u32,
    /// Tile the level places it on.
    pub at: (i32, i32),
    /// Hit points as a percentage of the maximum.
    pub health_percent: u32,
    /// Whether this is a named lord rather than a common soldier.
    pub boss: bool,
    /// Condition node the hero's own trigger tree starts at, the record's
    /// word at +24. Zero means the hero runs no tree.
    pub trigger: u16,
    /// Gold the author gave it, the record's gold field.
    ///
    /// This is the manual's Hero Bounty: "certain enemy creatures and heroes
    /// carry far more cash on them". It joins the kind's own bounty, so the
    /// purse is collected when the hero falls.
    pub gold: u32,
}

/// A door the level author placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedDoor {
    /// Tile.
    pub at: (i32, i32),
    /// Door type, from the `Doors.kwd` record the map stores.
    pub kind: DoorKind,
    /// The player the record names as its owner.
    pub owner: u8,
}

/// A trap the level author placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedTrap {
    /// Tile.
    pub at: (i32, i32),
    /// Trap type, from the `Traps.kwd` record the map stores.
    pub kind: TrapKind,
    /// Uses the author gave it, `Things.kld`'s shots byte.
    pub charges: u8,
    /// The player the record names as its owner.
    pub owner: u8,
}

/// A pile of loose gold the level author placed.
///
/// `Things.kld` records the `Objects.kwd` rows `Gold`, `Gold Bag` and
/// `Gold Pile 1` (ids 1 to 3) with the pile's gold in the record's money
/// field. The pile lies where it was painted until an imp carries it to the
/// treasury.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GoldPile {
    /// Tile.
    pub at: (i32, i32),
    /// Gold in the pile.
    pub amount: u32,
}

/// A loose Portal Gem on the dungeon floor.
///
/// Action 2 `Create Portal Gem` is a thing creator: its record is `[object
/// type][player][0][0][x u16][y u16]`, and the original creates the object at
/// the named tile through `FUN_004ae5f0`. Every shipped record names
/// `Objects.kwd` 28, `Portal Gem`, for the Good Player. The thing lies on the
/// map until something claims it; the executable's pickup path is not recovered,
/// so this port keeps the object visible and inert rather than inventing a
/// claim rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PortalGem {
    /// Tile.
    pub at: (i32, i32),
    /// The `Players.kld` id the action named; 1 is the Good Player.
    pub owner: u8,
}

/// A laid chicken wandering its owner's hatchery.
///
/// Thing type `0x2f`, created by `FUN_004ae5f0(0x2f, owner, pos)` from the
/// laying routine `FUN_004d3480` and eaten by `FUN_004d38d0` (whose entry
/// gate insists on `thing+0x12b == 0x2f`, even though `Objects.kwd` row 47
/// names that id `Egg`): the routine first counts the type-`0x23`
/// things (`Objects.kwd` 35, `Chicken Coop`) already on the room's tiles
/// and picks a random one as the pattern. The bird itself never fights,
/// works or carries anything, and the hand cannot pick it up: it is food.
/// One bird sates a `hunger_step`th of the 0..100 bar and heals by
/// `health_per_chicken`, the manual's per-chicken columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chicken {
    /// Stable id, drawn from the world's shared counter.
    pub id: u32,
    /// The `Players.kld` id of the Keeper whose hatchery laid it.
    pub owner: u8,
    /// Tile.
    pub at: (i32, i32),
}

/// A trap or door the level author left in a crate.
///
/// `Things.kld` records the `Objects.kwd` crate rows — `Crate Spike`, `Crate
/// Gas`, `Crate Sentry`, `Crate Fear` and their siblings, plus the `Crate ...
/// Door` and `Crate Barricade` rows — with no other payload: the row itself
/// says what the crate holds. It lies where it was painted until an imp hauls
/// it to the workshop, where it becomes one free placement of that trap or
/// door.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crate {
    /// Tile.
    pub at: (i32, i32),
    /// What the crate holds.
    pub contents: CrateKind,
}

/// A `Special [ ... ]` object the level author placed.
///
/// `Things.kld` objects 117 to 129 are the thirteen special pickups; the
/// campaign places 180 of them across its 56 maps. The original uses one by
/// carrying it and putting it down: the drop runs the object's own method
/// `FUN_0049aee0`, whose ids are these `Objects.kwd` rows. FreeDKII stages the
/// object where the author painted it and applies the same effect with
/// [`World::use_special_at`] when the Hand clicks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedSpecial {
    /// Tile.
    pub at: (i32, i32),
    /// 1-based `Objects.kwd` record, 117 `Increase Level` to 129 `Locate
    /// Hidden Land`.
    pub object_id: u8,
}

impl PlacedSpecial {
    /// Display name, as `Objects.kwd` spells it.
    pub fn name(self) -> &'static str {
        match self.object_id {
            117 => "Increase Level",
            118 => "Reveal Map",
            119 => "Make Safe",
            120 => "Destroy Walls",
            121 => "Increase Gold",
            122 => "Mana Boost",
            123 => "Stun Imps",
            124 => "Receive Imps",
            125 => "Make Happy",
            126 => "Make Unhappy",
            127 => "Kill Creatures",
            128 => "Heal All",
            129 => "Locate Hidden Land",
            _ => "Special",
        }
    }
}

/// A `Spell Book` object the level author placed.
///
/// `Objects.kwd` record 3 is the spell book; its editor field holds the
/// 1-based `KeeperSpells.kwd` row the book teaches (record 1 `Sight Of Evil`,
/// 6 `Thunderbolt`, 11 `Chicken`, ...). Nine shipped maps place one, all of
/// them skirmish maps. The original's own pickup runs through the hand; the
/// port follows its special-object policy and teaches the spell when the
/// Hand clicks the book, removing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedSpellbook {
    /// Tile.
    pub at: (i32, i32),
    /// 1-based `KeeperSpells.kwd` row, as the object record stores it.
    pub spell_id: u8,
}

impl PlacedSpellbook {
    /// The Keeper spell the row names, when the port models it.
    pub fn spell(self) -> Option<Spell> {
        Spell::from_kwd_index(self.spell_id)
    }

    /// Display name, from the spell table or the raw row.
    pub fn name(self) -> String {
        match self.spell() {
            Some(spell) => spell.name().to_string(),
            None => format!("spell record {}", self.spell_id),
        }
    }
}

/// The trap or door inside a crate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrateKind {
    /// A trap crate.
    Trap(TrapKind),
    /// A door crate.
    Door(DoorKind),
}

impl CrateKind {
    /// Display name of what the crate holds.
    pub fn name(self) -> &'static str {
        match self {
            CrateKind::Trap(kind) => kind.name(),
            CrateKind::Door(kind) => kind.name(),
        }
    }

    /// The two save words naming the contents: `trap spike`, `door wooden`.
    pub fn save_words(self) -> (&'static str, &'static str) {
        match self {
            CrateKind::Trap(kind) => ("trap", kind.token()),
            CrateKind::Door(kind) => ("door", kind.token()),
        }
    }

    /// Parse the two save words back.
    pub fn parse(kind: &str, token: &str) -> Option<CrateKind> {
        match kind {
            "trap" => TrapKind::parse(token).map(CrateKind::Trap),
            "door" => DoorKind::parse(token).map(CrateKind::Door),
            _ => None,
        }
    }
}

/// The starting state a real level file supplies.
///
/// `Things.kld` and `Players.kld` carry the placed creatures, the placed
/// heroes, the human player's starting gold and the doors and traps its
/// author placed. A [`Scenario`] hands those to the core instead of the
/// generated starter army, so a retail level begins with exactly the
/// creatures its author placed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scenario {
    /// Starting treasury, when the level file names it.
    pub starting_gold: Option<u32>,
    /// Starting mana, when the level file names it.
    pub starting_mana: Option<u32>,
    /// Keeper creatures, already filtered to the human player.
    pub creatures: Vec<PlacedCreature>,
    /// Computer Keepers with the armies they were given.
    pub rivals: Vec<PlacedKeeper>,
    /// Free-roaming creatures the map authors (record 198). They belong to no
    /// Keeper and attack heroes and Keeper creatures alike.
    pub neutrals: Vec<PlacedCreature>,
    /// Heroes standing in the dungeon when the level begins.
    pub heroes: Vec<PlacedHero>,
    /// Doors already hung, each keeping the player that owns it.
    pub doors: Vec<PlacedDoor>,
    /// Traps already laid, each keeping the player that owns it.
    pub traps: Vec<PlacedTrap>,
    /// Loose gold lying on the floor, waiting for an imp.
    pub gold_piles: Vec<GoldPile>,
    /// Loose Portal Gems the map's `Things.kld` places.
    pub portal_gems: Vec<PortalGem>,
    /// `Objects.kwd` specials the map's `Things.kld` places.
    pub specials: Vec<PlacedSpecial>,
    /// `Objects.kwd` spell books the map's `Things.kld` places.
    pub spellbooks: Vec<PlacedSpellbook>,
    /// Trap and door crates lying on the floor, waiting for an imp.
    pub crates: Vec<Crate>,
}

impl World {
    /// Start the campaign at level 0.
    pub fn campaign(seed: u64) -> World {
        World::start(seed, 0)
    }

    /// Start a campaign level on normal difficulty.
    pub fn start(seed: u64, level: u32) -> World {
        World::start_with(seed, level, Difficulty::Normal)
    }

    /// Start a campaign level on a chosen difficulty.
    pub fn start_with(seed: u64, level: u32, difficulty: Difficulty) -> World {
        let level = level.min(CAMPAIGN_LEVELS - 1);
        let (grid, heart_at, gate_at) = generate_level(level, seed);
        World::from_layout(level, seed, difficulty, grid, heart_at, gate_at)
    }

    /// Start a campaign level on a layout supplied by the caller.
    ///
    /// `grid` may be any size and shape; the original game's levels are
    /// 30x38 up to 121x66. `heart_at` and `gate_at` must lie inside it.
    /// Creatures still arrive at the heart, and waves still march from the
    /// gate, so a level read from the retail data plays like a generated one.
    pub fn from_layout(
        level: u32,
        seed: u64,
        difficulty: Difficulty,
        grid: Grid,
        heart_at: (i32, i32),
        gate_at: (i32, i32),
    ) -> World {
        let level = level.min(CAMPAIGN_LEVELS - 1);
        let mut scenario = Scenario {
            starting_gold: Some(difficulty.start_gold() + level * 60),
            starting_mana: Some(difficulty.start_mana() + level * 10),
            ..Scenario::default()
        };
        for _ in 0..4 + level as usize {
            scenario.creatures.push(PlacedCreature {
                kind: CreatureKind::Imp,
                level: 1,
                at: heart_at,
                health_percent: 100,
                gold: 0,
                trigger: 0,
            });
        }
        for _ in 0..2 + level as usize / 2 {
            scenario.creatures.push(PlacedCreature {
                kind: CreatureKind::Warlock,
                level: 1,
                at: heart_at,
                health_percent: 100,
                gold: 0,
                trigger: 0,
            });
        }
        World::from_scenario(level, seed, difficulty, grid, heart_at, gate_at, scenario)
    }

    /// Start a campaign level from the starting state a real level file
    /// supplies.
    ///
    /// Every placed creature and hero is spawned on its authored tile, at its
    /// authored experience level and health. The generated starter army is
    /// not added: the level's own `Things.kld` says who is in the dungeon.
    /// A level that ships no Keeper creature at all still receives two imps,
    /// because without a worker nothing can be dug and the realm would be
    /// unwinnable.
    pub fn from_scenario(
        level: u32,
        seed: u64,
        difficulty: Difficulty,
        grid: Grid,
        heart_at: (i32, i32),
        gate_at: (i32, i32),
        scenario: Scenario,
    ) -> World {
        World::from_scenario_curves(
            level,
            seed,
            difficulty,
            grid,
            heart_at,
            gate_at,
            scenario,
            LevelCurves::default(),
        )
    }

    /// Build the world with the level's own [`LevelCurves`].
    pub fn from_scenario_curves(
        level: u32,
        seed: u64,
        difficulty: Difficulty,
        grid: Grid,
        heart_at: (i32, i32),
        gate_at: (i32, i32),
        scenario: Scenario,
        curves: LevelCurves,
    ) -> World {
        let level = level.min(CAMPAIGN_LEVELS - 1);
        let mut rng = Rng(seed
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .wrapping_add(level as u64)
            | 1);
        let mut world = World {
            combat_links: BTreeMap::new(),
            level,
            level_code: None,
            map_name: None,
            map_part: 0,
            campaign: true,
            difficulty,
            seed,
            tick: 0,
            gold: scenario
                .starting_gold
                .unwrap_or_else(|| difficulty.start_gold() + level * 60),
            gold_mined: 0,
            mana: scenario
                .starting_mana
                .unwrap_or_else(|| difficulty.start_mana() + level * 10)
                .min(MANA_MAX),
            mana_max: MANA_MAX,
            hero_dig_field: None,
            payday_interval: PAYDAY_INTERVAL,
            special_gold: SPECIAL_GOLD,
            imp_minimum: MINIMUM_IMPS,
            free_imp_interval: FREE_IMP_INTERVAL,
            training_max_level: TRAINING_ROOM_MAX_LEVEL,
            script: None,
            script_state: script::ScriptState::default(),
            possessed: None,
            possessed_target: None,
            possessed_target_tick: 0,
            research: 0,
            manufacturing: 0,
            research_order: Vec::new(),
            research_step: 0,
            research_progress: 0,
            sacrifices: Vec::new(),
            sacrifices_made: 0,
            available_rooms: RoomKind::ALL.to_vec(),
            available_creatures: CreatureKind::ALL.to_vec(),
            portal_roster: None,
            available_traps: TrapKind::ALL.to_vec(),
            available_doors: DoorKind::ALL.to_vec(),
            available_spells: Spell::ALL.to_vec(),
            heart_hp: HEART_HP + level as i32 * 300,
            heart_max: HEART_HP + level as i32 * 300,
            heart_killed_by: None,
            grid,
            creatures: Vec::new(),
            group: Vec::new(),
            group_cap: 8,
            heroes: Vec::new(),
            hero_trees: std::collections::BTreeMap::new(),
            gem_carriers: std::collections::BTreeSet::new(),
            rivals: Vec::new(),
            traps: Vec::new(),
            rolling_boulders: Vec::new(),
            doors: Vec::new(),
            gold_piles: Vec::new(),
            portal_gems: Vec::new(),
            specials: Vec::new(),
            spellbooks: Vec::new(),
            crates: Vec::new(),
            spares: Vec::new(),
            bridge_under: Vec::new(),
            prisoners: Vec::new(),
            heart_at,
            gate_at,
            curves,
            spell_cone: SPELL_TARGET_CONE,
            waves_spawned: 0,
            waves_total: (5 + level).min(10),
            placed_heroes: 0,
            summon_cooldown: 0,
            log: Vec::new(),
            outcome: None,
            campaign_complete: false,
            gem_claimed: false,
            boss_slain: false,
            portal_arrivals: 0,
            portal_block: 0,
            portal_walks: BTreeMap::new(),
            portal_walk_base: PORTAL_WALK_BASE,
            portal_walk_interval: PORTAL_WALK_INTERVAL,
            chickens: Vec::new(),
            hatchery_base: HATCHERY_BASE,
            chicken_cap: CHICKEN_CAP_PER_SIDE,
            hatchery_last: std::collections::BTreeMap::new(),
            heroes_slain: 0,
            score: 0,
            events: Vec::new(),
            dig_orders: Vec::new(),
            next_id: 1,
            rng: Rng(rng.next_u32() as u64 | 1),
        };

        for placed in &scenario.creatures {
            let id = world.next_id;
            world.next_id += 1;
            let at = world.free_spot(placed.at);
            let mut creature = Creature::new(id, placed.kind, at);
            creature.owner = world.keeper_id();
            creature.trigger = placed.trigger;
            creature.purse = placed.gold;
            creature.curves = curves;
            creature.xp = curves.total_xp_for(placed.level.min(MAX_LEVEL));
            let max = creature.max_hp();
            creature.hp = (max * placed.health_percent.min(100) as i32 / 100).clamp(1, max);
            world.creatures.push(creature);
        }

        // A rival Keeper's authored army stands in its own dungeon from the
        // first tick. Its creatures carry the rival's id, so they defend its
        // ground instead of taking the player's orders.
        for placed in &scenario.rivals {
            let heart_hp = HEART_HP + level as i32 * 300;
            let keeper = RivalKeeper {
                id: placed.id,
                name: placed.name.clone(),
                personality: placed.personality,
                gold: placed.gold,
                mana: placed.mana,
                heart_at: placed.heart_at,
                heart_hp,
                heart_max: heart_hp,
                killed_by: None,
                roster: placed.roster.clone(),
                roster_next: 0,
                portal_walks: BTreeMap::new(),
                // Until the level loader applies the realm's per-player
                // availability, a rival starts with everything open, the same
                // defaults the world itself carries.
                available_rooms: RoomKind::ALL.to_vec(),
                available_spells: Spell::ALL.to_vec(),
                available_traps: TrapKind::ALL.to_vec(),
                available_doors: DoorKind::ALL.to_vec(),
                research_order: Vec::new(),
                research_step: 0,
                research_progress: 0,
            };
            for unit in &placed.creatures {
                let id = world.next_id;
                world.next_id += 1;
                let at = world.free_spot(unit.at);
                let mut creature = Creature::new(id, unit.kind, at);
                creature.owner = placed.id;
                creature.trigger = unit.trigger;
                creature.purse = unit.gold;
                creature.curves = curves;
                creature.xp = curves.total_xp_for(unit.level.min(MAX_LEVEL));
                let max = creature.max_hp();
                creature.hp = (max * unit.health_percent.min(100) as i32 / 100).clamp(1, max);
                world.creatures.push(creature);
            }
            world.log(format!(
                "{}'s dungeon lies in the rock, its heart at ({}, {}).",
                keeper.name, keeper.heart_at.0, keeper.heart_at.1
            ));
            world.rivals.push(keeper);
        }

        // Wild creatures stand where the map puts them and answer to no one.
        // They fight through the same rival pass, with the neutral player's id
        // and no heart of their own.
        if !scenario.neutrals.is_empty() {
            world.log("Wild creatures roam this realm.");
        }
        for placed in &scenario.neutrals {
            let id = world.next_id;
            world.next_id += 1;
            let at = world.free_spot(placed.at);
            let mut creature = Creature::new(id, placed.kind, at);
            creature.owner = NEUTRAL_PLAYER;
            creature.trigger = placed.trigger;
            creature.purse = placed.gold;
            creature.curves = curves;
            creature.xp = curves.total_xp_for(placed.level.min(MAX_LEVEL));
            let max = creature.max_hp();
            creature.hp = (max * placed.health_percent.min(100) as i32 / 100).clamp(1, max);
            world.creatures.push(creature);
        }

        for placed in &scenario.heroes {
            let id = world.next_id;
            world.next_id += 1;
            let at = world.free_spot(placed.at);
            // Heroes read the same two rows as Keeper creatures, at the level
            // their scenario gives them.
            let level = placed.level.min(MAX_LEVEL);
            let max_hp = (placed.kind.base_hp() * curves.health_percent(level) as i32 / 100
                * difficulty.hero_hp_percent()
                / 100)
                .max(1);
            let damage = (placed.kind.damage() * curves.damage_percent(level) as i32 / 100
                * difficulty.hero_damage_percent()
                / 100)
                .max(1);
            let hp = (max_hp * placed.health_percent.min(100) as i32 / 100).clamp(1, max_hp);
            world.heroes.push(Hero {
                id,
                kind: placed.kind,
                level: placed.level.clamp(1, MAX_LEVEL),
                at,
                hp,
                max_hp,
                boss: placed.boss,
                damage,
                bounty: placed.kind.bounty().saturating_add(placed.gold),
                cooldown: 0,
                move_cooldown: 0,
                enraged: 0,
                poison: 0,
                frozen: 0,
                fear: 0,
                panic: 0,
                slow: 0,
                sleep: 0,
            });
            if placed.trigger != 0 {
                world.hero_trees.insert(id, placed.trigger);
            }
        }
        // Everything the realm placed is in front of anything a wave adds, so
        // this count is what splits the garrison from the waves that follow.
        world.placed_heroes = world.heroes.len() as u32;

        // The level author's doors and traps stand on the floor tiles they
        // were painted over, each keeping the player that owns it. A door
        // opens for its owner's side and blocks everyone else; a trap fires
        // for every side but its owner's.
        for placed in &scenario.doors {
            if world.grid.get(placed.at.0, placed.at.1) == Some(Tile::Floor) {
                world.grid.set(placed.at.0, placed.at.1, Tile::Door);
                world.doors.push(Door {
                    at: placed.at,
                    kind: placed.kind,
                    hp: placed.kind.hp(),
                    owner: placed.owner,
                    retaliate: 0,
                });
            }
        }
        for placed in &scenario.traps {
            if world.grid.get(placed.at.0, placed.at.1) == Some(Tile::Floor) {
                world.traps.push(Trap {
                    at: placed.at,
                    kind: placed.kind,
                    charges: placed.charges.max(1),
                    owner: placed.owner,
                    cooldown: 0,
                });
            }
        }
        // Loose gold lies on the tile the author painted. A record on rock or
        // off the map would be unreachable, so it is left out rather than
        // moved somewhere the author did not name.
        for pile in &scenario.gold_piles {
            if pile.amount == 0 {
                continue;
            }
            if world.grid.get(pile.at.0, pile.at.1).map(Tile::is_walkable) == Some(true) {
                world.gold_piles.push(*pile);
            }
        }
        // A Portal Gem lies where the author painted it or the script creates
        // it. Action 2 fills the list through `script_perform`; object 28 in
        // the things layer is the same shipped object.
        for gem in &scenario.portal_gems {
            if world.grid.get(gem.at.0, gem.at.1).is_some() {
                world.portal_gems.push(*gem);
            }
        }
        // A special lies on the tile the author painted; it is used by
        // clicking it, so a record off the map is the only one dropped.
        for special in &scenario.specials {
            if world.grid.get(special.at.0, special.at.1).is_some() {
                world.specials.push(*special);
            }
        }
        // A spell book lies where the author painted it; reading it is the
        // click [`World::use_spellbook_at`] performs.
        for book in &scenario.spellbooks {
            if world.grid.get(book.at.0, book.at.1).is_some() {
                world.spellbooks.push(*book);
            }
        }
        // A crate lies where the author painted it, on open ground only, for
        // the same reason a pile does.
        for loose in &scenario.crates {
            if world
                .grid
                .get(loose.at.0, loose.at.1)
                .map(Tile::is_walkable)
                == Some(true)
            {
                world.crates.push(*loose);
            }
        }

        if world.creatures.is_empty() {
            for _ in 0..2 {
                world.spawn_creature(CreatureKind::Imp, heart_at);
            }
        }

        world.log(format!(
            "Level {}: {}. Your dungeon awaits.",
            level + 1,
            LEVEL_NAMES[level as usize]
        ));
        if !world.creatures.is_empty() || !world.heroes.is_empty() {
            world.log(format!(
                "{} creatures and {} heroes stand where the level places them.",
                world.creatures.len(),
                world.heroes.len()
            ));
        }
        let objective = world.objective();
        world.log(objective);
        world.log("Type 'help' for commands.");
        world
    }

    /// Make this a single-map game: a skirmish map or a secret level.
    ///
    /// Those maps run their own trigger tree, so the campaign's wave clock
    /// is stopped and its Portal Gem objective and "next realm" do not
    /// apply; the skirmish win is every rival Keeper's heart razed. The
    /// constructor has already greeted the player as a campaign level, so
    /// that first log line is replaced with the map's own name.
    pub fn as_skirmish(mut self, name: impl Into<String>) -> World {
        let name = name.into();
        self.campaign = false;
        self.waves_spawned = 0;
        self.waves_total = 0;
        self.placed_heroes = 0;
        self.summon_cooldown = 0;
        if self
            .log
            .first()
            .is_some_and(|line| line.starts_with("Level "))
        {
            self.log[0] = format!("Map {name}. Your dungeon awaits.");
        }
        self.map_name = Some(name);
        self
    }

    /// Whether this game is one shipped map rather than a campaign level.
    pub fn is_skirmish(&self) -> bool {
        self.map_name.is_some()
    }

    /// The banner line: `Level 6: Besieged — Sweetwater` in the campaign,
    /// `Map Alcatraz` for a single map.
    pub fn title(&self) -> String {
        if self.is_skirmish() {
            format!("Map {}", self.level_name())
        } else {
            format!("Level {}: {}", self.level + 1, self.level_name())
        }
    }

    /// The next campaign level, if this one was won. Surviving creatures
    /// follow you down, keeping their experience and wounds.
    pub fn next_level(&self) -> Result<World, String> {
        if self.is_skirmish() {
            return Err("this map has no next realm".to_string());
        }
        if self.outcome != Some(Outcome::Victory) {
            return Err("you must win this level first".to_string());
        }
        if self.level + 1 >= CAMPAIGN_LEVELS {
            return Err("the campaign is complete".to_string());
        }

        Ok(self.carry_into(World::start_with(
            self.seed,
            self.level + 1,
            self.difficulty,
        )))
    }

    /// Move the score and the surviving army into a freshly built next level,
    /// which may be a generated layout or the original map for that level.
    pub fn carry_into(&self, mut next: World) -> World {
        next.score = self.score;

        let capacity = 6 + self.level as usize * 2;
        let mut carried: Vec<Creature> = self
            .creatures
            .iter()
            .filter(|creature| creature.kind != CreatureKind::Imp)
            .take(capacity)
            .cloned()
            .collect();
        carried.extend(
            self.creatures
                .iter()
                .filter(|creature| creature.kind == CreatureKind::Imp)
                .take(4)
                .cloned(),
        );
        let carried_count = carried.len();
        for mut creature in carried {
            creature.id = next.next_id;
            next.next_id += 1;
            creature.at = next.free_spot(next.heart_at);
            creature.hp = creature.hp.min(creature.max_hp()).max(1);
            creature.cooldown = 0;
            creature.move_cooldown = 0;
            creature.hunger = 20;
            creature.fatigue = 10;
            creature.job = Job::Idle;
            creature.stun = 0;
            creature.frozen = 0;
            // A trigger root names a node in the level it came from; the
            // next map's trigger file would give that id a different meaning.
            creature.trigger = 0;
            next.creatures.push(creature);
        }
        if carried_count > 0 {
            next.log(format!(
                "{carried_count} creatures follow you into the next level."
            ));
        }
        next
    }

    /// One-line end-of-level score report.
    pub fn score_summary(&self) -> String {
        let cleared = self.level + u32::from(self.outcome == Some(Outcome::Victory));
        format!(
            "score {}  heroes slain {}  gold mined {}  levels cleared {}/{}  creatures {}",
            self.score,
            self.heroes_slain,
            self.gold_mined,
            cleared,
            CAMPAIGN_LEVELS,
            self.creatures.len()
        )
    }

    /// Queue a sound cue.
    fn event(&mut self, event: GameEvent) {
        self.events.push(event);
        if self.events.len() > 64 {
            self.events.remove(0);
        }
    }

    /// Level name: the map's own for a skirmish map, the realm title in the
    /// campaign.
    pub fn level_name(&self) -> &str {
        match &self.map_name {
            Some(name) => name,
            None => LEVEL_NAMES[self.level.min(CAMPAIGN_LEVELS - 1) as usize],
        }
    }

    /// Realm portion of the level name, without the mission title.
    pub fn realm_name(&self) -> &str {
        self.level_name()
            .split_once(" — ")
            .map(|(_, realm)| realm)
            .unwrap_or_else(|| self.level_name())
    }

    /// Name of this realm's Portal Gem guardian.
    pub fn boss_name(&self) -> &'static str {
        guardian_name(self.level)
    }

    /// Portal Gems secured in the campaign, counting this level's once Horny
    /// has claimed it.
    pub fn portal_gems(&self) -> u32 {
        (self.level + u32::from(self.gem_claimed)).min(CAMPAIGN_LEVELS)
    }

    /// One-line level objective for the HUD and terminal.
    pub fn objective(&self) -> String {
        if !self.campaign {
            if self.outcome.is_none() {
                if let Some(text) = self.script_objective() {
                    return text.to_string();
                }
            }
            return match self.outcome {
                Some(Outcome::Victory) => {
                    "Every rival Keeper's heart is rubble. This map is yours.".to_string()
                }
                Some(Outcome::Defeat) if self.heart_hp > 0 => {
                    // A script's Lose Game or an expired time limit can end a
                    // map with the heart still standing.
                    "The map ends in defeat.".to_string()
                }
                Some(Outcome::Defeat) => "Your dungeon heart is destroyed.".to_string(),
                None if self.rivals.is_empty() => {
                    // A secret level with no rival Keeper has no skirmish
                    // win; its own trigger tree ends it, if anything does.
                    "The map's own script sets its end; it names no rival Keeper."
                        .to_string()
                }
                None => "Raze every rival Keeper's dungeon heart.".to_string(),
            };
        }
        if self.outcome.is_none() {
            if let Some(text) = self.script_objective() {
                return text.to_string();
            }
        }
        if self.outcome == Some(Outcome::Victory) || self.gem_claimed {
            format!(
                "Portal Gem claimed. {} of {} realms conquered.",
                self.portal_gems(),
                CAMPAIGN_LEVELS
            )
        } else {
            format!("Slay {} and claim the Portal Gem.", self.boss_name())
        }
    }

    /// Append an event to the log.
    fn log(&mut self, message: impl Into<String>) {
        self.log.push(message.into());
        if self.log.len() > 300 {
            self.log.remove(0);
        }
    }

    fn spawn_creature(&mut self, kind: CreatureKind, near: (i32, i32)) -> u32 {
        self.spawn_creature_at(kind, near, 1)
    }

    /// Place a creature at an authored tile and experience level.
    ///
    /// `FUN_0050c980` case 1 creates the creature on the tile its record names
    /// (`FUN_0050d960(player, creature, tile)`) and then raises it one level
    /// per point in the record's third parameter (`FUN_00483630`). Action 1 is
    /// the only creator that names a place, so it does not use the heart.
    fn spawn_creature_at(&mut self, kind: CreatureKind, at: (i32, i32), level: u8) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        let at = self.free_spot(at);
        let mut creature = Creature::new(id, kind, at);
        creature.curves = self.curves;
        creature.xp = self.curves.total_xp_for(level.max(1) as u32);
        // The original raises the creature level by level and each level-up
        // heals the increase, so an authored level arrives at full health.
        creature.hp = creature.max_hp();
        self.creatures.push(creature);
        self.script_state.creatures_created = self.script_state.creatures_created.saturating_add(1);
        id
    }

    /// Record that the player lifted a creature with the hand. Front ends call
    /// this once their carry interaction succeeds; the level script watches it.
    pub fn note_creature_picked_up(&mut self) {
        self.script_state.creatures_picked_up =
            self.script_state.creatures_picked_up.saturating_add(1);
    }

    /// Record that the player set a carried creature back down.
    pub fn note_creature_dropped(&mut self) {
        self.script_state.creatures_dropped = self.script_state.creatures_dropped.saturating_add(1);
    }

    /// Lift the loose gold at `at`, returning how much the pile held.
    ///
    /// The Hand of Evil picks up a whole pile (manual 3.7.1.1); the caller
    /// carries the amount and gives it back with [`World::drop_gold`].
    pub fn pick_up_gold(&mut self, at: (i32, i32)) -> Option<u32> {
        let index = self.gold_piles.iter().position(|pile| pile.at == at)?;
        let pile = self.gold_piles.remove(index);
        self.log(format!(
            "The Hand lifts {} gold at ({}, {}).",
            pile.amount, at.0, at.1
        ));
        Some(pile.amount)
    }

    /// Put carried gold back down.
    ///
    /// Dropped on a treasury tile or the dungeon heart it is banked, as the
    /// manual describes for a pile the Hand deposits. Dropped on a Keeper
    /// creature it is a treat: the creature keeps the gold and pays its own
    /// wage from it (manual 7.6.2.3). Dropped on other open ground it becomes
    /// a loose pile again, waiting for an imp. Rock, water and the map edge
    /// refuse it.
    pub fn drop_gold(&mut self, at: (i32, i32), amount: u32) -> Result<(), String> {
        if amount == 0 {
            return Ok(());
        }
        if let Some(creature) = self.creatures.iter_mut().find(|creature| creature.at == at) {
            creature.purse = creature.purse.saturating_add(amount);
            creature.morale = creature.morale.saturating_add(5).min(100);
            let name = creature.kind.name();
            self.log(format!("A {name} takes {amount} gold as a treat."));
            return Ok(());
        }
        match self.grid.get(at.0, at.1) {
            Some(Tile::Treasury) | Some(Tile::Heart) => {
                self.gold = self.gold.saturating_add(amount);
                self.log(format!("{amount} gold is banked at ({}, {}).", at.0, at.1));
                Ok(())
            }
            Some(tile) if tile.is_walkable() => {
                self.add_gold_pile(at, amount);
                self.log(format!(
                    "{amount} gold is set down at ({}, {}).",
                    at.0, at.1
                ));
                Ok(())
            }
            _ => {
                Err("gold can only be dropped on open ground, a treasury or the heart".to_string())
            }
        }
    }

    /// Set the most creatures one group may hold.
    ///
    /// The original reads variable 223
    /// `MAXIMUM_GROUP_NUMBER_OF_FOLLOWERS` as the low byte of `0x6dda58`;
    /// the shipped value is 8. Zero is kept: the original then forms no
    /// group, which is a real authoring choice.
    pub fn set_group_cap(&mut self, cap: u32) {
        self.group_cap = cap & 0xff;
        self.prune_group();
    }

    /// Drop group members that died, changed owner or no longer exist.
    fn prune_group(&mut self) {
        let keeper = self.keeper_id();
        let creatures = &self.creatures;
        self.group.retain(|id| {
            creatures
                .iter()
                .any(|creature| creature.id == *id && !creature.is_rival(keeper) && creature.hp > 0)
        });
    }

    /// The living Keeper creatures in the group, in selection order.
    pub fn grouped_creatures(&self) -> Vec<u32> {
        let keeper = self.keeper_id();
        self.group
            .iter()
            .copied()
            .filter(|id| {
                self.creatures
                    .iter()
                    .any(|creature| creature.id == *id && !creature.is_rival(keeper) && creature.hp > 0)
            })
            .collect()
    }

    /// How many living creatures the group holds, the value condition 73
    /// compares with. The original caches this on the player at `+0x47b`.
    pub fn group_count(&self) -> u32 {
        self.grouped_creatures().len() as u32
    }

    /// Empty the group.
    pub fn clear_group(&mut self) {
        self.group.clear();
    }

    /// Add one living Keeper creature to the group, returning whether it was
    /// new. Possession is the only place the original forms a group: the
    /// shipped manual's section 15.3.1 says to press the possessed group
    /// select key and click a creature, and Ctrl+G releases the followers.
    pub fn add_to_group(&mut self, id: u32) -> Result<bool, String> {
        self.prune_group();
        let keeper = self.keeper_id();
        let Some(creature) = self.creatures.iter().find(|creature| creature.id == id) else {
            return Err("that creature is gone".to_string());
        };
        if creature.is_rival(keeper) {
            return Err("that creature serves another Keeper".to_string());
        }
        if creature.hp <= 0 {
            return Err("that creature is dead".to_string());
        }
        if self.group.contains(&id) {
            return Ok(false);
        }
        if self.group.len() >= self.group_cap as usize {
            return Err("the group is full".to_string());
        }
        self.group.push(id);
        Ok(true)
    }

    /// Replace the group with the Keeper's creatures inside an inclusive tile
    /// box, up to [`World::group_cap`], returning how many were selected.
    ///
    /// An empty box clears the group, the way a click on bare ground does.
    pub fn select_group(&mut self, start: (i32, i32), end: (i32, i32)) -> usize {
        let (x0, x1) = (start.0.min(end.0), start.0.max(end.0));
        let (y0, y1) = (start.1.min(end.1), start.1.max(end.1));
        let keeper = self.keeper_id();
        let cap = self.group_cap as usize;
        self.group = self
            .creatures
            .iter()
            .filter(|creature| !creature.is_rival(keeper) && creature.hp > 0)
            .filter(|creature| {
                creature.at.0 >= x0
                    && creature.at.0 <= x1
                    && creature.at.1 >= y0
                    && creature.at.1 <= y1
            })
            .map(|creature| creature.id)
            .take(cap)
            .collect();
        self.group.len()
    }

    /// Order every living Keeper creature in the group to walk to `at`,
    /// returning how many were given the order.
    ///
    /// Port policy, not recovered original behaviour: the executable's command
    /// table and the action block a selection writes are unrecovered
    /// (PORTING, "The player's command interface"). What the shipped data does
    /// expose is the script's own per-creature destination, trigger action 15
    /// `Set Objective` (`FUN_00484360`, ported as `script::set_objective`): a
    /// creature given a point walks to it at its move cooldown and forgets the
    /// point on arrival. A group order reuses exactly that path through
    /// [`Creature::objective`], so an ordered creature keeps the same cadence,
    /// still engages enemies it meets, and only resumes following its
    /// possessed leader once it has arrived. Solid rock is refused rather than
    /// left as an order no creature could ever finish.
    pub fn order_group_move(&mut self, at: (i32, i32)) -> Result<usize, String> {
        self.prune_group();
        let members = self.grouped_creatures();
        if members.is_empty() {
            return Err("no creatures are in the group".to_string());
        }
        if !matches!(self.grid.get(at.0, at.1), Some(tile) if tile.is_walkable()) {
            return Err("the order needs a walkable tile".to_string());
        }
        for creature in self
            .creatures
            .iter_mut()
            .filter(|creature| members.contains(&creature.id))
        {
            creature.objective = Some(at);
            creature.job = Job::Idle;
        }
        let count = members.len();
        self.log(format!(
            "{count} creature{} ordered to ({}, {}).",
            if count == 1 { " is" } else { "s are" },
            at.0,
            at.1
        ));
        Ok(count)
    }

    /// Record a Keeper spell by its 1-based `KeeperSpells.kwd` record.
    fn note_keeper_spell(&mut self, record: u8) {
        if record == 0 {
            return;
        }
        let count = self
            .script_state
            .keeper_spells_cast
            .entry(record)
            .or_insert(0);
        *count = count.saturating_add(1);
    }

    /// Record that the player possessed a creature. Possession is record 2 in
    /// `KeeperSpells.kwd`; its GUI path is separate from [`World::cast`].
    /// The id is the possessed creature, which the action point condition
    /// asks about.
    pub fn note_possession(&mut self, creature_id: u32) {
        self.possessed = Some(creature_id);
        self.note_keeper_spell(2);
    }

    /// The possessed creature, while possession lasts.
    pub fn possessed_creature(&self) -> Option<u32> {
        self.possessed
    }

    /// Leave possession: the party disbands, as manual 15.3.1 says, and the
    /// attack order dies with it. The GUI used to clear only its own
    /// possession flag and the group, leaving this record stale.
    pub fn release_possession(&mut self) {
        self.possessed = None;
        self.group.clear();
        self.possessed_target = None;
    }

    /// The enemy the possessed attack order named, while it stands.
    pub fn possessed_target(&self) -> Option<PossessedTarget> {
        self.possessed_target
    }

    /// Name the enemy the possessed group turns on, the attack path of the
    /// possession click handler (`0x5083e0`; tag at `player+0x4c3`, tick at
    /// `+0x4c5`).
    ///
    /// Port policy around the recovered write: the handler stores a thing tag
    /// plus the `0x50b3c0` tick, and the per-player update clears the tag
    /// thirteen ticks later (see [`POSSESSED_TARGET_WINDOW`]), so the order
    /// also lapses on its own. Naming a new target cancels the group's walk
    /// orders, so the followers chase instead of marching past the fight.
    pub fn order_possessed_attack(&mut self, target: PossessedTarget) -> Result<(), String> {
        match target {
            PossessedTarget::Hero(id) => {
                let Some(hero) = self.heroes.iter().find(|hero| hero.id == id) else {
                    return Err("that hero is gone".to_string());
                };
                if hero.hp <= 0 {
                    return Err("that hero is already down".to_string());
                }
            }
            PossessedTarget::Creature(id) => {
                let keeper = self.keeper_id();
                let Some(creature) = self.creatures.iter().find(|creature| creature.id == id)
                else {
                    return Err("that creature is gone".to_string());
                };
                if creature.hp <= 0 {
                    return Err("that creature is already down".to_string());
                }
                if !creature.is_rival(keeper) {
                    return Err("that creature serves you".to_string());
                }
            }
        }
        self.possessed_target = Some(target);
        self.possessed_target_tick = self.tick;
        let members = self.grouped_creatures();
        for creature in self
            .creatures
            .iter_mut()
            .filter(|creature| members.contains(&creature.id))
        {
            creature.objective = None;
            creature.job = Job::Fight;
        }
        match target {
            PossessedTarget::Hero(id) => self.log(format!("The group turns on hero {id}.")),
            PossessedTarget::Creature(id) => {
                self.log(format!("The group turns on creature {id}."))
            }
        }
        Ok(())
    }

    /// Strike the possessed attack order's target with one creature.
    ///
    /// This is [`World::creature_attack`] aimed at the named enemy instead of
    /// the nearest hero in reach: the same range gate, the same cooldown, the
    /// same damage (through [`Creature::take_damage`] for a creature, direct
    /// for a hero as in the hero-fight pass), and the same bookkeeping — the
    /// kill counts, and the port's [`COMBAT_XP`] policy award applies exactly
    /// as it does for a nearest-hero kill.
    pub fn creature_attack_target(
        &mut self,
        attacker: u32,
        target: PossessedTarget,
    ) -> Result<(), String> {
        let index = self
            .creatures
            .iter()
            .position(|creature| creature.id == attacker)
            .ok_or("that creature is gone")?;
        if self.creatures[index].stun > 0 {
            return Err("the creature is still stunned from the drop".to_string());
        }
        if self.creatures[index].frozen > 0 {
            return Err("the creature is frozen solid".to_string());
        }
        let (at, range) = (self.creatures[index].at, self.creatures[index].kind.range());
        match target {
            PossessedTarget::Hero(id) => {
                let hero_index = self
                    .heroes
                    .iter()
                    .position(|hero| hero.id == id)
                    .ok_or("that hero is gone")?;
                if self.heroes[hero_index].hp <= 0 {
                    return Err("that hero is already down".to_string());
                }
                let distance = (self.heroes[hero_index].at.0 - at.0).abs()
                    + (self.heroes[hero_index].at.1 - at.1).abs();
                if distance > range {
                    return Err("the hero is out of reach".to_string());
                }
                if self.creatures[index].cooldown > 0 {
                    return Err("the creature is still recovering".to_string());
                }
                let damage = self.creatures[index].damage();
                self.heroes[hero_index].hp -= damage;
                self.creatures[index].cooldown = CREATURE_ATTACK_COOLDOWN;
                self.creatures[index].job = Job::Fight;
                if self.creatures[index].kind == CreatureKind::Vampire {
                    let max = self.creatures[index].max_hp();
                    self.creatures[index].hp =
                        (self.creatures[index].hp + damage / 2).min(max);
                }
                if self.heroes[hero_index].hp <= 0 {
                    self.creatures[index].kills += 1;
                    self.creatures[index].add_xp(COMBAT_XP);
                }
                Ok(())
            }
            PossessedTarget::Creature(id) => {
                let victim = self
                    .creatures
                    .iter()
                    .position(|creature| creature.id == id)
                    .ok_or("that creature is gone")?;
                if self.creatures[victim].hp <= 0 {
                    return Err("that creature is already down".to_string());
                }
                let distance = (self.creatures[victim].at.0 - at.0).abs()
                    + (self.creatures[victim].at.1 - at.1).abs();
                if distance > range {
                    return Err("the creature is out of reach".to_string());
                }
                if self.creatures[index].cooldown > 0 {
                    return Err("the creature is still recovering".to_string());
                }
                if index == victim {
                    return Err("a creature cannot attack itself".to_string());
                }
                let damage = self.creatures[index].damage();
                let hp = self.creatures[victim].take_damage(damage);
                self.creatures[index].cooldown = CREATURE_ATTACK_COOLDOWN;
                self.creatures[index].job = Job::Fight;
                if self.creatures[index].kind == CreatureKind::Vampire {
                    let max = self.creatures[index].max_hp();
                    self.creatures[index].hp =
                        (self.creatures[index].hp + damage / 2).min(max);
                }
                if hp <= 0 {
                    self.creatures[index].kills += 1;
                    self.creatures[index].add_xp(COMBAT_XP);
                }
                Ok(())
            }
        }
    }

    /// Record a pressed GUI palette button. `kind` is 1 room, 2 creature,
    /// 3 door, 4 trap or 5 spell; `id` is the 1-based record in that table.
    pub fn note_gui_button(&mut self, kind: u8, id: u8) {
        if kind == 0 || id == 0 {
            return;
        }
        let count = self.script_state.gui_buttons.entry((kind, id)).or_insert(0);
        *count = count.saturating_add(1);
    }

    /// Count a party member's fate against the party that brought it in.
    fn note_party_casualty(&mut self, hero_id: u32, captured: bool) {
        let party = self
            .script_state
            .party_members
            .iter()
            .find_map(|(party, members)| members.contains(&hero_id).then_some(*party));
        let Some(party) = party else {
            return;
        };
        let counts = if captured {
            &mut self.script_state.party_captures
        } else {
            &mut self.script_state.party_kills
        };
        let count = counts.entry(party).or_insert(0);
        *count = count.saturating_add(1);
    }

    /// Remember that a `Turncoat` spell converted a party member.
    ///
    /// The original's converted creature keeps its authored party byte, so
    /// it is still present in the level's thing list and conditions 44 and 64
    /// do not subtract it. The core takes the hero out of `heroes` when it
    /// joins the dungeon; the roster subtraction reads this list instead.
    fn note_party_turncoat(&mut self, hero_id: u32) {
        let party = self
            .script_state
            .party_members
            .iter()
            .find_map(|(party, members)| members.contains(&hero_id).then_some(*party));
        let Some(party) = party else {
            return;
        };
        let converted = self.script_state.party_turncoats.entry(party).or_default();
        if !converted.contains(&hero_id) {
            converted.push(hero_id);
        }
    }

    /// A walkable tile near `near` that no creature or hero occupies.
    fn free_spot(&self, near: (i32, i32)) -> (i32, i32) {
        for radius in 0i32..=6 {
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    if dx.abs() + dy.abs() != radius {
                        continue;
                    }
                    let at = (near.0 + dx, near.1 + dy);
                    if !matches!(self.grid.get(at.0, at.1), Some(tile) if tile.is_walkable()) {
                        continue;
                    }
                    if self.creatures.iter().any(|c| c.at == at)
                        || self.heroes.iter().any(|h| h.at == at)
                    {
                        continue;
                    }
                    return at;
                }
            }
        }
        near
    }

    /// Number of tiles of a room the human Keeper owns.
    ///
    /// A level's map paints every Keeper's rooms, so a rival's treasury or
    /// lair must not pay into the player's economy. Tiles with no owner are
    /// kept because generated levels and older saves leave them blank.
    pub fn room_count(&self, room: RoomKind) -> usize {
        let keeper = self.keeper_id();
        let mut count = 0;
        for y in 0..self.grid.height() {
            for x in 0..self.grid.width() {
                if self.grid.get(x, y).map(Tile::room) != Some(Some(room)) {
                    continue;
                }
                let owner = self.grid.owner(x, y);
                if owner == 0 || owner == keeper {
                    count += 1;
                }
            }
        }
        count
    }

    /// The room a tile belongs to in the player's room list, as its
    /// `Rooms.kwd` record.
    ///
    /// The original keeps rooms as objects in the player's room list
    /// (`Level+0x36`, each linking to the next at `room+8`), so only the rooms
    /// this player owns are in it. A tile of another player's room is left
    /// out: the map authors the Good Player's rooms on owner 1 and the Neutral
    /// Player's on owner 2, and neither is the human Keeper's. A tile with no
    /// recorded owner counts as the player's, because the levels FreeDKII
    /// generates and a save written before owners were stored have no owner
    /// byte to read.
    ///
    /// The Portal and the Dungeon Heart are rooms in the original even though
    /// the build menu does not offer them: `FUN_004d8fc0` has a case for each
    /// (kind 3 stores zero furniture, kind 5 the room's tiles) and the shipped
    /// scripts test both (`Portal = 0` before the player claims one, `Heart =
    /// 0`). An unclaimed portal is nobody's, so only a claimed one is a room.
    fn room_index_at(&self, x: i32, y: i32) -> Option<u8> {
        let owner = self.grid.owner(x, y);
        if owner != 0 && owner != self.keeper_id() {
            return None;
        }
        match self.grid.get(x, y)? {
            Tile::ClaimedPortal => Some(3),
            Tile::Heart => Some(5),
            tile => tile.room().map(RoomKind::kwd_index),
        }
    }

    /// The player's room list: every room the player owns, as its `Rooms.kwd`
    /// record and the tiles it covers.
    ///
    /// The grid keeps only a room tile per square, so a room is recovered here
    /// as an orthogonally connected group of tiles of the same kind: two rooms
    /// that touch merge, exactly as they do in the original, and two of one
    /// kind with rock between them stay two rooms. Rooms come back in scan
    /// order, top row first.
    ///
    /// The Wooden and Stone Bridges (records 8 and 17) are the one room kind
    /// missing: the loader folds their terrain into floor, so the grid cannot
    /// tell a bridge room from the path around it.
    pub fn room_list(&self) -> Vec<(u8, Vec<(i32, i32)>)> {
        let mut seen = std::collections::BTreeSet::new();
        let mut rooms = Vec::new();
        for y in 0..self.grid.height() {
            for x in 0..self.grid.width() {
                let Some(kind) = self.room_index_at(x, y) else {
                    continue;
                };
                if !seen.insert((x, y)) {
                    continue;
                }
                let mut tiles = vec![(x, y)];
                let mut at = 0;
                while at < tiles.len() {
                    let (tx, ty) = tiles[at];
                    at += 1;
                    for next in [(tx + 1, ty), (tx - 1, ty), (tx, ty + 1), (tx, ty - 1)] {
                        if seen.contains(&next) {
                            continue;
                        }
                        if self.room_index_at(next.0, next.1) == Some(kind) {
                            seen.insert(next);
                            tiles.push(next);
                        }
                    }
                }
                rooms.push((kind, tiles));
            }
        }
        rooms
    }

    /// Every built room as one entry: its kind and the tiles it covers.
    ///
    /// This is [`World::room_list`] with the Portal and Heart left out, the
    /// rooms the build menu offers.
    pub fn rooms(&self) -> Vec<(RoomKind, Vec<(i32, i32)>)> {
        self.room_list()
            .into_iter()
            .filter_map(|(kind, tiles)| {
                RoomKind::from_kwd_index(u32::from(kind)).map(|room| (room, tiles))
            })
            .collect()
    }

    /// A room kind's furniture count: the value the original keeps at
    /// `room+0x64` and condition 68 sums over the player's rooms of the kind.
    pub fn room_furniture(&self, room: RoomKind) -> u32 {
        self.furniture_of_kind(room.kwd_index())
    }

    /// The furniture count condition 68 reports for one `Rooms.kwd` record,
    /// with zero summing every room in the player's list.
    ///
    /// `FUN_004d8fc0` recomputes `room+0x64` per room. The Portal reports
    /// zero; the Prison `0xffff`; the Temple and Combat Pit the number of
    /// tiles that cannot take furniture, which is zero for a healthy room
    /// because `FUN_0044cc60` accepts every tile; the Library, Training Room,
    /// Workshop and Casino one more than their furniture objects; and the
    /// Torture Chamber, Graveyard and every other kind their tiles (the Guard
    /// Room, Hatchery, Heart and bridges report `room+0xa4`). Furniture goes
    /// on the tiles the gate accepts, which for the Workshop and Casino is the
    /// half whose `(x + y) & 1` matches `room+0x7d`; `FUN_004e43c0` sets that
    /// byte to the parity of the room's leftmost free tile.
    ///
    /// The count is summed over each room of the kind, so two libraries report
    /// two `+ 1`s. The core has no furniture objects and treats every tile as
    /// free, so a tile holding a creature still counts as a spot.
    pub fn furniture_of_kind(&self, kind: u8) -> u32 {
        self.room_list()
            .iter()
            .filter(|(record, _)| kind == 0 || *record == kind)
            .map(|(record, tiles)| World::furniture_in(*record, tiles))
            .sum()
    }

    /// The furniture count `FUN_004d8fc0` stores for one room.
    fn furniture_in(kind: u8, tiles: &[(i32, i32)]) -> u32 {
        match kind {
            3 => 0,
            5 => tiles.len() as u32,
            _ => RoomKind::from_kwd_index(u32::from(kind))
                .map(|room| World::furniture_for(room, tiles))
                .unwrap_or(0),
        }
    }

    /// The furniture count for a room the build menu offers.
    fn furniture_for(room: RoomKind, tiles: &[(i32, i32)]) -> u32 {
        let count = tiles.len() as u32;
        match room {
            RoomKind::Prison => {
                if count == 0 {
                    0
                } else {
                    0xffff
                }
            }
            RoomKind::Temple | RoomKind::CombatPit => 0,
            RoomKind::Library | RoomKind::TrainingRoom => {
                if count == 0 {
                    0
                } else {
                    count + 1
                }
            }
            RoomKind::Workshop | RoomKind::Casino => {
                let Some((ax, ay)) = tiles.iter().copied().min() else {
                    return 0;
                };
                let parity = (ax + ay) & 1;
                let spots = tiles
                    .iter()
                    .filter(|&&(x, y)| (x + y) & 1 == parity)
                    .count() as u32;
                if spots == 0 {
                    0
                } else {
                    spots + 1
                }
            }
            _ => count,
        }
    }

    /// Every built room with its tile count.
    pub fn built_rooms(&self) -> Vec<(RoomKind, usize)> {
        RoomKind::ALL
            .iter()
            .copied()
            .map(|room| (room, self.room_count(room)))
            .filter(|(_, count)| *count > 0)
            .collect()
    }

    /// Order imps to dig or mine the tile at `(x, y)`.
    pub fn dig(&mut self, x: i32, y: i32) -> Result<(), String> {
        match self.grid.get(x, y) {
            None => Err(format!("({x}, {y}) is off the map")),
            Some(Tile::Heart) | Some(Tile::HeroGate) => {
                Err("you cannot dig the heart or the hero gate".to_string())
            }
            Some(Tile::Dirt) | Some(Tile::Floor) => Err(format!("({x}, {y}) is already dug out")),
            Some(tile) if tile.room().is_some() => {
                Err(format!("({x}, {y}) is {}, not earth", tile_name(tile)))
            }
            Some(Tile::Door) => Err(format!("({x}, {y}) holds a door")),
            Some(Tile::ClaimedPortal) => Err(format!(
                "({x}, {y}) is a portal that already answers your call"
            )),
            Some(_) => {
                if !self.dig_orders.contains(&(x, y)) {
                    self.dig_orders.push((x, y));
                }
                self.log(format!("Imps head for ({x}, {y})."));
                self.event(GameEvent::Dig);
                Ok(())
            }
        }
    }

    /// Tag every diggable tile in an inclusive rectangle.
    ///
    /// This is the original's click-and-drag dig order: the player tags an
    /// area and the imps work through it. Tiles that are already dug, hold a
    /// room, a door, the heart or the hero gate are left alone, exactly as a
    /// single [`World::dig`] would refuse them. Returns how many tiles were
    /// newly tagged.
    pub fn dig_area(&mut self, x0: i32, y0: i32, x1: i32, y1: i32) -> usize {
        let (left, right) = (x0.min(x1), x0.max(x1));
        let (top, bottom) = (y0.min(y1), y0.max(y1));
        let mut tagged = 0;
        for y in top..=bottom {
            for x in left..=right {
                if !matches!(
                    self.grid.get(x, y),
                    Some(Tile::Rock | Tile::Gold | Tile::Gems | Tile::Portal)
                ) {
                    continue;
                }
                if !self.dig_orders.contains(&(x, y)) {
                    self.dig_orders.push((x, y));
                    tagged += 1;
                }
            }
        }
        if tagged > 0 {
            self.log(format!("Imps tag {tagged} tiles."));
            self.event(GameEvent::Dig);
        }
        tagged
    }

    /// Whether the realm lets the Keeper build this room.
    pub fn room_available(&self, room: RoomKind) -> bool {
        // Bridges are not in the level's room list; the Keeper may lay them
        // whenever it can pay for them.
        room.is_bridge() || self.available_rooms.contains(&room)
    }

    /// Open a room to the Keeper, as the original's `Make` trigger does.
    /// Returns whether this changed anything.
    pub fn make_room_available(&mut self, room: RoomKind) -> bool {
        if self.room_available(room) {
            return false;
        }
        self.available_rooms.push(room);
        self.available_rooms
            .sort_by_key(|room| RoomKind::ALL.iter().position(|kind| kind == room));
        self.log(format!("The {} is now available.", room.name()));
        true
    }

    /// Close a room again, the `Make` trigger's hidden state.
    pub fn hide_room(&mut self, room: RoomKind) -> bool {
        let before = self.available_rooms.len();
        self.available_rooms.retain(|kind| *kind != room);
        if self.available_rooms.len() == before {
            return false;
        }
        self.log(format!("The {} is no longer available.", room.name()));
        true
    }

    /// Show or hide one creature at the portal.
    pub fn set_creature_available(&mut self, kind: CreatureKind, available: bool) -> bool {
        if !Self::update_available(
            &mut self.available_creatures,
            &CreatureKind::ALL,
            kind,
            available,
        ) {
            return false;
        }
        self.log(format!(
            "The {} is {} available.",
            kind.name(),
            if available { "now" } else { "no longer" }
        ));
        true
    }

    /// Show or hide one trap in the workshop.
    pub fn set_trap_available(&mut self, kind: TrapKind, available: bool) -> bool {
        if !Self::update_available(&mut self.available_traps, &TrapKind::ALL, kind, available) {
            return false;
        }
        self.log(format!(
            "The {} is {} available.",
            kind.name(),
            if available { "now" } else { "no longer" }
        ));
        true
    }

    /// Show or hide one door in the workshop.
    pub fn set_door_available(&mut self, kind: DoorKind, available: bool) -> bool {
        if !Self::update_available(&mut self.available_doors, &DoorKind::ALL, kind, available) {
            return false;
        }
        self.log(format!(
            "The {} is {} available.",
            kind.name(),
            if available { "now" } else { "no longer" }
        ));
        true
    }

    /// Show or hide one spell in the spell book.
    pub fn set_spell_available(&mut self, spell: Spell, available: bool) -> bool {
        if !Self::update_available(&mut self.available_spells, &Spell::ALL, spell, available) {
            return false;
        }
        self.log(format!(
            "The {} is {} available.",
            spell.name(),
            if available { "now" } else { "no longer" }
        ));
        true
    }

    /// Add or drop one entry from an availability list, keeping table order.
    fn update_available<T: Copy + PartialEq>(
        list: &mut Vec<T>,
        all: &[T],
        kind: T,
        available: bool,
    ) -> bool {
        let present = list.contains(&kind);
        if present == available {
            return false;
        }
        if available {
            list.push(kind);
            list.sort_by_key(|item| {
                all.iter()
                    .position(|candidate| *candidate == *item)
                    .unwrap_or(0)
            });
        } else {
            list.retain(|item| *item != kind);
        }
        true
    }

    /// Whether a claimed portal may recruit this creature in this realm.
    pub fn creature_available(&self, kind: CreatureKind) -> bool {
        self.available_creatures.contains(&kind)
    }

    /// Replace the realm's recruit list, keeping table order.
    pub fn set_available_creatures(&mut self, creatures: &[CreatureKind]) {
        self.available_creatures = CreatureKind::ALL
            .iter()
            .copied()
            .filter(|kind| creatures.contains(kind))
            .collect();
    }

    /// Replace the portal's roster with the level's `CREATURE_POOL` rows.
    /// Later arrivals consume it in table order; an empty roster brings
    /// nothing.
    pub fn set_portal_roster(&mut self, roster: Vec<CreatureKind>) {
        self.portal_roster = Some(roster);
    }

    /// Whether the realm's workshop may make this trap.
    pub fn trap_available(&self, kind: TrapKind) -> bool {
        self.available_traps.contains(&kind)
    }

    /// Whether the realm's workshop may make this door.
    pub fn door_available(&self, kind: DoorKind) -> bool {
        self.available_doors.contains(&kind)
    }

    /// Whether the realm's spell book offers this spell.
    pub fn spell_available(&self, spell: Spell) -> bool {
        self.available_spells.contains(&spell)
    }

    /// Replace the realm's trap list, keeping table order.
    pub fn set_available_traps(&mut self, traps: &[TrapKind]) {
        self.available_traps = TrapKind::ALL
            .iter()
            .copied()
            .filter(|kind| traps.contains(kind))
            .collect();
    }

    /// Replace the realm's door list, keeping palette order.
    pub fn set_available_doors(&mut self, doors: &[DoorKind]) {
        self.available_doors = DoorKind::ALL
            .iter()
            .copied()
            .filter(|kind| doors.contains(kind))
            .collect();
    }

    /// Replace the realm's spell list, keeping menu order.
    pub fn set_available_spells(&mut self, spells: &[Spell]) {
        self.available_spells = Spell::ALL
            .iter()
            .copied()
            .filter(|spell| spells.contains(spell))
            .collect();
    }

    /// Replace the realm's build list, keeping menu order.
    pub fn set_available_rooms(&mut self, rooms: &[RoomKind]) {
        self.available_rooms = RoomKind::ALL
            .iter()
            .copied()
            .filter(|room| rooms.contains(room))
            .collect();
    }

    /// Give one computer Keeper the availability its own player rows define.
    ///
    /// `AVAILABILITY` is per player: the level's base rows (player 0) plus
    /// that player's own overrides. The level loader calls this for every
    /// rival it stages, so a rival's build menu, spell book, workshop and
    /// library queue are its own rather than the human Keeper's. The lists are
    /// kept in table order, the same way [`World::set_available_rooms`] keeps
    /// the Keeper's.
    pub fn set_rival_availability(
        &mut self,
        id: u8,
        rooms: &[RoomKind],
        spells: &[Spell],
        traps: &[TrapKind],
        doors: &[DoorKind],
        research_order: Vec<ResearchStep>,
    ) {
        let Some(rival) = self.rivals.iter_mut().find(|rival| rival.id == id) else {
            return;
        };
        rival.available_rooms = RoomKind::ALL
            .iter()
            .copied()
            .filter(|room| rooms.contains(room))
            .collect();
        rival.available_spells = Spell::ALL
            .iter()
            .copied()
            .filter(|spell| spells.contains(spell))
            .collect();
        rival.available_traps = TrapKind::ALL
            .iter()
            .copied()
            .filter(|kind| traps.contains(kind))
            .collect();
        rival.available_doors = DoorKind::ALL
            .iter()
            .copied()
            .filter(|kind| doors.contains(kind))
            .collect();
        rival.research_order = research_order;
        rival.research_step = 0;
        rival.research_progress = 0;
    }

    /// Replace the realm's library research order.
    ///
    /// The level's table lists the objects its library may study, in order,
    /// each with the points it costs. Only objects the realm marks
    /// researchable (availability state 2) belong in it; the loader drops the
    /// rest before handing it over.
    pub fn set_research_order(&mut self, steps: Vec<ResearchStep>) {
        self.research_order = steps;
        self.research_step = 0;
        self.research_progress = 0;
        self.skip_researched_steps();
    }

    /// Replace the realm's temple sacrifice recipes.
    ///
    /// The level's `SACRIFICES_ID` table (variable id 43) ships the
    /// combinations the Temple accepts; the loader copies it in table order.
    /// Only recipes this port can carry out are ever matched. A captured hero
    /// can fill a hero slot. Every hero record the shipped recipes name has a
    /// [`HeroKind`], so every recipes this port decodes can be matched.
    pub fn set_sacrifices(&mut self, recipes: &[SacrificeRecipe]) {
        self.sacrifices = recipes.to_vec();
    }

    /// How many creatures and captured heroes are waiting in the temple.
    ///
    /// A prisoner left on a temple tile is an offering rather than a future
    /// skeleton; lifting it back off the tile returns it to the prison queue.
    pub fn temple_offerings(&self) -> usize {
        let creatures = self
            .creatures
            .iter()
            .filter(|creature| creature.sacrificing)
            .count();
        let captives = self
            .prisoners
            .iter()
            .filter(|prisoner| matches!(self.grid.get(prisoner.at.0, prisoner.at.1), Some(Tile::Temple)))
            .count();
        creatures + captives
    }

    /// Offer one creature to the temple and check the combination.
    ///
    /// The original holds a Temple's victims in a FIFO queue and three item
    /// slots (`room+0x49`, each `(type u32, id u8)`); `FUN_004e6020` puts the
    /// creatures in those slots into job `0x6b`. FreeDKII keeps the creature
    /// in the world with [`Creature::sacrificing`] set, so lifting it back out
    /// is always possible.
    pub fn offer_temple_sacrifice(&mut self, id: u32) -> SacrificeOutcome {
        let Some(creature) = self.creatures.iter_mut().find(|creature| creature.id == id) else {
            return SacrificeOutcome::Refused;
        };
        creature.sacrificing = true;
        creature.drop_stun();
        self.check_temple_sacrifice()
    }

    /// Match the creatures waiting in the temple against the realm's recipes.
    ///
    /// The shipped recipes ask for two or three creatures, as the same kind
    /// twice or as two or three different kinds. The original's slots are a
    /// set of `(type, id)` pairs and its queue only fixes which creature went
    /// in first, so order does not matter: FreeDKII matches the first two,
    /// then the first three, waiting creatures as a multiset and keeps waiting
    /// while some recipe can still use everything offered.
    pub fn check_temple_sacrifice(&mut self) -> SacrificeOutcome {
        // Creatures wait where they were dropped; captured heroes wait in the
        // prison queue but count once their prisoner is standing on a temple
        // tile. Creatures first, by id, then the captives in queue order.
        let mut offered: Vec<(OfferingKey, (i32, i32), Option<u32>, Option<usize>)> = self
            .creatures
            .iter()
            .filter(|creature| creature.sacrificing)
            .map(|creature| {
                (
                    OfferingKey::Creature(creature.kind),
                    creature.at,
                    Some(creature.id),
                    None,
                )
            })
            .collect();
        offered.sort_by_key(|(_, _, id, _)| *id);
        for (index, prisoner) in self.prisoners.iter().enumerate() {
            if matches!(
                self.grid.get(prisoner.at.0, prisoner.at.1),
                Some(Tile::Temple)
            ) {
                offered.push((
                    OfferingKey::Hero(prisoner.kind),
                    prisoner.at,
                    None,
                    Some(index),
                ));
            }
        }
        let keys: Vec<OfferingKey> = offered.iter().take(3).map(|(key, _, _, _)| *key).collect();
        if keys.len() < 2 {
            return SacrificeOutcome::Waiting {
                offered: keys.len(),
            };
        }
        for count in 2..=keys.len() {
            let found = self
                .sacrifices
                .iter()
                .find(|recipe| recipe.is_playable() && recipe.accepts(&keys[..count]))
                .copied();
            let Some(recipe) = found else {
                continue;
            };
            let at = offered[0].1;
            let consumed_creatures: Vec<u32> = offered[..count]
                .iter()
                .filter_map(|(_, _, id, _)| *id)
                .collect();
            let mut consumed_prisoners: Vec<usize> = offered[..count]
                .iter()
                .filter_map(|(_, _, _, index)| *index)
                .collect();
            // The reward belongs to the player whose creatures were offered,
            // which is not necessarily `keeper_id()`: the port uses both 0
            // and the script's player id for the human side.
            let owner = consumed_creatures
                .first()
                .and_then(|id| {
                    self.creatures
                        .iter()
                        .find(|creature| creature.id == *id)
                })
                .map(|creature| creature.owner)
                .unwrap_or_else(|| self.keeper_id());
            self.creatures
                .retain(|creature| !consumed_creatures.contains(&creature.id));
            consumed_prisoners.sort_unstable();
            for index in consumed_prisoners.into_iter().rev() {
                self.prisoners.remove(index);
            }
            self.sacrifices_made = self.sacrifices_made.saturating_add(1);
            if let Some(reward) = recipe.reward_creature() {
                self.spawn_creature(reward, at);
                self.log(format!(
                    "The temple accepts the sacrifice and grants a {}.",
                    reward.name()
                ));
                self.event(GameEvent::Summon);
                return SacrificeOutcome::Granted { creature: reward };
            }
            if let Some(object) = recipe.reward_object() {
                self.apply_temple_reward(object, at, owner);
                return SacrificeOutcome::GrantedSpecial { object };
            }
        }
        let extendable = self
            .sacrifices
            .iter()
            .any(|recipe| recipe.is_playable() && recipe.accepts_prefix(&keys));
        if extendable {
            SacrificeOutcome::Waiting {
                offered: keys.len(),
            }
        } else {
            SacrificeOutcome::Refused
        }
    }

    /// Apply one of the temple's `Objects.kwd` special rewards.
    ///
    /// The bodies are the recovered ones from `FUN_0049aee0`, mapped onto the
    /// machinery this port has:
    ///
    /// - 118 Reveal Map sets the revealed flag on every map tile. FreeDKII
    ///   draws no fog of war, so the whole map is already visible; the reward
    ///   is recorded and leaves it as it was.
    /// - 119 Make Safe raises every wall beside the player's own ground to
    ///   its terrain's full health ([`World::make_safe`]).
    /// - 122 Mana Boost adds [`TEMPLE_MANA_BOOST`] and clamps to the realm's
    ///   mana ceiling.
    /// - 124 Receive Imps spawns [`TEMPLE_RECEIVE_IMPS`] imps at
    ///   [`TEMPLE_IMP_LEVEL`] around the offering, owned by the offering
    ///   player. The count is variable 188 (shipped 10) and the four level-ups
    ///   are the body's own.
    fn apply_temple_reward(&mut self, reward: TempleReward, at: (i32, i32), owner: u8) {
        match reward {
            TempleReward::ManaBoost => {
                let cap = self.mana_max.max(self.mana);
                self.mana = self.mana.saturating_add(TEMPLE_MANA_BOOST).min(cap);
            }
            TempleReward::ReceiveImps => {
                for _ in 0..TEMPLE_RECEIVE_IMPS {
                    let id = self.spawn_creature_at(CreatureKind::Imp, at, TEMPLE_IMP_LEVEL);
                    if let Some(creature) = self.creatures.iter_mut().find(|c| c.id == id) {
                        creature.owner = owner;
                    }
                }
            }
            TempleReward::MakeSafe => {
                self.make_safe(owner);
            }
            TempleReward::RevealMap => {}
        }
        self.log(format!(
            "The temple accepts the sacrifice at ({}, {}) and grants {}: {}.",
            at.0,
            at.1,
            reward.name(),
            reward.description()
        ));
    }

    /// Use the special object lying on `at`.
    ///
    /// The campaign places 180 of these across its maps. The original uses one
    /// by carrying it and putting it down; FreeDKII applies it on the click
    /// and removes it, which is this port's own interaction. A special that
    /// has no effect in this port is still consumed and says so in the log.
    pub fn use_special_at(&mut self, at: (i32, i32)) -> Result<String, String> {
        let Some(index) = self.specials.iter().position(|special| special.at == at) else {
            return Err("There is no special object on that tile.".to_string());
        };
        let special = self.specials.remove(index);
        let outcome = self.apply_special(special.object_id, at);
        let message = format!("{}: {outcome}", special.name());
        self.log(message.clone());
        Ok(message)
    }

    /// Read the spell book lying on `at`.
    ///
    /// The book's editor field names a 1-based `KeeperSpells.kwd` row; the
    /// port makes that spell available. All thirteen shipped rows are
    /// modelled, so the `None` arm only answers a book whose field names no
    /// row.
    pub fn use_spellbook_at(&mut self, at: (i32, i32)) -> Result<String, String> {
        let Some(index) = self.spellbooks.iter().position(|book| book.at == at) else {
            return Err("There is no spell book on that tile.".to_string());
        };
        let book = self.spellbooks.remove(index);
        let message = match book.spell() {
            Some(spell) if self.spell_available(spell) => {
                format!("{} is already known.", spell.name())
            }
            Some(spell) => {
                self.set_spell_available(spell, true);
                format!("You read the spell book and learn {}.", spell.name())
            }
            None => format!(
                "The book teaches {}, which this port does not model.",
                book.name()
            ),
        };
        self.log(message.clone());
        Ok(message)
    }

    /// Repair the walls around the Keeper's own ground (object 119).
    ///
    /// `0x49b270` walks the map, takes a tile the player owns, looks at its
    /// eight neighbours, and tops each wall among them up to its terrain's
    /// maximum word: `Terrain.kwd +0x1FF`, the same value the terrain loader
    /// copies into the definition. Returns how many tiles were repaired.
    fn make_safe(&mut self, keeper: u8) -> usize {
        let mut targets = std::collections::BTreeSet::new();
        for y in 0..self.grid.height() {
            for x in 0..self.grid.width() {
                if self.grid.owner(x, y) != keeper {
                    continue;
                }
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let (nx, ny) = (x + dx, y + dy);
                        let Some(tile) = self.grid.get(nx, ny) else {
                            continue;
                        };
                        if !matches!(tile, Tile::Rock | Tile::Gold | Tile::Gems) {
                            continue;
                        }
                        let max = wall_max_for_code(self.grid.terrain_code(nx, ny));
                        if max > 0 && self.grid.wall(nx, ny) != Some(max) {
                            targets.insert((nx, ny, max));
                        }
                    }
                }
            }
        }
        let repaired = targets.len();
        for (x, y, max) in targets {
            self.grid.set_wall(x, y, max);
        }
        repaired
    }

    /// Bring down every reinforced wall outside the Keeper's ground (object
    /// 120).
    ///
    /// `0x49b480` walks every map tile, skips the user's own ground, and for a
    /// terrain whose flags at `+0x17b` carry bit `0x800` applies the tile's
    /// whole remaining health as damage. In `Terrain.kwd` only record 9,
    /// Reinforced Wall, sets that bit, and its collapse byte is 2 (Rock).
    fn destroy_walls(&mut self, keeper: u8) -> usize {
        let mut collapsed = 0;
        for y in 0..self.grid.height() {
            for x in 0..self.grid.width() {
                if self.grid.owner(x, y) == keeper
                    || !terrain_breaks_with_special(self.grid.terrain_code(x, y))
                {
                    continue;
                }
                self.grid.set(x, y, Tile::Rock);
                self.grid.set_terrain_code(x, y, 2);
                collapsed += 1;
            }
        }
        collapsed
    }

    /// Apply one placed `Objects.kwd` special, the body of `FUN_0049aee0`
    /// mapped onto this port's machinery. `at` is the tile the object stood
    /// on, which is where `Receive Imps` lands.
    fn apply_special(&mut self, object_id: u8, at: (i32, i32)) -> String {
        let keeper = self.keeper_id();
        match object_id {
            117 => {
                let mut raised = 0;
                for creature in self.creatures.iter_mut().filter(|creature| {
                    !creature.is_rival(keeper) && creature.hp > 0
                }) {
                    let next = creature
                        .curves
                        .total_xp_for((creature.level() + 1).min(MAX_LEVEL));
                    if creature.add_xp(next.saturating_sub(creature.xp)) > 0 {
                        raised += 1;
                    }
                    creature.hp = creature.max_hp();
                }
                format!("{raised} of your creatures gain a level and are healed.")
            }
            118 => {
                "the map is already fully visible in this port, so nothing changes".to_string()
            }
            119 => {
                let repaired = self.make_safe(keeper);
                if repaired == 0 {
                    "every wall beside your ground is already whole".to_string()
                } else {
                    format!("{repaired} wall tile(s) are repaired to full strength.")
                }
            }
            120 => {
                let collapsed = self.destroy_walls(keeper);
                if collapsed == 0 {
                    "there are no reinforced walls outside your ground to bring down".to_string()
                } else {
                    format!("{collapsed} reinforced wall tile(s) collapse into rock.")
                }
            }
            121 => {
                self.gold = self.gold.saturating_add(self.special_gold);
                format!("{} gold is added to your treasury.", self.special_gold)
            }
            122 => {
                let cap = self.mana_max.max(self.mana);
                self.mana = self.mana.saturating_add(TEMPLE_MANA_BOOST).min(cap);
                format!("{TEMPLE_MANA_BOOST} mana is restored.")
            }
            123 => {
                let mut stunned = 0;
                let mut stunned_ids = Vec::new();
                for creature in self.creatures.iter_mut().filter(|creature| {
                    creature.is_rival(keeper) && creature.kind == CreatureKind::Imp && creature.hp > 0
                }) {
                    creature.stun = SPECIAL_STUN_TICKS;
                    creature.job = Job::Idle;
                    creature.cooldown = SPECIAL_STUN_TICKS as u32;
                    creature.move_cooldown = SPECIAL_STUN_TICKS as u32;
                    stunned_ids.push(creature.id);
                    stunned += 1;
                }
                // Kind 15 `Stunned` runs on the victim's own tree; the port
                // has no drop here, so this is the non-drop stun the
                // executable raises at `0x489792`.
                for id in stunned_ids {
                    self.script_raise(script::Subject::Creature(id), 15);
                }
                format!("{stunned} enemy imp(s) are stunned.")
            }
            124 => {
                for _ in 0..TEMPLE_RECEIVE_IMPS {
                    let id = self.spawn_creature_at(CreatureKind::Imp, at, TEMPLE_IMP_LEVEL);
                    if let Some(creature) = self.creatures.iter_mut().find(|c| c.id == id) {
                        creature.owner = keeper;
                    }
                }
                format!("{TEMPLE_RECEIVE_IMPS} imps arrive to serve you.")
            }
            125 => {
                let mut cheered = 0;
                for creature in self
                    .creatures
                    .iter_mut()
                    .filter(|creature| !creature.is_rival(keeper) && creature.hp > 0)
                {
                    creature.morale = 100;
                    cheered += 1;
                }
                format!("{cheered} of your creatures are made happy.")
            }
            126 => {
                let mut saddened = 0;
                let mut saddened_ids = Vec::new();
                for creature in self
                    .creatures
                    .iter_mut()
                    .filter(|creature| creature.is_rival(keeper) && creature.hp > 0)
                {
                    creature.morale = 0;
                    saddened_ids.push(creature.id);
                    saddened += 1;
                }
                // Morale driven to zero is the kind-11 `Angry` event.
                for id in saddened_ids {
                    self.script_raise(script::Subject::Creature(id), 11);
                }
                format!("{saddened} enemy creature(s) are made unhappy.")
            }
            127 => {
                let Some(index) = self
                    .creatures
                    .iter()
                    .position(|creature| creature.at == at && creature.hp > 0)
                else {
                    return "no creature stands on the object's tile, so nothing is killed".to_string();
                };
                let creature = &mut self.creatures[index];
                // `FUN_0049bc20` skips only a creature owned by the user, so
                // a rival's or a wild creature is killed.
                if creature.owner == keeper {
                    format!("{} is yours, so the object spares it.", creature.kind.name())
                } else {
                    let name = creature.kind.name();
                    creature.hp = 0;
                    format!("{} is killed.", name)
                }
            }
            128 => {
                let mut healed = 0;
                for creature in self
                    .creatures
                    .iter_mut()
                    .filter(|creature| !creature.is_rival(keeper) && creature.hp > 0)
                {
                    creature.hp = creature.max_hp();
                    healed += 1;
                }
                format!("{healed} of your creatures are healed to full.")
            }
            129 => {
                "nothing is located: the original marks hidden land on its map overlay, which this port does not have".to_string()
            }
            _ => "nothing happens".to_string(),
        }
    }

    /// The step the library is working on, if any is left.
    pub fn research_target(&self) -> Option<ResearchStep> {
        self.research_order.get(self.research_step).copied()
    }

    /// Percent of the current step's points banked, 0 to 100.
    pub fn research_percent(&self) -> u32 {
        match self.research_target() {
            Some(step) if step.points > 0 => {
                ((u64::from(self.research_progress) * 100 / u64::from(step.points)) as u32).min(100)
            }
            Some(_) => 100,
            None => 0,
        }
    }

    /// This target's place in the library's remaining queue: 1 for the step
    /// it studies now, 2 for the next, and so on.
    ///
    /// `None` means the realm already offers the object, or its rows never
    /// made it researchable, so the library will never study it.
    pub fn research_queue_position(&self, target: ResearchTarget) -> Option<usize> {
        if self.research_target_available(target) {
            return None;
        }
        self.research_order
            .get(self.research_step..)
            .unwrap_or(&[])
            .iter()
            .position(|step| step.target == target)
            .map(|offset| offset + 1)
    }

    /// Bank research the realm's libraries produced.
    ///
    /// The original spends the points on the first unreached step of its
    /// order and discards anything over the requirement; a step whose object
    /// the realm already grants costs nothing and is skipped.
    pub fn add_research_points(&mut self, points: u32) {
        if points == 0 {
            return;
        }
        self.research_progress = self.research_progress.saturating_add(points);
        self.advance_research();
    }

    fn advance_research(&mut self) {
        loop {
            self.skip_researched_steps();
            let Some(step) = self.research_order.get(self.research_step).copied() else {
                return;
            };
            if self.research_progress < step.points {
                return;
            }
            self.research_progress = 0;
            self.research_step += 1;
            self.grant_research_target(step.target);
        }
    }

    fn skip_researched_steps(&mut self) {
        while let Some(step) = self.research_order.get(self.research_step).copied() {
            if !self.research_target_available(step.target) {
                break;
            }
            self.research_step += 1;
        }
    }

    fn research_target_available(&self, target: ResearchTarget) -> bool {
        match target {
            ResearchTarget::Room(room) => self.room_available(room),
            ResearchTarget::Creature(kind) => self.creature_available(kind),
            ResearchTarget::Trap(kind) => self.trap_available(kind),
            ResearchTarget::Spell(spell) => self.spell_available(spell),
        }
    }

    fn grant_research_target(&mut self, target: ResearchTarget) {
        match target {
            ResearchTarget::Room(room) => {
                self.make_room_available(room);
            }
            ResearchTarget::Creature(kind) => {
                if !self.creature_available(kind) {
                    self.available_creatures.push(kind);
                    self.available_creatures.sort_by_key(|kind| {
                        CreatureKind::ALL.iter().position(|entry| entry == kind)
                    });
                }
                self.log(format!("Your portal may now attract the {}.", kind.name()));
            }
            ResearchTarget::Trap(kind) => {
                if !self.trap_available(kind) {
                    self.available_traps.push(kind);
                    self.available_traps
                        .sort_by_key(|kind| TrapKind::ALL.iter().position(|entry| entry == kind));
                }
                self.log(format!("The workshop can now make the {}.", kind.name()));
            }
            ResearchTarget::Spell(spell) => {
                if !self.spell_available(spell) {
                    self.available_spells.push(spell);
                    self.available_spells
                        .sort_by_key(|spell| Spell::ALL.iter().position(|entry| entry == spell));
                }
                self.log(format!("The spell book now holds {}.", spell.name()));
            }
        }
    }

    /// Build a `w` x `h` room with its top-left corner at `(x, y)`.
    ///
    /// Every tile must be open ground, so a room cannot be stamped over rock,
    /// gold, the heart, another room or a door.
    pub fn build(&mut self, x: i32, y: i32, w: i32, h: i32, room: RoomKind) -> Result<(), String> {
        if !self.room_available(room) {
            return Err(format!(
                "the {} is not available in this realm",
                room.name()
            ));
        }
        if w <= 0 || h <= 0 || w > 40 || h > 24 {
            return Err("a room must be between 1x1 and 40x24".to_string());
        }
        let bridge = room.is_bridge();
        for dy in 0..h {
            for dx in 0..w {
                match self.grid.get(x + dx, y + dy) {
                    None => {
                        return Err(format!("({}, {}) is off the map", x + dx, y + dy));
                    }
                    Some(Tile::Dirt | Tile::Floor) if !bridge => {}
                    Some(Tile::Water) if bridge => {}
                    // Only stone spans lava.
                    Some(Tile::Lava) if room == RoomKind::StoneBridge => {}
                    Some(other) => {
                        let needed = if room == RoomKind::StoneBridge {
                            "water or lava"
                        } else if bridge {
                            "water"
                        } else {
                            "open ground"
                        };
                        return Err(format!(
                            "({}, {}) is {}, not {needed}",
                            x + dx,
                            y + dy,
                            tile_name(other)
                        ));
                    }
                }
            }
        }

        let tiles = (w * h) as u32;
        let cost = room.cost().saturating_mul(tiles);
        if self.gold < cost {
            return Err(format!(
                "{} tiles of {} cost {} gold, you have {}",
                tiles,
                room.name(),
                cost,
                self.gold
            ));
        }

        self.gold -= cost;
        let keeper = self.keeper_id();
        // A bridge is laid on the hazard; remember which so selling can put it
        // back.
        if bridge {
            for dy in 0..h {
                for dx in 0..w {
                    if let Some(under) = self.grid.get(x + dx, y + dy) {
                        self.bridge_under.push(((x + dx, y + dy), under));
                    }
                }
            }
        }
        for dy in 0..h {
            for dx in 0..w {
                self.grid.set(x + dx, y + dy, room.tile());
                self.grid.set_owner(x + dx, y + dy, keeper);
            }
        }
        self.log(format!(
            "Built {} ({} tiles) at ({x}, {y}) for {cost} gold.",
            room.name(),
            tiles
        ));
        self.event(GameEvent::Build);
        Ok(())
    }

    /// Place a trap on floor. Requires a workshop.
    pub fn place_trap(&mut self, x: i32, y: i32, kind: TrapKind) -> Result<(), String> {
        self.check_floor(x, y, "a trap")?;
        if !self.trap_available(kind) {
            return Err(format!("the {} is not offered in this realm", kind.name()));
        }
        if self.room_count(RoomKind::Workshop) == 0 {
            return Err("traps need a workshop first".to_string());
        }
        if self.traps.iter().any(|trap| trap.at == (x, y))
            || self.doors.iter().any(|door| door.at == (x, y))
        {
            return Err(format!("({x}, {y}) is already trapped or doored"));
        }
        // A crate an imp hauled in supplies this trap instead of gold.
        let spare = self
            .spares
            .iter()
            .position(|spare| *spare == CrateKind::Trap(kind));
        if spare.is_none() && self.gold < kind.cost() {
            return Err(format!(
                "{} costs {} gold, you have {}",
                kind.name(),
                kind.cost(),
                self.gold
            ));
        }
        if let Some(index) = spare {
            self.spares.remove(index);
        } else {
            self.gold -= kind.cost();
        }
        self.traps.push(Trap {
            at: (x, y),
            kind,
            charges: kind.charges(),
            owner: self.keeper_id(),
            cooldown: 0,
        });
        if spare.is_some() {
            self.log(format!(
                "Placed a {} at ({x}, {y}) from its crate.",
                kind.name()
            ));
        } else {
            self.log(format!("Placed a {} at ({x}, {y}).", kind.name()));
        }
        self.event(GameEvent::Build);
        Ok(())
    }

    /// Place a door on floor. Requires a workshop.
    pub fn place_door(&mut self, x: i32, y: i32, kind: DoorKind) -> Result<(), String> {
        if !kind.buildable() {
            return Err(format!("the workshop cannot make a {}", kind.name()));
        }
        self.check_floor(x, y, "a door")?;
        if !self.door_available(kind) {
            return Err(format!("the {} is not offered in this realm", kind.name()));
        }
        if self.room_count(RoomKind::Workshop) == 0 {
            return Err("doors need a workshop first".to_string());
        }
        if self.traps.iter().any(|trap| trap.at == (x, y))
            || self.doors.iter().any(|door| door.at == (x, y))
        {
            return Err(format!("({x}, {y}) is already trapped or doored"));
        }
        // A crate an imp hauled in supplies this door instead of gold.
        let spare = self
            .spares
            .iter()
            .position(|spare| *spare == CrateKind::Door(kind));
        if spare.is_none() && self.gold < kind.cost() {
            return Err(format!(
                "{} costs {} gold, you have {}",
                kind.name(),
                kind.cost(),
                self.gold
            ));
        }
        // A hauled crate is the door itself; otherwise the workshop has to
        // have manufactured it first, spending the points its workers banked
        // (record `0x234`, read in tenths).
        let points = kind.manufacturing_points();
        if spare.is_none() && self.manufacturing < points {
            return Err(format!(
                "the workshop has not made a {} yet: {} of {} points",
                kind.name(),
                self.manufacturing,
                points
            ));
        }
        if let Some(index) = spare {
            self.spares.remove(index);
        } else {
            self.gold -= kind.cost();
            self.manufacturing -= points;
        }
        self.grid.set(x, y, Tile::Door);
        self.grid.set_owner(x, y, self.keeper_id());
        self.doors.push(Door {
            at: (x, y),
            kind,
            hp: kind.hp(),
            owner: self.keeper_id(),
            retaliate: 0,
        });
        self.log(format!("Hung a {} at ({x}, {y}).", kind.name()));
        self.event(GameEvent::Build);
        Ok(())
    }

    /// The creature standing on `at`, if any.
    pub fn creature_at(&self, at: (i32, i32)) -> Option<&Creature> {
        self.creatures.iter().find(|creature| creature.at == at)
    }

    /// Move one creature a single tile under the Keeper's direct control.
    pub fn move_creature(&mut self, id: u32, dx: i32, dy: i32) -> Result<(), String> {
        let index = self
            .creatures
            .iter()
            .position(|creature| creature.id == id)
            .ok_or("that creature is gone")?;
        if self.creatures[index].stun > 0 {
            return Err("the creature is still stunned from the drop".to_string());
        }
        if self.creatures[index].frozen > 0 {
            return Err("the creature is frozen solid".to_string());
        }
        let target = (
            self.creatures[index].at.0 + dx,
            self.creatures[index].at.1 + dy,
        );
        if target.0 < 0
            || target.1 < 0
            || target.0 >= self.grid.width()
            || target.1 >= self.grid.height()
        {
            return Err("the edge of the map blocks the way".to_string());
        }
        if !matches!(self.grid.get(target.0, target.1), Some(tile) if tile.is_walkable()) {
            return Err("solid rock blocks the way".to_string());
        }
        if let Some(door) = self.doors.iter().find(|door| door.at == target) {
            if door.owner != self.keeper_id() || door.kind.blocks_everyone() {
                return Err("a door of another side blocks the way".to_string());
            }
        }
        if self.creatures.iter().any(|creature| creature.at == target)
            || self.heroes.iter().any(|hero| hero.at == target)
        {
            return Err("something is already there".to_string());
        }
        self.creatures[index].at = target;
        self.creatures[index].move_cooldown = 0;
        self.creatures[index].job = Job::Idle;
        Ok(())
    }

    /// Attack the nearest hero in reach with one creature.
    pub fn creature_attack(&mut self, id: u32) -> Result<(), String> {
        let index = self
            .creatures
            .iter()
            .position(|creature| creature.id == id)
            .ok_or("that creature is gone")?;
        if self.creatures[index].stun > 0 {
            return Err("the creature is still stunned from the drop".to_string());
        }
        if self.creatures[index].frozen > 0 {
            return Err("the creature is frozen solid".to_string());
        }
        let Some(hero_index) = nearest_hero(&self.heroes, self.creatures[index].at) else {
            return Err("there is no hero nearby".to_string());
        };
        let hero_at = self.heroes[hero_index].at;
        let distance = (hero_at.0 - self.creatures[index].at.0).abs()
            + (hero_at.1 - self.creatures[index].at.1).abs();
        if distance > self.creatures[index].kind.range() {
            return Err("the hero is out of reach".to_string());
        }
        if self.creatures[index].cooldown > 0 {
            return Err("the creature is still recovering".to_string());
        }
        let damage = self.creatures[index].damage();
        self.heroes[hero_index].hp -= damage;
        self.creatures[index].cooldown = CREATURE_ATTACK_COOLDOWN;
        // No experience for the blow or the kill: `0x4501b0` is the only
        // function that adds to `+0x3fe`, and its positive callers are the nine
        // work-room handlers, while the penalty variable is 0. The original's
        // combat never levels a creature.
        if self.heroes[hero_index].hp <= 0 {
            self.creatures[index].kills += 1;
        }
        Ok(())
    }

    /// Slap a creature: it loses a little health but snaps back to work.
    pub fn slap(&mut self, x: i32, y: i32) -> Result<(), String> {
        let index = self
            .creatures
            .iter()
            .position(|creature| creature.at == (x, y))
            .ok_or_else(|| format!("there is no creature at ({x}, {y})"))?;
        if self.creatures[index].hp <= 1 {
            return Err("the creature is too weak to be slapped".to_string());
        }
        self.creatures[index].take_damage(1);
        self.creatures[index].move_cooldown = 0;
        self.creatures[index].cooldown = 0;
        let id = self.creatures[index].id;
        self.script_state.slaps = self.script_state.slaps.saturating_add(1);
        self.script_raise(script::Subject::Creature(id), 5);
        self.log(format!(
            "You slap the {} back to work.",
            self.creatures[index].kind.name()
        ));
        Ok(())
    }

    /// Sell one tile of a room, a trap or a door for half its cost.
    ///
    /// Only the Keeper's own traps and doors can be sold; the maps stage
    /// other players' defences, and those are not the Keeper's to cash in.
    pub fn sell(&mut self, x: i32, y: i32) -> Result<(), String> {
        let keeper = self.keeper_id();
        if let Some(index) = self.traps.iter().position(|trap| trap.at == (x, y)) {
            if self.traps[index].owner != keeper {
                return Err("that trap belongs to another player".to_string());
            }
            let trap = self.traps.remove(index);
            let refund = trap.kind.cost() / 2;
            self.gold = self.gold.saturating_add(refund);
            self.log(format!(
                "Sold a {} at ({x}, {y}) for {refund} gold.",
                trap.kind.name()
            ));
            return Ok(());
        }
        if let Some(index) = self.doors.iter().position(|door| door.at == (x, y)) {
            if self.doors[index].owner != keeper {
                return Err("that door belongs to another player".to_string());
            }
            let door = self.doors.remove(index);
            let refund = door.kind.cost() / 2;
            self.gold = self.gold.saturating_add(refund);
            self.grid.set(x, y, Tile::Floor);
            self.log(format!(
                "Sold a {} at ({x}, {y}) for {refund} gold.",
                door.kind.name()
            ));
            return Ok(());
        }
        if let Some(index) = self.bridge_under.iter().position(|(at, _)| *at == (x, y)) {
            let tile = self.grid.get(x, y).unwrap_or(Tile::WoodenBridge);
            let (_, under) = self.bridge_under.remove(index);
            let refund = if tile == Tile::StoneBridge {
                RoomKind::StoneBridge.cost() / 2
            } else {
                RoomKind::WoodenBridge.cost() / 2
            };
            self.grid.set(x, y, under);
            self.gold = self.gold.saturating_add(refund);
            self.log(format!("Sold a tile of bridge at ({x}, {y}) for {refund} gold."));
            return Ok(());
        }
        match self.grid.get(x, y) {
            Some(tile) if tile.room().is_some() => {
                let room = tile.room().unwrap();
                let refund = room.cost() / 2;
                self.grid.set(x, y, Tile::Floor);
                self.gold = self.gold.saturating_add(refund);
                self.log(format!(
                    "Sold a tile of {} at ({x}, {y}) for {refund} gold.",
                    room.name()
                ));
                Ok(())
            }
            Some(other) => Err(format!(
                "({x}, {y}) is {}; nothing to sell",
                tile_name(other)
            )),
            None => Err(format!("({x}, {y}) is off the map")),
        }
    }

    fn check_floor(&self, x: i32, y: i32, what: &str) -> Result<(), String> {
        match self.grid.get(x, y) {
            Some(Tile::Floor) => Ok(()),
            Some(tile) if tile.room().is_some() => Err(format!(
                "({x}, {y}) is {}, and {what} must stand on open floor",
                tile_name(tile)
            )),
            Some(other) => Err(format!(
                "({x}, {y}) is {}; {what} needs floor",
                tile_name(other)
            )),
            None => Err(format!("({x}, {y}) is off the map")),
        }
    }

    /// Summon a creature at the heart.
    pub fn summon(&mut self, kind: CreatureKind) -> Result<(), String> {
        if self.summon_cooldown > 0 {
            return Err(format!(
                "a creature is still on its way ({} ticks)",
                self.summon_cooldown
            ));
        }
        if kind == CreatureKind::Horny
            && self.creatures.iter().any(|c| c.kind == CreatureKind::Horny)
        {
            return Err("Horny is already loose in this dungeon".to_string());
        }
        if self.research < kind.research_tier() {
            return Err(format!(
                "{} needs {} research, you have {}",
                kind.name(),
                kind.research_tier(),
                self.research
            ));
        }
        if let Some(room) = kind.required_room() {
            if self.room_count(room) == 0 {
                return Err(format!("{}s need a {}", kind.name(), room.name()));
            }
        }
        // Variables 73 and 177: one portal supports fifteen creatures and
        // every further portal five more. The draw from the portal already
        // stops at that allowance; a summon has to as well, or the army a
        // player can call is bounded only by their mana bar.
        let allowance = self.portal_allowance();
        let army = self.army_size();
        if allowance > 0 && army >= allowance {
            return Err(format!(
                "your portals support {} creatures and you have {}",
                allowance, army
            ));
        }
        if self.mana < kind.mana_cost() {
            return Err(format!(
                "{} costs {} mana, you have {}",
                kind.name(),
                kind.mana_cost(),
                self.mana
            ));
        }
        self.mana -= kind.mana_cost();
        self.summon_cooldown = SUMMON_INTERVAL;
        self.spawn_creature(kind, self.heart_at);
        // Create Imp and Summon Horny are Keeper spells in the original's
        // table; the Creature palette calls this same path.
        match kind {
            CreatureKind::Imp => self.note_keeper_spell(4),
            CreatureKind::Horny => self.note_keeper_spell(5),
            _ => {}
        }
        self.log(format!("A {} joins your dungeon.", kind.name()));
        self.event(GameEvent::Summon);
        Ok(())
    }

    /// Cast a Keeper spell with no named target.
    ///
    /// The spells that act on one thing — `Heal` above all — need
    /// [`World::cast_at`]; the others keep the port's nearest-hero or
    /// beside-the-heart stand-in for a click.
    pub fn cast(&mut self, spell: Spell) -> Result<(), String> {
        self.cast_targeted(spell, None)
    }

    /// Cast a Keeper spell at a map tile, the way the hand names its target.
    ///
    /// `Thunderbolt` and `OneShotReaper` strike the hero standing on `at`,
    /// `Chicken` and `Turncoat` transform it, `Heal` mends the player's
    /// creature there, `Possession` takes it, `Create Imp` calls a worker onto
    /// the tile, `Create Gold` drops its pile on it, `Call to Arms` rallies
    /// creatures to it, and `Tremor`/`Inferno` centre their landing point on
    /// it. A spell that takes no target ignores `at`.
    pub fn cast_at(&mut self, spell: Spell, at: (i32, i32)) -> Result<(), String> {
        // Gold needs open floor to land on. The aimed spells report the thing
        // they cannot find (`no hero stands on ...`) rather than the tile.
        if spell == Spell::CreateGold
            && self.grid.get(at.0, at.1).map(Tile::is_walkable) != Some(true)
        {
            return Err(format!("there is no floor to drop gold on at {}, {}", at.0, at.1));
        }
        self.cast_targeted(spell, Some(at))
    }

    fn cast_targeted(&mut self, spell: Spell, target: Option<(i32, i32)>) -> Result<(), String> {
        if !self.spell_available(spell) {
            return Err(format!("{} is not offered in this realm", spell.name()));
        }
        if self.research < spell.research_tier() {
            return Err(format!(
                "{} needs {} research, you have {}",
                spell.name(),
                spell.research_tier(),
                self.research
            ));
        }
        if self.mana < spell.cost() {
            return Err(format!(
                "{} costs {} mana, you have {}",
                spell.name(),
                spell.cost(),
                self.mana
            ));
        }

        match spell {
            Spell::SummonHorny => return self.summon(CreatureKind::Horny),
            Spell::Possession => {
                // The spell's own record is `KeeperSpells.kwd` row 2, priced
                // 500. A click names one of your creatures; a bare cast is
                // refused, as Heal's is, because the hand must name the thing
                // it takes.
                let Some(at) = target else {
                    return Err(
                        "Possession takes one creature: cast it on the creature's tile"
                            .to_string(),
                    );
                };
                let keeper = self.keeper_id();
                let Some(index) = self
                    .creatures
                    .iter()
                    .position(|creature| creature.at == at && !creature.is_rival(keeper))
                else {
                    return Err(format!("no creature of yours stands on {}, {}", at.0, at.1));
                };
                self.mana -= spell.cost();
                let id = self.creatures[index].id;
                // `note_possession` also counts the spell for the script's
                // cast condition; the shared tail below already does that, so
                // the field is set here instead of counting twice.
                self.possessed = Some(id);
            }
            Spell::CreateImp => {
                // `KeeperSpells.kwd` row 4 is priced 1500. The manual's
                // Create Imp calls a worker into being where the hand points;
                // a bare cast keeps the port's beside-the-heart stand-in. No
                // shipped row says whether the tile must be claimed, so any
                // free walkable tile is accepted and that is port policy.
                let at = match target {
                    Some(at) => at,
                    None => self.free_spot(self.heart_at),
                };
                if self.grid.get(at.0, at.1).map(Tile::is_walkable) != Some(true) {
                    return Err(format!("no floor to call an imp onto at {}, {}", at.0, at.1));
                }
                if self.creatures.iter().any(|creature| creature.at == at)
                    || self.heroes.iter().any(|hero| hero.at == at)
                {
                    return Err(format!("the tile at {}, {} is taken", at.0, at.1));
                }
                self.mana -= spell.cost();
                self.spawn_creature_at(CreatureKind::Imp, at, 1);
                self.log(format!("An imp answers the call at {}, {}.", at.0, at.1));
            }
            Spell::CreateGold => {
                // The manual (10.2.11): the spell "dumps a pile of wealth in
                // the spot where it is cast", which the Hand or an imp then
                // banks. A click names that spot; a bare cast keeps the
                // port's beside-the-heart stand-in.
                let at = match target {
                    Some(at) => at,
                    None => self.free_spot(self.heart_at),
                };
                self.mana -= spell.cost();
                self.add_gold_pile(at, 300);
                self.log(format!(
                    "Mana hardens into a pile of 300 gold at {}, {}.",
                    at.0, at.1
                ));
            }
            Spell::Thunderbolt | Spell::OneShotReaper => {
                let index = match target {
                    Some(at) => self.hero_at(at).ok_or_else(|| {
                        format!("no hero stands on {}, {}", at.0, at.1)
                    })?,
                    None => self
                        .nearest_hero_index()
                        .ok_or_else(|| "there is no hero to strike".to_string())?,
                };
                self.mana -= spell.cost();
                // `FUN_004b2a40` picks the runtime spell's pair by whether a
                // thing was clicked: +0x4B/+0x4C (record +0x114) with a target,
                // +0x42/+0x43 (record +0xD0) without. Thunderbolt is 200 against
                // a creature, 150 on a bare cast; a click names one, while a
                // bare cast keeps the port's nearest-hero stand-in and reads
                // the untargeted 150 rather than a floor impact it cannot
                // place. OneShotReaper's
                // targeted column is 0 because its row is
                // unfinished and the original never offers it, so the port
                // keeps its own 99 rather than a spell that misses.
                // `0x4b1b00` chooses the pair by whether the click named a
                // thing: 200 at a creature (`+0x114`), 150 on a bare cast
                // (`+0xD0`). The bare cast still needs a place for the shot to
                // land, so the port keeps its nearest-hero stand-in but now
                // reads the untargeted number.
                let damage = if spell == Spell::Thunderbolt {
                    if target.is_some() { 200 } else { 150 }
                } else {
                    99
                };
                self.heroes[index].hp -= damage;
                self.log(format!(
                    "{} hits a {} for {damage}.",
                    spell.name(),
                    self.heroes[index].kind.name()
                ));
            }
            Spell::Heal => {
                // A positive health-modifying cast is refused while the target
                // already sits at its level-scaled health (`FUN_004b2a40`), so
                // a Heal with nothing to mend spends no mana. `Heal` casts
                // `Modify Health`, and its handler (`0x4a4a80`) clamps the
                // shipped 25000 (the `+0x114` column) to the target's missing
                // health, so it fills the clicked creature without overfilling.
                // The original has no untargeted Heal: the hand names one
                // creature, so a bare cast is refused rather than healing the
                // whole dungeon.
                let Some(at) = target else {
                    return Err(
                        "Heal mends one creature: cast it on the creature's tile".to_string()
                    );
                };
                let keeper = self.keeper_id();
                // Only the player's creatures are mended; a rival's wounded
                // creature on the tile is not the player's to heal.
                let Some(index) = self
                    .creatures
                    .iter()
                    .position(|creature| creature.at == at && !creature.is_rival(keeper))
                else {
                    return Err(format!("no creature of yours stands on {}, {}", at.0, at.1));
                };
                if self.creatures[index].hp >= self.creatures[index].max_hp() {
                    return Err("that creature is already at full health".to_string());
                }
                self.mana -= spell.cost();
                let name = self.creatures[index].kind.name().to_string();
                let creature = &mut self.creatures[index];
                let max = creature.max_hp();
                creature.hp = (creature.hp + 25_000).min(max);
                self.log(format!("The {name} is healed."));
            }
            Spell::Tremor | Spell::Inferno => {
                // The original casts both on the floor: `FUN_004b2a40`
                // spawns the shot at the clicked tile's position, and the
                // handlers (`0x4a6230`, `0x4a6550`) work from the shot
                // thing's own position (`+0x1a`), never from the hero list.
                // A click therefore centres the cast on the clicked tile.
                // A bare cast has no tile, so the port keeps its
                // nearest-hero centre stand-in, as it does for Thunderbolt;
                // that centre is port policy, not a recovered rule.
                let centre = match target {
                    Some(at) => at,
                    None => {
                        let index = self
                            .nearest_hero_index()
                            .ok_or_else(|| "there is no hero to strike".to_string())?;
                        self.heroes[index].at
                    }
                };
                self.mana -= spell.cost();
                if spell == Spell::Inferno {
                    // Inferno's handler runs two passes. The first is the
                    // shared area walk (`0x4a9e20`), whose split share lands
                    // on the dread accumulator (`+0x517`, via `0x45b970`),
                    // not on health; its amount is the definition word at
                    // `+0x52` (compact `+0x51`, record `+0xC4`), which is 0
                    // for shot 15, so that pass deals no health damage.
                    // The second is Inferno's own tile loop: it walks the
                    // square of `Data2` (`+0x140`) tiles around the landing
                    // point (clamped to the map) and calls `0x4a98b0` with
                    // `-Data1` on every qualifying thing inside its scaled
                    // radius. `FUN_004b2a40` writes the chosen amount into
                    // both `Data1` and `Data2`, so the tier amount is both
                    // the damage and the radius: 100 tiles on a bare cast,
                    // 125 when the click names a thing (`KeeperSpells.kwd`
                    // `+0xD0`/`+0x114`), which covers the whole 40x24 map
                    // either way. The loop's filters are still simplified:
                    // it tests only a hidden flag (`+0x12`) and the
                    // definition flag byte at `+0x686` (bit `0x20` set with
                    // bit `0x2000` clear skips), which the port reads as
                    // every living hero; there is no line-of-sight test in
                    // this pass, and the port has none either.
                    let damage = if target.is_some() { 125 } else { 100 };
                    let radius = damage;
                    let mut struck = 0;
                    for hero in &mut self.heroes {
                        if hero.hp <= 0 {
                            continue;
                        }
                        let dx = hero.at.0 - centre.0;
                        let dy = hero.at.1 - centre.1;
                        if dx.abs() <= radius
                            && dy.abs() <= radius
                            && dx * dx + dy * dy <= radius * radius
                        {
                            hero.hp -= damage;
                            struck += 1;
                        }
                    }
                    self.log(format!(
                        "{} sears the landing point for {damage}, striking {struck} hero{}!",
                        spell.name(),
                        if struck == 1 { "" } else { "es" }
                    ));
                } else {
                    // Tremor's handler does no health damage at all. It
                    // calls only the shared area walk with a literal radius
                    // of 2 and the same definition amount word (`+0x52`,
                    // shot 24 record `+0xC4` = 0), then spawns its effect
                    // through `0x5047f0`. The walk adds `amount / count`
                    // to each in-radius thing's dread accumulator
                    // (`FUN_0045b970` writes `+0x517`); with the shipped 0
                    // that share is 0, so as shipped Tremor neither wounds
                    // nor frightens through this path. (The radius argument
                    // is also passed raw where `0x4a9e20` expects a 12.12
                    // value, so the walk's first pass counts nothing.) The
                    // port does not model the `+0x517` accumulator on
                    // heroes -- its dread is a sampled panic counter -- so
                    // Tremor spends its mana and shakes the landing point
                    // without subtracting health. Its `5`/`7` tier pair
                    // reaches only the effect spawn's cadence/size
                    // arguments, which the port does not model either.
                    self.log(format!(
                        "{} shakes the ground at {}, {}!",
                        spell.name(),
                        centre.0,
                        centre.1
                    ));
                }
            }
            Spell::Chicken => {
                let index = match target {
                    Some(at) => self.hero_at(at).ok_or_else(|| {
                        format!("no hero stands on {}, {}", at.0, at.1)
                    })?,
                    None => self
                        .nearest_hero_index()
                        .ok_or_else(|| "there is no hero to strike".to_string())?,
                };
                self.mana -= spell.cost();
                let hero = &mut self.heroes[index];
                hero.kind = HeroKind::Chicken;
                hero.hp = hero.hp.min(HeroKind::Chicken.base_hp());
                hero.damage = 0;
                hero.bounty = 0;
                self.log("A hero squawks: the Chicken spell lands.");
            }
            Spell::Turncoat => {
                let index = match target {
                    Some(at) => self.hero_at(at).ok_or_else(|| {
                        format!("no hero stands on {}, {}", at.0, at.1)
                    })?,
                    None => self
                        .nearest_hero_index()
                        .ok_or_else(|| "there is no hero to strike".to_string())?,
                };
                self.mana -= spell.cost();
                self.note_party_turncoat(self.heroes[index].id);
                let hero = self.heroes.remove(index);
                let kind = creature_for_hero(hero.kind);
                self.spawn_creature(kind, hero.at);
                self.log(format!(
                    "A {} throws down its arms and joins you.",
                    hero.kind.name()
                ));
            }
            Spell::CallToArms => {
                // A click names the rally point; a bare cast keeps the
                // port's beside-the-heart stand-in. The original's rally
                // destination is unrecovered, so both the click point and
                // the bare-heart fallback are port policy.
                let rally = target.unwrap_or(self.heart_at);
                self.mana -= spell.cost();
                for index in 0..self.creatures.len() {
                    let at = self.free_spot(rally);
                    self.creatures[index].at = at;
                }
                if target.is_some() {
                    self.log(format!(
                        "Your creatures converge on {}, {}.",
                        rally.0, rally.1
                    ));
                } else {
                    self.log("Your creatures converge on the heart.");
                }
            }
            Spell::SightOfEvil => {
                self.mana -= spell.cost();
                let remaining = self.waves_total.saturating_sub(self.waves_spawned);
                let next_wave = self.waves_spawned + 1;
                if remaining == 0 {
                    self.log("Sight of Evil: no waves remain.");
                } else {
                    let roster = wave_roster(self.level, next_wave, self.waves_total);
                    let count = wave_size(self.level, next_wave, self.difficulty);
                    self.log(format!(
                        "Sight of Evil: wave {next_wave} brings {count} heroes ({roster})."
                    ));
                }
            }
        }
        self.note_keeper_spell(spell.kwd_index());
        self.event(GameEvent::Cast);
        Ok(())
    }

    /// Add gold to the pile at `at`, merging with one already there.
    fn add_gold_pile(&mut self, at: (i32, i32), amount: u32) {
        if amount == 0 {
            return;
        }
        if let Some(pile) = self.gold_piles.iter_mut().find(|pile| pile.at == at) {
            pile.amount = pile.amount.saturating_add(amount);
        } else {
            self.gold_piles.push(GoldPile { at, amount });
        }
    }

    /// Index of the living hero standing on `at`, when one does. A body
    /// awaiting cleanup is not a spell target.
    fn hero_at(&self, at: (i32, i32)) -> Option<usize> {
        self.heroes
            .iter()
            .position(|hero| hero.at == at && hero.hp > 0)
    }

    fn nearest_hero_index(&self) -> Option<usize> {
        self.heroes
            .iter()
            .enumerate()
            .filter(|(_, hero)| hero.hp > 0)
            .min_by_key(|(_, hero)| {
                (hero.at.0 - self.heart_at.0).abs() + (hero.at.1 - self.heart_at.1).abs()
            })
            .map(|(index, _)| index)
    }

    /// Repair every damaged door at its shipped rate.
    ///
    /// The engine's thing update heals a thing whose health sits below its
    /// definition's maximum by `Doors.kwd +0x21C`; the port runs that repair
    /// every [`DOOR_REPAIR_PERIOD_TICKS`] ticks to keep the tenths exact.
    fn repair_doors(&mut self) {
        for door in &mut self.doors {
            let max = door.kind.hp();
            if door.hp < max {
                door.hp = (door.hp + door.kind.repair()).min(max);
            }
        }
    }

    /// Advance one tick. A finished game does not advance.
    pub fn step(&mut self) {
        if self.outcome.is_some() {
            return;
        }
        self.tick += 1;
        self.script_state.health_flower = self.script_state.health_flower.saturating_sub(1);
        for door in &mut self.doors {
            door.retaliate = door.retaliate.saturating_sub(1);
        }
        if self.tick % DOOR_REPAIR_PERIOD_TICKS == 0 {
            self.repair_doors();
        }
        for trap in &mut self.traps {
            trap.cooldown = trap.cooldown.saturating_sub(1);
        }
        self.summon_cooldown = self.summon_cooldown.saturating_sub(1);
        self.run_script();

        self.income();
        self.free_imp();
        self.payday();
        self.rival_payday();
        self.run_rival_economy();
        self.run_rival_builders();
        self.run_rival_defences();
        self.run_rival_spells();
        self.run_portal();
        self.spawn_wave();
        self.run_hatcheries();
        self.run_workers();
        if self.tick % DREAD_PERIOD_TICKS == 0 {
            self.run_dread();
        }
        self.run_creatures();
        self.run_rivals();
        self.run_heroes();
        self.run_traps();
        self.run_boulders();
        self.run_prisoners();
        self.cleanup();
        self.check_outcome();
    }

    /// Claimed mana vault tiles, which feed the mana bar every income tick.
    fn claimed_mana_rate(&self) -> u32 {
        let keeper = self.keeper_id();
        let mut rate = 0;
        for y in 0..self.grid.height() {
            for x in 0..self.grid.width() {
                if self.grid.owner(x, y) != keeper {
                    continue;
                }
                rate += match self.grid.get(x, y) {
                    Some(Tile::ManaVault) => MANA_PER_VAULT_TILE,
                    Some(Tile::Floor) => MANA_PER_CLAIMED_PATH_TILE,
                    _ => 0,
                };
            }
        }
        rate
    }

    /// Total wages owed by the current army at the next payday.
    pub fn wages_due(&self) -> u32 {
        let keeper = self.keeper_id();
        self.creatures
            .iter()
            .filter(|creature| !creature.is_rival(keeper))
            .fold(0u32, |total, creature| {
                total.saturating_add(creature.kind.pay())
            })
    }

    /// Ticks until the next payday.
    pub fn payday_in(&self) -> u64 {
        self.payday_interval - self.tick % self.payday_interval
    }

    /// The configured full mana bar.
    pub fn mana_max(&self) -> u32 {
        self.mana_max
    }

    /// The configured payday interval in ticks.
    pub fn payday_interval(&self) -> u64 {
        self.payday_interval
    }

    /// Adopt the level's shipped economy: the mana ceiling and the payday
    /// period. Values that would make the game unplayable are ignored.
    pub fn configure(&mut self, mana_max: u32, payday_interval: u64) {
        if mana_max >= 10_000 {
            self.mana_max = mana_max;
            self.mana = self.mana.min(mana_max);
        }
        if payday_interval >= TICKS_PER_SECOND as u64 {
            self.payday_interval = payday_interval;
        }
        self.log(format!(
            "Level rules: {} mana and a payday every {} seconds.",
            self.mana_max,
            self.payday_interval / TICKS_PER_SECOND as u64
        ));
    }

    /// Set the spell target picker's cone, clamped to a full circle.
    ///
    /// The shipped global is [`SPELL_TARGET_CONE`]; a level's `Variables.kld`
    /// overrides variable 187, and two shipped maps set it to zero.
    /// Set the `Increase Gold` budget from variable 27.
    pub fn configure_special_gold(&mut self, gold: u32) {
        self.special_gold = gold;
    }

    pub fn configure_spell_cone(&mut self, cone: i32) {
        self.spell_cone = cone.clamp(0, 360);
    }

    /// Adopt the level's portal walk schedule: `PORTAL_WALK_BASE`
    /// (variable 3) and `PORTAL_WALK_INTERVAL` (the level cadence).
    ///
    /// Five shipped levels override the base (level 1's 18, `Secret1`'s
    /// 10000); no shipped file overrides the interval. A non-positive base
    /// or interval is ignored, keeping the shipped defaults.
    pub fn configure_portal_schedule(&mut self, base: i32, interval: i32) {
        if base > 0 {
            self.portal_walk_base = base as u32;
        }
        if interval > 0 {
            self.portal_walk_interval = interval as u32;
        }
    }

    /// Adopt the level's hatchery base: `HATCHERY_BASE` (variable 18),
    /// shipped as 16 and overridden by no shipped level. A non-positive
    /// base is ignored, keeping the shipped default.
    pub fn configure_hatchery_base(&mut self, base: i32) {
        if base > 0 {
            self.hatchery_base = base as u32;
        }
    }

    /// Adopt the level's chicken cap: `CHICKEN_CAP_PER_SIDE` (variable 86),
    /// shipped as 12 and overridden by no shipped level. A non-positive
    /// value is ignored, keeping the shipped default.
    pub fn configure_chicken_cap(&mut self, cap: i32) {
        if cap > 0 {
            self.chicken_cap = cap as u32;
        }
    }

    /// Adopt the level's training-room cap: `TRAINING_ROOM_MAX_EXPERIENCE_LEVEL`
    /// (variable 126), which the original stores in the byte the training tick
    /// `0x475f90` compares against `creature+0x402`. A value outside the level
    /// range is ignored.
    pub fn configure_training_cap(&mut self, max_level: u32) {
        if (1..=MAX_LEVEL).contains(&max_level) && max_level != self.training_max_level {
            self.training_max_level = max_level;
        }
    }

    /// Adopt the level's free-imp rule: how many imps the dungeon is kept at,
    /// and how often another one arrives while it is short.
    pub fn configure_imps(&mut self, minimum: u32, interval: u64) {
        if minimum >= 1 {
            self.imp_minimum = minimum;
        }
        if interval >= TICKS_PER_SECOND as u64 {
            self.free_imp_interval = interval;
        }
    }

    /// The original tops a dungeon up with imps while it has fewer than the
    /// shipped minimum, one every few seconds. This is what gives a Keeper
    /// whose level file places no worker a first imp.
    fn free_imp(&mut self) {
        if self.tick % self.free_imp_interval != 0 {
            return;
        }
        let keeper = self.keeper_id();
        let mut owners = vec![(keeper, self.heart_at)];
        for rival in &self.rivals {
            if !rival.alive() || rival.id == keeper {
                continue;
            }
            let at = rival_portal(&self.grid, rival.heart_at, rival.id)
                .unwrap_or(rival.heart_at);
            owners.push((rival.id, at));
        }
        // The shipped rule is per dungeon: a Keeper below the authored
        // minimum receives one worker per interval. The original applies it
        // to every player, so the human and each rival are topped up here.
        for (owner, at) in owners {
            let imps = self
                .creatures
                .iter()
                .filter(|creature| {
                    creature.kind == CreatureKind::Imp
                        && creature_side(creature, keeper) == owner
                })
                .count();
            if imps >= self.imp_minimum as usize {
                continue;
            }
            if owner == keeper {
                self.spawn_creature(CreatureKind::Imp, at);
                self.log("An imp answers the call for workers.");
                continue;
            }
            let id = self.next_id;
            self.next_id += 1;
            let at = self.free_spot(at);
            let mut creature = Creature::new(id, CreatureKind::Imp, at);
            creature.owner = owner;
            creature.curves = self.curves;
            creature.xp = self.curves.total_xp_for(1);
            creature.hp = creature.max_hp();
            self.creatures.push(creature);
        }
    }

    /// Pay the army, or let unpaid creatures lose heart and eventually leave.
    fn payday(&mut self) {
        if self.tick % self.payday_interval != 0 {
            return;
        }
        let due = self.wages_due();
        if due == 0 {
            return;
        }
        let keeper = self.keeper_id();
        // A creature that was given gold pays from its own purse first; that
        // is a treat's "paid in advance" (manual 7.6.2.3). Only the wage it
        // cannot cover comes out of the treasury, and only that creature is
        // unhappy when the treasury runs short.
        let mut owed = 0u32;
        let mut unpaid = Vec::new();
        for creature in &mut self.creatures {
            if creature.is_rival(keeper) {
                continue;
            }
            let wage = creature.kind.pay();
            if wage == 0 {
                continue;
            }
            let from_purse = creature.purse.min(wage);
            creature.purse -= from_purse;
            let rest = wage - from_purse;
            if rest == 0 {
                creature.morale = creature.morale.saturating_add(5).min(100);
            } else {
                owed += rest;
                unpaid.push(creature.id);
            }
        }
        if owed == 0 {
            self.log(format!(
                "Payday: {due} gold paid from the creatures' own purses."
            ));
            return;
        }
        if self.gold >= owed {
            self.gold -= owed;
            for creature in &mut self.creatures {
                if creature.kind.pay() > 0 && !creature.is_rival(keeper) {
                    creature.morale = creature.morale.saturating_add(5).min(100);
                }
            }
            self.log(format!("Payday: {owed} gold paid in wages."));
            return;
        }

        let mut leaving = Vec::new();
        let mut angry = Vec::new();
        for creature in &mut self.creatures {
            if unpaid.contains(&creature.id) && creature.job != Job::Leaving {
                let before = creature.morale;
                creature.morale = before.saturating_sub(25);
                if before > ANGRY_MORALE && creature.morale <= ANGRY_MORALE {
                    angry.push(creature.id);
                }
                if creature.morale == 0 {
                    // It walks to the portal instead of vanishing here; the
                    // departure itself blocks the draw.
                    creature.job = Job::Leaving;
                    leaving.push(creature.kind.name());
                }
            }
        }
        self.log(format!(
            "Payday: {owed} gold is owed and the treasury is short. Morale falls."
        ));
        for name in leaving {
            self.log(format!("A {name} gives up and heads for the portal."));
        }
        // Kind 11 `Angry` runs on the tree of each creature the shortfall
        // first pushed to the angry threshold.
        for id in angry {
            self.script_raise(script::Subject::Creature(id), 11);
        }
    }

    fn income(&mut self) {
        let keeper = self.keeper_id();
        // The original's per-creature tick at `0x476600` pays each creature's
        // `Creatures.kwd` `+0xF18` word (250) into its owner's mana, scaled by
        // level row 10 and capped at variable 235 (500) on each mana clock.
        // The claimed-tile rate below is a separate `Terrain.kwd` term and is
        // not folded into that cap. Rivals have no mana economy here, so only
        // the human Keeper's creatures pay. The converted-creature uplift is
        // variable 112 + 100 %, shipped as 0 %, so it changes nothing.
        if self.tick % TICKS_PER_SECOND as u64 == 0 {
            let paid: u32 = self
                .creatures
                .iter()
                .filter(|creature| !creature.is_rival(keeper))
                .fold(0u32, |total, creature| {
                    let share = MANA_PER_CREATURE
                        * creature.curves.mana_percent(creature.level())
                        / 100;
                    total.saturating_add(share)
                });
            self.mana = (self.mana + paid.min(MANA_INCOME_CAP)).min(self.mana_max);
        }
        // Every claimed tile pays its `Terrain.kwd` rate into
        // `ManaGainPerSecond`: a mana vault pays 100, claimed path 1, and every
        // other terrain — the treasury's included — pays nothing.
        if self.tick % TICKS_PER_SECOND as u64 == 0 {
            let tiles = self.claimed_mana_rate();
            if tiles > 0 {
                self.mana = (self.mana + tiles).min(self.mana_max);
            }
        }
        // The Casino room object has no flat yield. Its tick `FUN_004cc3a0`
        // moves settings-based gold for the gamblers standing in the room
        // through the mode switch, and the gambling job `FUN_00475ab0` wagers
        // from each creature's own purse, with the big-win selector in
        // `FUN_004ccb50` and the follow-up in `FUN_004ccd60`. Those
        // amounts are game settings 272..282, and this install ships no tweak
        // block (its `DK2.vol` is an empty placeholder), so the
        // one-gold-per-forty-ticks-per-tile below is the port's stand-in —
        // the printed manual's room income — and not the original rule.
        if self.tick % 40 == 0 {
            let casinos = self.room_count(RoomKind::Casino) as u32;
            self.gold = self.gold.saturating_add(casinos);
        }
        // The original banks each researching creature's own skill once a
        // second (`FUN_004b9080`): the rate is the definition field at
        // `+0x6bb`, filled from `Creatures.kwd` `+0xF08` and divided by the
        // level's cadence word (`+0x1182`, 4 in every shipped level) with a
        // floor of 1. The library tick at `0x475ce0` multiplies that by the
        // level's row 17 percentage (`grid + 0x201`, 125..700), so a level-10
        // researcher studies several times as fast. A library without a
        // researcher banks nothing.
        if self.tick % TICKS_PER_SECOND as u64 == 0 {
            // Every Keeper's researchers bank into their own library. The
            // human Keeper's queue is the realm's; a rival's is its own, so
            // the points are split by owner before they are banked.
            let mut points: u32 = 0;
            let mut rivals: BTreeMap<u8, u32> = BTreeMap::new();
            for creature in &self.creatures {
                if creature.job != Job::Research {
                    continue;
                }
                let rate = creature.kind.research_rate();
                let earned = rate * self.curves.research_percent(creature.level()) / 100;
                if creature.is_rival(keeper) {
                    *rivals.entry(creature.owner).or_insert(0) += earned;
                } else {
                    points += earned;
                }
            }
            if points > 0 {
                self.research = self.research.saturating_add(points);
                self.add_research_points(points);
            }
            for (owner, points) in rivals {
                if let Some(index) = self.rivals.iter().position(|rival| rival.id == owner) {
                    self.rival_add_research_points(index, points);
                }
            }
            // Each workshop worker banks its manufacturing rate (`+0xF0A`
            // over the cadence) scaled by level row 18, three times a second:
            // the tick's routine adds the points once every cadence tick, and
            // the shipped cadence is 4 against 12 ticks a second.
            let workshop: u32 = self
                .creatures
                .iter()
                .filter(|creature| creature.job == Job::Manufacture && !creature.is_rival(keeper))
                .map(|creature| {
                    let rate = creature.kind.manufacturing_rate();
                    rate * self.curves.manufacturing_percent(creature.level()) / 100
                        * (TICKS_PER_SECOND / 4)
                })
                .sum();
            if workshop > 0 {
                self.manufacturing = self.manufacturing.saturating_add(workshop);
            }
        }
        // Every health change goes through `FUN_004a98b0`, where a positive
        // delta heals and is clamped to the level's definition health. The
        // thing-message handler `FUN_00483da0` subtracts `definition+0x61a`
        // on its continuation at `0x483ff3`, which every accepted message
        // reaches, and on a shorter path at `0x483e9c` when the creature's
        // current room (`+0x3b8`) is kind 0xc, the Torture Chamber. The field
        // is filled from `Creatures.kwd` `+0xF16`, a percentage-shaped
        // 100..273 across the 44 shipped rows beside a 30..1600 damage column
        // and 500..8000 health, so its role is not settled and the port
        // applies nothing from it. Creature repair is not a lair effect: the
        // per-creature step `0x476600` runs its gate, emits six effect
        // elements with the parameter from variable 102 (-275), and heals
        // `min(missing health, ds:0x6dd97e)` without ever reading the
        // creature's room, so the shipped 33 arrives wherever the creature is
        // and a lair neither gates it nor scales it. Every creature object
        // carries the step, so rivals repair as well.
        if self.tick % CREATURE_REPAIR_INTERVAL_TICKS == 0 {
            for creature in &mut self.creatures {
                let max = creature.max_hp();
                if creature.hp < max {
                    creature.hp = (creature.hp + CREATURE_REPAIR_HEALTH).min(max);
                }
            }
        }
        if self.tick % 100 == 0 {
            let temples = self.room_count(RoomKind::Temple) as i32;
            if temples > 0 && self.heart_hp < self.heart_max {
                self.heart_hp = (self.heart_hp + temples).min(self.heart_max);
            }
            let hatcheries = self.room_count(RoomKind::Hatchery) as i32;
            let fed = 2 + hatcheries * 2;
            let mouths = self
                .creatures
                .iter()
                .filter(|creature| creature.kind != CreatureKind::Imp)
                .count() as i32;
            if mouths > fed {
                for creature in &mut self.creatures {
                    if creature.kind != CreatureKind::Imp && creature.hp > 1 {
                        creature.take_damage(1);
                    }
                }
                if self.tick % 500 == 0 {
                    self.log("Your creatures are starving. Build a hatchery.");
                }
            }
        }
        if self.tick % 600 == 0 && self.room_count(RoomKind::Temple) > 0 {
            if !self
                .creatures
                .iter()
                .any(|c| c.kind == CreatureKind::Skeleton)
            {
                self.spawn_creature(CreatureKind::Skeleton, self.heart_at);
                self.log("The temple raises a skeleton from the dust.");
            }
        }
    }

    /// A claimed portal draws creatures according to the rooms you have
    /// built.
    ///
    /// The original keeps one slot per player colour at
    /// `player_thing + 0xb57`. `+0xb5d` is a 1/4096 attraction scale that
    /// `0x4d1220` refreshes to ten; `+0xb65` is a portal word that `0x4d1c20`
    /// sets to ten. `FUN_004d1400` builds a weight per player from owned rooms
    /// and creatures, scales it by the attraction word, and divides by
    /// `max(1, +0xb65)`, zeroing the record outright when `+0xb65` is exactly
    /// ten; the draw's tail spends one unit from both words per pass. The
    /// The update `FUN_004d10a0` fires each player's walk at `last (+0x49)
    /// + (count (+0x4d)^2 + slot 3) * slot 19` and on every later tick: the
    /// due path at `0x4d10fd` runs `0x4d1400(1)` and restamps `+0x49` once
    /// the clock reaches the deadline, because `je 0x4d1114` tests the
    /// `sbb`/`inc` flag and skips only while the clock is early. A second
    /// block then fires only on exact equality to twelve ticks before the
    /// deadline (`now == last + (count^2 + base - 3) * interval`), calls
    /// `0x4d1400(0)` without the `0x4d1220` attraction refresh, and gates
    /// the spawn on `[room+0x19]+0x425 != 0` with virtual calls at
    /// vtable `+0x1d8`/`+0x388` that stay unrecovered. The flag in
    /// `0x4d1400` is that refresh gate: nonzero runs `0x4d1220` (each of
    /// the 44 slots' `+0xb5d` back to `0xa000`), zero skips it. Slots 3
    /// and 19 ship as 25 and 4 (variable 3, and the level cadence the loader
    /// copies into slot 19; file record 19 has no setter and ships nowhere).
    /// The port runs the reached-deadline schedule per portal room, on that
    /// room's own `+0x49` stamp and `+0x4d` admissions, and lets the draw
    /// that follows decide, as the original does after the stamp, leaving
    /// the twelve-tick-early exact-equality spawn unmodelled. A player
    /// is capped before the wheel: once its flagged creature count reaches
    /// `15 + 5 * (portals - 1)` (variables 73 and 177 at `0x6dd93c`) it gets
    /// no record and cannot be picked, while every extra portal raises the
    /// cap by five. A creature leaving through
    /// the portal is the writer that blocks it: `0x450d80` tests the room at
    /// the thing's tile, raises 63 and calls the effect `0x4510e0`, which
    /// runs `0x4d1c20` and puts `+0xb65` back to ten.
    ///
    /// The original skips two kinds of room before the schedule. One is a
    /// room whose `+0x1d` owner word equals `0x6dd5d0`. That is player slot
    /// 1's id: the level load caches `[local player thing+0x102d]` beside
    /// the local player's own `+0x4` (`0x5079d9`, `0x5079ec`), and player
    /// things sit `0x1029` bytes apart, so `+0x102d` is exactly the next
    /// record's `+0x4`. That is the level's hero side: the reset gives the
    /// slot the `Herowall_LevelDefault` party, and the spawns at `0x514cf0`
    /// and `0x4804b4` hand its id out as the owner of creatures no Keeper
    /// paid for. The dig step and Make Safe treat that ground as no
    /// player's, and the port has no such rooms. The other is a room whose
    /// owner thing has a nonzero `KilledByPlayerId` at `+0x132`
    /// (`0x4d10be..0x4d10ca`; see `0x4b3d31`/`0x6920e4`). The port's
    /// `outcome` stops the Keeper's walk and a rival's `alive()` stops its
    /// own, which is that gate.
    ///
    /// Decision: model the per-player weight and the departure block, not a
    /// permanent gate and not a bank of ten arrivals. The capacity the draw
    /// enforces is implemented: `0x4d2210(player_thing, 3)` counts the
    /// player's kind-3 (Portal) things, the allowance is `A + (N - 1) * B`
    /// from the two bytes at `0x6dd93c`, and variables 73 and 177 ship as 15
    /// and 5, so one portal supports fifteen creatures and every additional
    /// portal five more. The original counts things whose `+0x3e5` bit 2 is
    /// set; the port counts every non-rival creature. The departure block is
    /// modelled as a ten-tick hold after a creature that gave up reaches the
    /// portal; the per-player weight remains the port's own. A level with `CREATURE_POOL`
    /// rows supplies the roster itself, consumed in table order; the
    /// room-to-creature table remains for generated levels. `0x4ae430` only
    /// allocates the pooled thing.
    ///
    /// That pool is built once per level by `0x4ac580` (`0x4fe652`,
    /// `0x50782c`): 448 slots of 0x532 bytes, every slot linked into a free
    /// list at `+0x1c` by its own handle. `0x4ae460` pops one and `0x47f730`
    /// initialises owner and position, but neither writes the species byte
    /// `+0x12b`; the arrival keeps the type its slot was given before it was
    /// pooled. No draw or portal instruction chooses a creature type.
    fn run_portal(&mut self) {
        // A departure holds the draw for ten passes. `FUN_004d10a0` fires a
        // room's walk at `stamp + (admitted^2 + PORTAL_WALK_BASE) *
        // PORTAL_WALK_INTERVAL` and on every later tick: `cmp`/`sbb ecx,ecx`/
        // `inc ecx` (`0x4d10f2`) turns the compare into "now >= deadline",
        // and `je 0x4d1114` skips the charge only while that flag is clear,
        // i.e. while the tick is early. The deadline tick itself charges and
        // restamps `+0x49` (`0x4d1106`, `0x4d1111`). A due walk through a
        // closed gate still advances that room's schedule. The second half's
        // twelve-tick-early spawn needs `[0x749814] >= 3` (`0x4d11d5`); that
        // cell sits in zero-filled .data and nothing in the image writes it,
        // so the branch is dead and stays unmodelled; its `0x4d1400(0)` call
        // and `[room+0x19]+0x425` gate are recorded in the docs. A blocked
        // draw holds everything, departure included.
        if self.portal_block > 0 {
            self.portal_block -= 1;
            return;
        }
        let keeper = self.keeper_id();
        let rooms = keeper_portal_rooms(&self.grid, keeper);
        // A room that is gone takes its `+0x49`/`+0x4d` record with it.
        self.portal_walks.retain(|at, _| rooms.contains(at));
        for portal in rooms {
            let due = {
                let walk = self.portal_walks.entry(portal).or_default();
                let admitted = u64::from(walk.admitted);
                let wait = (admitted * admitted + u64::from(self.portal_walk_base))
                    * u64::from(self.portal_walk_interval)
                    * u64::from(TICKS_PER_ENGINE_TURN);
                if self.tick < walk.stamp + wait {
                    false
                } else {
                    walk.stamp = self.tick;
                    true
                }
            };
            if !due {
                continue;
            }
            if self.attempt_portal_draw(portal) {
                if let Some(walk) = self.portal_walks.get_mut(&portal) {
                    walk.admitted = walk.admitted.saturating_add(1);
                }
            }
        }
    }

    /// One due portal room's draw. Returns whether the room admitted a
    /// creature, which is what bumps its `+0x4d` count.
    fn attempt_portal_draw(&mut self, portal: (i32, i32)) -> bool {
        let keeper = self.keeper_id();
        let army = self
            .creatures
            .iter()
            .filter(|creature| !creature.is_rival(keeper))
            .count();
        // `FUN_004d1de0` creates the arriving creature only while the player's
        // `+0x76` bit 0x400 is set (`0x4d1deb`); action 37 (`Set Portal
        // Status`) is the switch. A scripted Generate Creature still works
        // through a closed portal because `FUN_004d1d30` forces the bit around
        // its own spawn.
        if !self.script_state.portal_status {
            return false;
        }
        let allowance = self.portal_allowance();
        if allowance == 0 || army >= allowance {
            return false;
        }

        // A level with `CREATURE_POOL` rows names the portal's roster itself;
        // the rows are the creatures a Keeper may attract and how many of
        // each. Consume them in table order. The original pre-creates the
        // slots and its free list pops the newest, so the exact order depends
        // on the slot-creation order, which is not recovered.
        let roster_kind = match self.portal_roster.as_mut() {
            Some(roster) if roster.is_empty() => return false,
            Some(roster) => Some(roster.remove(0)),
            None => None,
        };
        if let Some(kind) = roster_kind {
            self.summon_through_portal(kind, portal);
            return true;
        }

        let mut pool = vec![CreatureKind::Goblin, CreatureKind::Goblin];
        let has = |room, tiles| self.room_count(room) >= tiles;
        if has(RoomKind::TrainingRoom, 3) {
            pool.push(CreatureKind::Salamander);
        }
        if has(RoomKind::Library, 3) {
            pool.push(CreatureKind::Warlock);
        }
        if has(RoomKind::GuardRoom, 1) {
            pool.push(CreatureKind::DarkElf);
        }
        if has(RoomKind::Workshop, 3) {
            pool.push(CreatureKind::Troll);
        }
        if has(RoomKind::Prison, 1) {
            pool.push(CreatureKind::Skeleton);
        }
        if has(RoomKind::TortureChamber, 3) {
            pool.push(CreatureKind::Mistress);
        }
        if has(RoomKind::CombatPit, 3) {
            pool.push(CreatureKind::BlackKnight);
        }
        if has(RoomKind::Graveyard, 3) {
            pool.push(CreatureKind::Vampire);
        }
        if has(RoomKind::Temple, 9) {
            pool.push(CreatureKind::DarkAngel);
        }
        if has(RoomKind::Lair, 9) && has(RoomKind::Hatchery, 9) && has(RoomKind::Workshop, 3) {
            pool.push(CreatureKind::BileDemon);
        }

        // The realm's `AVAILABILITY` rows also name the creatures its portal
        // recruits, so a room alone is not enough. Level 1 grants the Goblin
        // alone, which is what its tutorial brings.
        pool.retain(|kind| self.available_creatures.contains(kind));
        if pool.is_empty() {
            return false;
        }

        let kind = pool[self.rng.range(0, pool.len() as i32 - 1) as usize];
        self.summon_through_portal(kind, portal);
        true
    }

    /// Place one arriving creature and record the arrival.
    fn summon_through_portal(&mut self, kind: CreatureKind, portal: (i32, i32)) {
        self.spawn_creature(kind, portal);
        self.portal_arrivals += 1;
        self.log(format!(
            "A {} emerges from the portal and joins your dungeon.",
            kind.name()
        ));
        self.event(GameEvent::Summon);
    }

    /// The creature capacity the player's portals support.
    ///
    /// `0x4d2210(player_thing, 3)` counts the player's kind-3 (Portal) things
    /// and the draw builds `A + (N - 1) * B` from the two bytes at
    /// `0x6dd93c`, written as variables 73 and 177 by `0x510d26` and
    /// `0x510d33`; both ship as 15 and 5. Each connected claimed-portal group
    /// is one portal here, so a lone portal supports fifteen creatures and
    /// each further portal raises the allowance by five.
    ///
    /// The original compares the allowance with the player's things that have
    /// bit 2 of `+0x3e5` set (`0x4d14ec`-`0x4d153d`). The core has no such
    /// flag and its `run_portal` compares every non-rival creature.
    ///
    /// A dungeon with no portal has no allowance to report, so this returns
    /// zero and the callers only enforce a ceiling above zero.
    pub fn portal_allowance(&self) -> usize {
        let portals = self
            .room_list()
            .iter()
            .filter(|(kind, _)| *kind == 3)
            .count();
        if portals == 0 {
            return 0;
        }
        15 + 5 * (portals - 1)
    }

    /// How many creatures the Keeper has, which is what the portal allowance
    /// is compared with.
    pub fn army_size(&self) -> usize {
        self.creatures
            .iter()
            .filter(|creature| !creature.is_rival(self.keeper_id()))
            .count()
    }

    /// Whether the realm's heroes are invading.
    ///
    /// The original releases each party from a map script; the port stands in
    /// for that by holding every placed hero at its post until the first wave
    /// is called, so a player has time to dig, build and summon before the
    /// garrison moves.
    pub fn heroes_on_the_march(&self) -> bool {
        self.waves_spawned > 0
    }

    /// Whether the hero at `index` is released to march yet.
    ///
    /// A retail map places its garrison as parties that its scripts release in
    /// sequence, and the port does not run those trees for movement, so the
    /// whole garrison used to set off at once — thirty-odd heroes against the
    /// handful a player can field by the first wave. This stands in for the
    /// scripts by releasing the placed heroes in equal slices, one slice per
    /// wave, in the order the realm lists them. A hero a wave spawns itself is
    /// behind the placed ones and always marches.
    pub fn hero_released(&self, index: usize) -> bool {
        if self.waves_spawned == 0 {
            return false;
        }
        let placed = self.placed_heroes as usize;
        if index >= placed {
            return true;
        }
        let total = self.waves_total.max(1) as usize;
        // The garrison is released on a squared curve, not a straight one: the
        // first waves bring a handful of the posted heroes and the last few
        // bring the rest. A straight split gave level 7 eight of its twenty-five
        // posted heroes on wave three, on top of the wave, against a Keeper
        // whose portal allowance at that point was a dozen creatures — the
        // realm was lost at wave three every run. This stands in for the map
        // scripts that decide a posted hero's moment.
        let wave = self.waves_spawned as usize;
        let released = (placed * wave * wave + total * total - 1) / (total * total);
        index < released.max(1)
    }

    /// Ticks between hero waves in this realm.
    ///
    /// The original's wave clock lives in each map's scripts rather than in a
    /// shared table, so this spacing is port policy: the early realms leave a
    /// player time to dig, build and summon before the first invasion, and the
    /// pace tightens as the campaign goes on.
    pub fn wave_interval(&self) -> u64 {
        WAVE_INTERVAL.saturating_sub(self.level as u64 * 50).max(700)
    }

    fn spawn_wave(&mut self) {
        // A Keeper with an empty purse has to mine seams before they can put
        // up a treasury, a lair or a hatchery. Level 7 authors no starting
        // gold at all, and its first wave used to arrive at tick 1150 with the
        // first seam still half open. A realm like that gets the opening quiet
        // the original's map scripts would have given it, capped so a Keeper
        // who banks nothing is not safe for ever.
        if self.waves_spawned == 0 && self.tick < FIRST_WAVE_GRACE {
            return;
        }
        if self.tick % self.wave_interval() != 0 || self.waves_spawned >= self.waves_total {
            return;
        }
        self.waves_spawned += 1;
        let wave = self.waves_spawned;
        let boss_wave = wave == self.waves_total;
        // The guardian is the climax, not another full invasion on top of one.
        let count = if boss_wave {
            wave_size(self.level, wave, self.difficulty).min(4)
        } else {
            wave_size(self.level, wave, self.difficulty)
        };
        let roster = wave_roster(self.level, wave, self.waves_total);
        let kinds = composition(self.level, wave, count, self.waves_total, &mut self.rng);

        for (index, mut kind) in kinds.into_iter().enumerate() {
            let id = self.next_id;
            self.next_id += 1;
            let at = self.free_spot(self.gate_at);
            let boss = boss_wave && index == 0;
            if boss {
                kind = HeroKind::BlackKnight;
            }
            let hp_scale = 100 + self.level as i32 * 2 + wave as i32 * 2;
            let damage_scale = 100 + self.level as i32 + wave as i32 * 2;
            let mut hp = (kind.base_hp() * GENERATED_HERO_HP_PERCENT / 100 * hp_scale / 100
                * self.difficulty.hero_hp_percent()
                / 100)
                .max(1);
            let mut damage = (kind.damage() * GENERATED_HERO_DAMAGE_PERCENT / 100 * damage_scale
                / 100
                * self.difficulty.hero_damage_percent()
                / 100)
                .max(1);
            if boss {
                hp = (hp * 5).max(600);
                damage = (damage * 3 / 2).max(16);
            }
            self.heroes.push(Hero {
            level: 1,
                id,
                kind,
                at,
                hp,
                max_hp: hp,
                boss,
                damage,
                bounty: kind.bounty() + wave * 2,
                cooldown: 0,
                move_cooldown: 0,
                enraged: 0,
                poison: 0,
                frozen: 0,
                fear: 0,
                panic: 0,
                slow: 0,
                sleep: 0,
            });
        }

        self.log(format!(
            "Wave {wave} of {}: {count} heroes ({roster})!",
            self.waves_total
        ));
        if boss_wave {
            self.log(format!(
                "{} guards the Portal Gem. Horny waits above.",
                self.boss_name()
            ));
        }
    }

    /// The human Keeper's `Players.kld` id, written as the owner of every
    /// slab it claims or builds.
    ///
    /// The level's script carries the id `Players.kld` gives its human; a
    /// world with no script is the campaign's, whose human is player 3.
    pub fn keeper_id(&self) -> u8 {
        self.script
            .as_ref()
            .map(|script| script.human_player)
            .filter(|id| *id != 0)
            .unwrap_or(3)
    }

    /// Add mined gold to the Keeper that owns the work.
    fn credit_gold(&mut self, side: u8, amount: u32) {
        if side == self.keeper_id() {
            self.gold = self.gold.saturating_add(amount);
        } else if let Some(rival) = self.rivals.iter_mut().find(|rival| rival.id == side) {
            rival.gold = rival.gold.saturating_add(amount);
        }
    }

    /// Imps dig ordered tiles, then claim dirt into floor.
    /// Remove one of `side`'s chickens from `at`, reporting whether a bird
    /// was there to eat. Meals only pay out over a real bird: with none
    /// laid the eater holds its place and stays hungry. An unclaimed tile
    /// (`owner` 0) is the human Keeper's, the way the library seats read
    /// it, so its birds feed `keeper`'s creatures.
    fn take_chicken(&mut self, keeper: u8, side: u8, at: (i32, i32)) -> bool {
        if let Some(index) = self.chickens.iter().position(|bird| {
            (bird.owner == side || bird.owner == 0 && side == keeper) && bird.at == at
        }) {
            self.chickens.remove(index);
            true
        } else {
            false
        }
    }

    /// The nearest tile holding one of `side`'s chickens on that Keeper's
    /// own hatchery: a hungry creature walks to the bird, not the building.
    fn nearest_supper(
        &self,
        grid: &Grid,
        keeper: u8,
        side: u8,
        from: (i32, i32),
    ) -> Option<(i32, i32)> {
        self.chickens
            .iter()
            .filter(|bird| {
                let claimed = grid.owner(bird.at.0, bird.at.1);
                let mine = bird.owner == side || (bird.owner == 0 && side == keeper);
                let home = claimed == side || (claimed == 0 && side == keeper);
                mine && home && grid.get(bird.at.0, bird.at.1) == Some(Tile::Hatchery)
            })
            .map(|bird| {
                (
                    bird.at,
                    (bird.at.0 - from.0).abs() + (bird.at.1 - from.1).abs(),
                )
            })
            .min_by_key(|(_, distance)| *distance)
            .map(|(at, _)| at)
    }

    /// Lay chickens on the shipped hatchery schedule and wander the laid ones.
    ///
    /// Each Keeper's hatcheries share one clock (the port's per-side
    /// `+0x49`, with unclaimed tiles reading as the human Keeper the way
    /// the feeding path reads them): when the level clock reaches `last +
    /// hatchery_generation_ticks(tiles, base)` a bird is laid on one of
    /// that side's hatchery tiles and the clock restamps. The original
    /// keeps a clock per room and gates laying twice: `[player + 0x1c1] <
    /// 0x6dd953` at `0x4d3726` (variable 86, shipped 12) and the room's
    /// `+0xe` against the counted coops at `0x4d373f`. The `+0x1c1` byte is
    /// written by `0x4d3470` only around type-`0x9` things (`0x4b6527` and
    /// the two removers call it only when `0x493fa0`/`0x493fc0` accept the
    /// thing for `thing+0x12b == 0x9`), and `0x493fa0` stores the pushed
    /// argument at `+0x149` on those things, so the gated set is the live
    /// type-9 things, not chickens (which are type `0x2f`). The port's
    /// cap is live birds per side stopping at the smaller of twice the
    /// side's hatchery tiles (the room's own "feeds 2 creatures per tile"
    /// blurb) and the shipped per-side 12. The second gate keeps only
    /// coop-patterned tiles: `0x4d3755..0x4d377c` counts the type-`0x23`
    /// things (`Objects.kwd` 35, `Chicken Coop`) already on the room's
    /// tiles, and `0x4d37b7..0x4d37e6` picks the `(rand % count) + 1`-th
    /// one as the new bird's pattern. The original picks the landing tile uniformly over its
    /// unblocked candidates (`0x4d3480`: Numerical Recipes LCG
    /// `seed = seed * 0x19660d + 0x3c6ef35f`, `ror 0xd`, index
    /// `(rand % count) + 1`); the port's generator differs (xorshift) but
    /// the uniform-over-free-tiles structure matches.
    /// Laid birds step onto an adjacent tile of the same side's hatchery
    /// every eight ticks, offset by id so the flock desynchronises.
    fn run_hatcheries(&mut self) {
        let keeper = self.keeper_id();
        let side_of = |owner: u8| -> u8 {
            if owner == 0 { keeper } else { owner }
        };
        let mut rooms: Vec<(u8, Vec<(i32, i32)>)> = Vec::new();
        for y in 0..self.grid.height() {
            for x in 0..self.grid.width() {
                if self.grid.get(x, y) != Some(Tile::Hatchery) {
                    continue;
                }
                let side = side_of(self.grid.owner(x, y));
                match rooms.iter_mut().find(|(known, _)| *known == side) {
                    Some(entry) => entry.1.push((x, y)),
                    None => rooms.push((side, vec![(x, y)])),
                }
            }
        }
        for (side, tiles) in rooms {
            let wait = hatchery_generation_ticks(tiles.len() as u32, self.hatchery_base);
            let last = self.hatchery_last.get(&side).copied().unwrap_or(0);
            let live = self
                .chickens
                .iter()
                .filter(|bird| side_of(bird.owner) == side)
                .count();
            let cap = (2 * tiles.len() as u32).min(self.chicken_cap.max(1)) as usize;
            if wait > 0 && self.tick >= last + wait && live < cap {
                // Uniform pick over the unblocked candidates, the way
                // `0x4d3480` indexes its `0x44c330(0x4e)`-clear tiles
                // (`0x4e` is `Objects.kwd` 78, `Hatchery Pillar`) with
                // `(rand % count) + 1`. The second tier is the port's own
                // fallback: tiles busy only with a laid bird still take one.
                let clear: Vec<(i32, i32)> = tiles
                    .iter()
                    .copied()
                    .filter(|at| {
                        !self.creatures.iter().any(|c| c.at == *at)
                            && !self.heroes.iter().any(|h| h.at == *at)
                            && !self.chickens.iter().any(|bird| bird.at == *at)
                    })
                    .collect();
                let crowded: Vec<(i32, i32)> = tiles
                    .iter()
                    .copied()
                    .filter(|at| {
                        !self.creatures.iter().any(|c| c.at == *at)
                            && !self.heroes.iter().any(|h| h.at == *at)
                    })
                    .collect();
                let pool = if clear.is_empty() { &crowded } else { &clear };
                let at = if pool.is_empty() {
                    tiles[0]
                } else {
                    pool[self.rng.range(0, pool.len() as i32 - 1) as usize]
                };
                let id = self.next_id;
                self.next_id += 1;
                self.chickens.push(Chicken { id, owner: side, at });
                self.hatchery_last.insert(side, self.tick);
            }
        }
        let tick = self.tick;
        let wandering: Vec<usize> = self
            .chickens
            .iter()
            .enumerate()
            .filter(|(_, bird)| (tick + bird.id as u64) % 8 == 0)
            .map(|(index, _)| index)
            .collect();
        for index in wandering {
            let direction = self.rng.range(0, 3);
            let (dx, dy) = [(1, 0), (-1, 0), (0, 1), (0, -1)][direction as usize];
            let bird = self.chickens[index];
            let at = (bird.at.0 + dx, bird.at.1 + dy);
            if self.grid.get(at.0, at.1) == Some(Tile::Hatchery)
                && side_of(self.grid.owner(at.0, at.1)) == side_of(bird.owner)
            {
                self.chickens[index].at = at;
            }
        }
    }

    fn run_workers(&mut self) {
        let mut creatures = std::mem::take(&mut self.creatures);
        let mut grid = std::mem::take(&mut self.grid);
        let mut piles = std::mem::take(&mut self.gold_piles);
        let mut crates = std::mem::take(&mut self.crates);
        let keeper = self.keeper_id();
        // Tiles an imp claims this tick. Kind 10 `Claimed` is raised on the
        // claiming creature's own tree (`0x4855e9`) once the grid is whole.
        let mut claimed = Vec::new();

        for creature in creatures.iter_mut() {
            if creature.kind != CreatureKind::Imp {
                continue;
            }
            let side = creature_side(creature, keeper);
            let human = side == keeper;
            // `run_creatures` ticks every creature's `move_cooldown` once per
            // step; ticking it here as well would halve the shipped turn.

            // An imp standing on loose gold carries it straight to the
            // treasury, the way it banks the gold it digs out.
            if let Some(index) = piles.iter().position(|pile| pile.at == creature.at) {
                let pile = piles.remove(index);
                self.credit_gold(side, pile.amount);
                if human {
                    self.event(GameEvent::Mined);
                    self.log(format!(
                        "Imps collect {} gold at ({}, {}).",
                        pile.amount, pile.at.0, pile.at.1
                    ));
                }
                creature.move_cooldown = CREATURE_MOVE_COOLDOWN;
                continue;
            }
            // A crate is hauled to the workshop the same way: standing on it
            // takes it in, where it waits as a free placement. The spare
            // bank belongs to the human Keeper, so rivals leave crates be.
            if let Some(index) = crates.iter().position(|loose| human && loose.at == creature.at) {
                let hauled = crates.remove(index);
                self.spares.push(hauled.contents);
                self.event(GameEvent::Build);
                self.log(format!(
                    "Imps haul a crate of {} into the workshop.",
                    hauled.contents.name()
                ));
                creature.move_cooldown = CREATURE_MOVE_COOLDOWN;
                continue;
            }

            if human {
                if let Some(target) = self.dig_orders.first().copied() {
                    // An ordered dig keeps the walking turn as well: one swing
                    // per `CREATURE_MOVE_COOLDOWN` ticks, the rate a travelling
                    // imp works at under `burrow_step`, rather than a hit on
                    // every tick.
                    if creature.move_cooldown > 0 {
                        continue;
                    }
                    if creature.at == target {
                    match grid.get(target.0, target.1) {
                        // Digging wears the wall down by the imp's own
                        // shipped damage each work turn; the tile only opens once
                        // its word at map-tile `+6` reaches zero. That is the
                        // port's work rate (`+0x69a`), documented in PORTING:
                        // the executable's own per-hit wall amount is still
                        // open. Gold and gems are only paid on collapse, as
                        // before.
                        Some(tile @ (Tile::Rock | Tile::Gold | Tile::Gems)) => {
                            let damage = dig_work(creature);
                            let collapsed = grid
                                .weaken_wall(target.0, target.1, damage)
                                .unwrap_or(true);
                            // A swing that only wears the wall down still
                            // spends the turn: the cooldown has to be paid
                            // before this early exit, or the imp would hit
                            // again on the next tick.
                            if !collapsed {
                                creature.move_cooldown = CREATURE_MOVE_COOLDOWN;
                                continue;
                            }
                            // The row's own collapse byte decides what is left
                            // behind: a reinforced wall leaves Rock, so the
                            // order stays queued for the next layer. Only a
                            // tile that opens into ground can be a breach, and
                            // the check has to run before the wall turns.
                            let open = terrain_collapse(grid.terrain_code(target.0, target.1))
                                .unwrap_or(Tile::Dirt);
                            let breach = open != Tile::Rock
                                && borders_other_player(&grid, target, keeper);
                            grid.set(target.0, target.1, open);
                            if open == Tile::Rock {
                                grid.set_terrain_code(target.0, target.1, 2);
                            } else {
                                clear_dig_order(&mut self.dig_orders, target);
                            }
                            if breach {
                                self.script_state.walls_breached =
                                    self.script_state.walls_breached.saturating_add(1);
                            }
                            match tile {
                                Tile::Gold => {
                                    self.gold = self.gold.saturating_add(GOLD_PER_TILE);
                                    self.gold_mined =
                                        self.gold_mined.saturating_add(GOLD_PER_TILE);
                                    self.score = self.score.saturating_add(GOLD_PER_TILE / 10);
                                    self.event(GameEvent::Mined);
                                    self.log(format!(
                                        "Imps mine gold at ({}, {}) for {} gold.",
                                        target.0, target.1, GOLD_PER_TILE
                                    ));
                                }
                                Tile::Gems => {
                                    self.gold = self.gold.saturating_add(GEMS_PER_TILE);
                                    self.gold_mined =
                                        self.gold_mined.saturating_add(GEMS_PER_TILE);
                                    self.score = self.score.saturating_add(GEMS_PER_TILE / 10);
                                    self.event(GameEvent::Mined);
                                    self.log(format!(
                                        "Imps cut gems at ({}, {}) for {} gold.",
                                        target.0, target.1, GEMS_PER_TILE
                                    ));
                                }
                                _ => {
                                    self.log(format!("Imps clear ({}, {}).", target.0, target.1));
                                    self.event(GameEvent::Mined);
                                }
                            }
                        }
                        Some(Tile::Portal) => {
                            grid.set(target.0, target.1, Tile::ClaimedPortal);
                            grid.set_owner(target.0, target.1, keeper);
                            clear_dig_order(&mut self.dig_orders, target);
                            claimed.push(creature.id);
                            self.log("An imp claims a portal. Creatures may now answer your call.");
                            self.event(GameEvent::Build);
                        }
                        _ => {
                            clear_dig_order(&mut self.dig_orders, target);
                        }
                    }
                    } else {
                        let damage = dig_work(creature);
                        let (at, breached) =
                            burrow_step(&mut grid, creature.at, target, side, damage);
                        creature.at = at;
                        if breached {
                            self.script_state.walls_breached =
                                self.script_state.walls_breached.saturating_add(1);
                        }
                    }
                    creature.move_cooldown = CREATURE_MOVE_COOLDOWN;
                    continue;
                }
            }

            // A rival's imps work the ground around their own heart. The
            // original gives every player the same worker rules; the port's
            // rival policy simply mines the nearest shipped gold or gem seam
            // and claims dirt inside a bounded home radius, so it cannot
            // tunnel across the map into the human's dungeon.
            if !human {
                let center = self
                    .rivals
                    .iter()
                    .find(|rival| rival.id == side)
                    .map(|rival| rival.heart_at)
                    .unwrap_or(creature.at);
                match grid.get(creature.at.0, creature.at.1) {
                    Some(Tile::Portal) => {
                        grid.set(creature.at.0, creature.at.1, Tile::ClaimedPortal);
                        grid.set_owner(creature.at.0, creature.at.1, side);
                        claimed.push(creature.id);
                        creature.move_cooldown = CREATURE_MOVE_COOLDOWN;
                        continue;
                    }
                    Some(Tile::Dirt) => {
                        grid.set(creature.at.0, creature.at.1, Tile::Floor);
                        grid.set_owner(creature.at.0, creature.at.1, side);
                        claimed.push(creature.id);
                        continue;
                    }
                    Some(Tile::ManaVault) if grid.owner(creature.at.0, creature.at.1) == 0 => {
                        grid.set_owner(creature.at.0, creature.at.1, side);
                        claimed.push(creature.id);
                        continue;
                    }
                    _ => {}
                }
                let radius = 14;
                let mut best_resource: Option<(i32, (i32, i32), Tile)> = None;
                let mut best_dirt: Option<(i32, (i32, i32), Tile)> = None;
                for y in (center.1 - radius).max(0)..=(center.1 + radius).min(grid.height() - 1) {
                    for x in (center.0 - radius).max(0)..=(center.0 + radius).min(grid.width() - 1) {
                        let Some(tile) = grid.get(x, y) else { continue };
                        if !matches!(tile, Tile::Gold | Tile::Gems | Tile::Dirt) {
                            continue;
                        }
                        let distance = (x - creature.at.0).abs() + (y - creature.at.1).abs();
                        let slot = if matches!(tile, Tile::Gold | Tile::Gems) {
                            &mut best_resource
                        } else {
                            &mut best_dirt
                        };
                        if slot.map(|(nearest, _, _)| distance < nearest).unwrap_or(true) {
                            *slot = Some((distance, (x, y), tile));
                        }
                    }
                }
                if let Some((_, target, tile)) = best_resource.or(best_dirt) {
                    if creature.at == target {
                        match tile {
                            Tile::Gold => {
                                grid.set(target.0, target.1, Tile::Dirt);
                                self.credit_gold(side, GOLD_PER_TILE);
                            }
                            Tile::Gems => {
                                grid.set(target.0, target.1, Tile::Dirt);
                                self.credit_gold(side, GEMS_PER_TILE);
                            }
                            Tile::Dirt => {
                                grid.set(target.0, target.1, Tile::Floor);
                                grid.set_owner(target.0, target.1, side);
                            }
                            _ => {}
                        }
                        creature.move_cooldown = CREATURE_MOVE_COOLDOWN;
                    } else if creature.move_cooldown == 0 {
                        let damage = dig_work(creature);
                        let (at, breached) =
                            burrow_step(&mut grid, creature.at, target, side, damage);
                        creature.at = at;
                        if breached {
                            self.script_state.walls_breached =
                                self.script_state.walls_breached.saturating_add(1);
                        }
                        creature.move_cooldown = CREATURE_MOVE_COOLDOWN;
                    }
                }
                continue;
            }

            // With nothing to dig, imps haul the nearest loose gold or crate
            // home.
            let distance =
                |at: (i32, i32)| (at.0 - creature.at.0).abs() + (at.1 - creature.at.1).abs();
            let nearest_pile = piles
                .iter()
                .map(|pile| pile.at)
                .min_by_key(|at| distance(*at));
            let nearest_crate = crates
                .iter()
                .map(|loose| loose.at)
                .min_by_key(|at| distance(*at));
            let haul = match (nearest_pile, nearest_crate) {
                (Some(pile), Some(loose)) => Some(if distance(loose) < distance(pile) {
                    loose
                } else {
                    pile
                }),
                (pile, loose) => pile.or(loose),
            };
            if let Some(target) = haul {
                if creature.move_cooldown == 0 {
                    let damage = dig_work(creature);
                    let (at, breached) = burrow_step(&mut grid, creature.at, target, side, damage);
                    creature.at = at;
                    if breached {
                        self.script_state.walls_breached =
                            self.script_state.walls_breached.saturating_add(1);
                    }
                    creature.move_cooldown = CREATURE_MOVE_COOLDOWN;
                }
                continue;
            }

            if grid.get(creature.at.0, creature.at.1) == Some(Tile::Portal) {
                grid.set(creature.at.0, creature.at.1, Tile::ClaimedPortal);
                grid.set_owner(creature.at.0, creature.at.1, keeper);
                claimed.push(creature.id);
                self.log("An imp claims a portal. Creatures may now answer your call.");
                self.event(GameEvent::Build);
                continue;
            }
            if grid.get(creature.at.0, creature.at.1) == Some(Tile::Dirt) {
                grid.set(creature.at.0, creature.at.1, Tile::Floor);
                grid.set_owner(creature.at.0, creature.at.1, keeper);
                claimed.push(creature.id);
                continue;
            }
            // A reservoir is claimed by the first Keeper whose imp reaches it
            // (manual 10.1.1.3); the tile itself stays unbuildable.
            if grid.get(creature.at.0, creature.at.1) == Some(Tile::ManaVault)
                && grid.owner(creature.at.0, creature.at.1) == 0
            {
                grid.set_owner(creature.at.0, creature.at.1, keeper);
                claimed.push(creature.id);
                self.log("An imp claims a mana vault.");
                self.event(GameEvent::Build);
                continue;
            }
            if let Some(dirt) = grid.find_nearest(creature.at, Tile::Dirt) {
                if creature.move_cooldown == 0 {
                    let damage = dig_work(creature);
                    let (at, breached) = burrow_step(&mut grid, creature.at, dirt, side, damage);
                    creature.at = at;
                    if breached {
                        self.script_state.walls_breached =
                            self.script_state.walls_breached.saturating_add(1);
                    }
                    creature.move_cooldown = CREATURE_MOVE_COOLDOWN;
                }
            }
        }

        self.grid = grid;
        self.creatures = creatures;
        self.gold_piles = piles;
        self.crates = crates;
        // Kind 10 runs once per claiming creature, now that its tree can see
        // the finished grid and the creature is back in the world.
        for id in claimed {
            self.script_raise(script::Subject::Creature(id), 10);
        }
    }

    /// Walk the caster's shipped spell rows and issue the last one its level
    /// has opened, aimed the way the engine's picker `0x509080` aims.
    ///
    /// The picker itself is independent of the creature's combat target: it
    /// scores every eligible thing in front of the caster's facing, so a
    /// creature can cast whether or not a hero is in sight. Its beneficial
    /// arm inverts the friend/foe test and walks the caster's own side; its
    /// hostile arm keeps heroes and enemy Keeper creatures alike.
    /// Add `target` to `attacker`'s combat list unless it is already there.
    ///
    /// Mirrors `0x459d10`: the first empty slot takes the pair, and a full
    /// list drops the new opponent. The port fills a list as it engages, not
    /// from the original's unrecovered scorer.
    fn link_combat(&mut self, attacker: u32, target: CombatTarget) {
        let links = self.combat_links.entry(attacker).or_insert([None; COMBAT_LINK_SLOTS]);
        if links.contains(&Some(target)) {
            return;
        }
        if let Some(slot) = links.iter_mut().find(|slot| slot.is_none()) {
            *slot = Some(target);
        }
    }

    fn cast_creature_spell(
        &self,
        creature: &mut Creature,
        allies: &[(u32, u8, (i32, i32), i32, i32)],
        grid: &Grid,
        keeper: u8,
    ) {
        if creature.spell_cooldown != 0 {
            return;
        }
        let level = creature.level();
        let chosen = creature
            .kind
            .spell_slots()
            .iter()
            .rev()
            .find(|slot| u32::from(slot.level) <= level)
            .copied();
        let Some(slot) = chosen else {
            return;
        };
        let spell = slot.spell;
        // The picker `0x509080` builds its cone from the facing `[+0x338]`
        // hands the spell routine and keeps the thing most nearly straight
        // ahead, gated by the sibling lists' squared distances. The port
        // reads the facing the creature last turned to.
        let facing = creature.facing;
        let aim = if spell.heals() {
            // Beneficial: bit 2 of the spell record's `+0x27` inverts
            // `FUN_004b58c0`'s friend/foe answer, so the picker walks the
            // caster's own side. A heal is the shot's impact, not an effect
            // applied at issue: the slot runs as action 16 like any other
            // cast.
            pick_along_facing(
                self.spell_cone,
                creature.at,
                facing,
                allies
                    .iter()
                    .filter(|ally| ally.1 == creature.owner && ally.3 > 0)
                    .filter(|ally| {
                        squared_distance(creature.at, ally.2) < SPELL_TARGET_NEAR_SQUARED
                            && line_is_clear(grid, creature.at, ally.2)
                    })
                    .map(|ally| (ally.0, ally.2)),
            )
            .map(CastTarget::Creature)
        } else {
            // Hostile: the picker's friend/foe test keeps everything not on
            // the caster's side, so a rival Keeper's creatures are candidates
            // beside the heroes (`0x509080`).
            let caster_side = creature_side(creature, keeper);
            let heroes = self.heroes.iter().filter(|hero| {
                hero.hp > 0
                    && squared_distance(creature.at, hero.at) < SPELL_TARGET_RANGE_SQUARED
                    && line_is_clear(grid, creature.at, hero.at)
            });
            let enemies = allies.iter().filter(|ally| {
                let side = if ally.1 == 0 { keeper } else { ally.1 };
                ally.0 != creature.id
                    && ally.3 > 0
                    && !self.script_state.allied(caster_side, side)
                    && squared_distance(creature.at, ally.2) < SPELL_TARGET_RANGE_SQUARED
                    && line_is_clear(grid, creature.at, ally.2)
            });
            pick_along_facing_with(
                self.spell_cone,
                creature.at,
                facing,
                heroes
                    .map(|hero| (hero.id, hero.at, CastTarget::Hero(hero.id)))
                    .chain(
                        enemies.map(|ally| {
                            (ally.0, ally.2, CastTarget::EnemyCreature(ally.0))
                        }),
                    ),
            )
            .map(|(_, target)| target)
        };
        // A picker that finds nothing starts no action (`0x508e0c`), so the
        // slot is not spent: only an issued cast takes the slot's 12.12
        // cooldown.
        if let Some(aim) = aim {
            creature.casting = Some(Cast {
                spell,
                target: aim,
            });
            creature.spell_cooldown = slot.cooldown_ticks();
        }
    }

    /// Advance a creature's own clocks and release a cast whose slot wait has
    /// run out. Returns true when the creature must skip the rest of its
    /// update (stunned, frozen, or kneeling at a temple).
    ///
    /// Every creature runs this once, rival Keeper's included, before either
    /// creature pass: the original keeps the cooldown, stun and freeze clocks
    /// on the thing itself, so one tick moves one tick for all of them.
    fn tick_creature_clock(
        &mut self,
        creature: &mut Creature,
        allies: &[(u32, u8, (i32, i32), i32, i32)],
        pending_heals: &mut Vec<(u32, i32)>,
        pending_spell_hits: &mut Vec<(u32, u32, CreatureSpell)>,
    ) -> bool {
        if creature.cooldown > 0 {
            creature.cooldown -= 1;
        }
        if creature.spell_cooldown > 0 {
            creature.spell_cooldown -= 1;
        }
        if creature.move_cooldown > 0 {
            creature.move_cooldown -= 1;
        }
        if creature.slow > 0 {
            creature.slow -= 1;
            // Quarter pace: the shipped Slow clamps the target to a quarter of
            // its base speed, so its movement clock only advances one tick in
            // four.
            let elapsed = SLOW_DURATION - creature.slow;
            if creature.move_cooldown > 0 && elapsed % SLOW_TICKS_PER_STEP != 0 {
                creature.move_cooldown += 1;
            }
        }
        if creature.stun > 0 {
            creature.stun -= 1;
            return true;
        }
        if creature.frozen > 0 {
            creature.frozen -= 1;
            return true;
        }
        // A creature offered to the temple kneels there until the recipe
        // completes or the player lifts it back out.
        if creature.sacrificing {
            return true;
        }
        // A cast already issued releases its shot when the slot's own cooldown
        // runs out, counted from the tick it was issued. The engine's action
        // 16 waits `now > creature+0x3a4 + row[+2]` before it spawns anything
        // (`0x490550`), and a target that has gone ends the action with no
        // shot.
        if creature.spell_cooldown == 0 {
            if let Some(cast) = creature.casting.take() {
                match cast.target {
                    CastTarget::Hero(id) => {
                        if let Some(hero) = self
                            .heroes
                            .iter_mut()
                            .find(|hero| hero.id == id && hero.hp > 0)
                        {
                            if cast.spell.freezes() {
                                hero.frozen = cast.spell.freeze_ticks();
                            } else if cast.spell.sleeps() {
                                hero.sleep = SLEEP_DURATION;
                            } else if cast.spell.slows() {
                                // The speed handler refuses while
                                // `SpeedChangeTimer` is nonzero, so a cast
                                // landing on a target that is still slowed does
                                // nothing.
                                if hero.slow == 0 {
                                    hero.slow = SLOW_DURATION;
                                }
                            } else if cast.spell.drains() {
                                // Slot 35 moves `Data1` percent of the caster's
                                // level-scaled health out of the target and
                                // back into the caster, clamped to what the
                                // target still has.
                                let max = creature.max_hp();
                                let moved = (max * cast.spell.drain_percent() / 100)
                                    .min(hero.hp)
                                    .max(0);
                                hero.hp -= moved;
                                creature.hp = (creature.hp + moved).min(max);
                                if hero.hp <= 0 {
                                    creature.kills += 1;
                                    creature.add_xp(COMBAT_XP);
                                }
                            } else {
                                hero.hp -= cast.spell.damage();
                                if hero.hp <= 0 {
                                    creature.kills += 1;
                                    creature.add_xp(COMBAT_XP);
                                }
                            }
                        }
                    }
                    CastTarget::Creature(id) => {
                        if allies
                            .iter()
                            .any(|ally| ally.0 == id && ally.3 > 0)
                        {
                            // The impact mends by the spell's own power (1000
                            // for `Warlock Heal Creature`), not to full.
                            pending_heals.push((id, cast.spell.heal_amount()));
                        }
                    }
                    CastTarget::EnemyCreature(id) => {
                        pending_spell_hits.push((id, creature.id, cast.spell));
                    }
                }
            }
        }
        false
    }

    /// Sample every creature's and hero's dread and update its panic
    /// counter.
    ///
    /// The counters are the recovered ones: `FUN_0045df40` clamps `+0x51b`
    /// (0 above 5, 3 above 3), resets it to zero when the sampled dread does
    /// not exceed the level-scaled fear threshold, increments it when it does,
    /// and forces 3 for a creature whose shipped group-fear byte is zero when
    /// another side's thing is beside it. A creature at 3 flees for home, the
    /// same branch a fear trap uses.
    ///
    /// Heroes are the same creature things in the original and carry the same
    /// `+0x51b`; they sample the Keeper and neutral creatures around them.
    ///
    /// What is *not* recovered is the ring the original broadcasts along; the
    /// port stands in with the nearest hostile things inside [`DREAD_RADIUS`]
    /// and takes the scariest threat. That keeps the shipped threat, fear and
    /// level curves as the only magnitudes while leaving the sampling radius
    /// explicitly port policy.
    fn run_dread(&mut self) {
        let keeper = self.keeper_id();
        let mut samples: Vec<(u32, i32, bool)> = Vec::with_capacity(self.creatures.len());
        for creature in &self.creatures {
            if creature.hp <= 0 {
                continue;
            }
            let side = creature_side(creature, keeper);
            let mut scariest = 0;
            let mut adjacent_hostile = false;
            if side != GOOD_PLAYER {
                for hero in &self.heroes {
                    if hero.hp <= 0 {
                        continue;
                    }
                    let distance = (hero.at.0 - creature.at.0)
                        .abs()
                        .max((hero.at.1 - creature.at.1).abs());
                    if distance > DREAD_RADIUS {
                        continue;
                    }
                    let threat = hero.kind.threat()
                        * self.curves.threat_percent(hero.level) as i32
                        / 100;
                    scariest = scariest.max(threat);
                    adjacent_hostile |= distance <= 1;
                }
            }
            for other in &self.creatures {
                if other.id == creature.id || other.hp <= 0 {
                    continue;
                }
                if creature_side(other, keeper) == side {
                    continue;
                }
                let distance = (other.at.0 - creature.at.0)
                    .abs()
                    .max((other.at.1 - creature.at.1).abs());
                if distance > DREAD_RADIUS {
                    continue;
                }
                scariest = scariest.max(other.threat());
                adjacent_hostile |= distance <= 1;
            }
            samples.push((creature.id, scariest, adjacent_hostile));
        }
        let mut hero_samples: Vec<(u32, i32, bool)> = Vec::with_capacity(self.heroes.len());
        for hero in &self.heroes {
            if hero.hp <= 0 {
                continue;
            }
            let mut scariest = 0;
            let mut adjacent_hostile = false;
            for other in &self.creatures {
                if other.hp <= 0 || creature_side(other, keeper) == GOOD_PLAYER {
                    continue;
                }
                let distance = (other.at.0 - hero.at.0)
                    .abs()
                    .max((other.at.1 - hero.at.1).abs());
                if distance > DREAD_RADIUS {
                    continue;
                }
                scariest = scariest.max(other.threat());
                adjacent_hostile |= distance <= 1;
            }
            hero_samples.push((hero.id, scariest, adjacent_hostile));
        }
        for (id, scariest, adjacent_hostile) in samples {
            let Some(creature) = self.creatures.iter_mut().find(|creature| creature.id == id)
            else {
                continue;
            };
            if creature.panic > 5 {
                creature.panic = 0;
            }
            if creature.panic > 3 {
                creature.panic = 3;
            }
            if scariest > creature.fear_threshold() {
                creature.panic += 1;
            } else {
                creature.panic = 0;
            }
            if creature.kind.group_fear() == 0 && adjacent_hostile {
                creature.panic = 3;
            }
        }
        for (id, scariest, adjacent_hostile) in hero_samples {
            let Some(hero) = self.heroes.iter_mut().find(|hero| hero.id == id) else {
                continue;
            };
            if hero.panic > 5 {
                hero.panic = 0;
            }
            if hero.panic > 3 {
                hero.panic = 3;
            }
            if scariest > hero.fear_threshold(&self.curves) {
                hero.panic += 1;
            } else {
                hero.panic = 0;
            }
            if hero.kind.group_fear() == 0 && adjacent_hostile {
                hero.panic = 3;
            }
        }
    }

    /// Creatures fight nearby heroes, then see to their own needs. Imps only
    /// fight in self-defence; the rest eat, sleep and train between battles.
    fn run_creatures(&mut self) {
        let mut creatures = std::mem::take(&mut self.creatures);
        let mut doors = std::mem::take(&mut self.doors);
        let mut grid = std::mem::take(&mut self.grid);
        let tick = self.tick;
        let keeper = self.keeper_id();
        let training_max_level = self.training_max_level;

        // Research is the researcher's own skill, so only the kinds with a
        // research rate staff a library. A library tile seats one researcher,
        // and each Keeper's seats belong to that Keeper: a rival studies in
        // its own library, not the human Keeper's.
        let library_seats: BTreeMap<u8, usize> = (0..grid.height())
            .flat_map(|y| (0..grid.width()).map(move |x| (x, y)))
            .filter(|(x, y)| grid.get(*x, *y) == Some(Tile::Library))
            .fold(BTreeMap::new(), |mut seats, (x, y)| {
                // An unclaimed room is the human Keeper's: its build orders
                // raised it, and rivals cannot use it.
                let tile_owner = grid.owner(x, y);
                let seat_owner = if tile_owner == 0 { keeper } else { tile_owner };
                *seats.entry(seat_owner).or_insert(0) += 1;
                seats
            });
        let mut researchers: BTreeMap<u8, usize> = creatures
            .iter()
            .filter(|creature| creature.job == Job::Research)
            .fold(BTreeMap::new(), |mut staff, creature| {
                let owner = if creature.owner == 0 {
                    keeper
                } else {
                    creature.owner
                };
                *staff.entry(owner).or_insert(0) += 1;
                staff
            });
        // Only a troll or a bile demon manufactures, and a workshop tile
        // seats one worker, the same way a library tile seats a researcher.
        let workshop_seats = (0..grid.height())
            .flat_map(|y| (0..grid.width()).map(move |x| (x, y)))
            .filter(|(x, y)| grid.get(*x, *y) == Some(Tile::Workshop))
            .count();
        let mut manufacturers = creatures
            .iter()
            .filter(|creature| creature.job == Job::Manufacture)
            .count();

        // A guard room steels every defender within five tiles of it.
        let guard_posts: Vec<(i32, i32)> = (0..grid.height())
            .flat_map(|y| (0..grid.width()).map(move |x| (x, y)))
            .filter(|(x, y)| grid.get(*x, *y) == Some(Tile::GuardRoom))
            .collect();

        // A guard post rouses the defenders about it: a creature of its owner
        // inside its sphere goes after an intruder the post has spotted, even
        // from beyond its usual reach. The manual describes only the alarm,
        // so the creature traces the sighting itself rather than the post
        // ordering it anywhere.
        let watch_posts: Vec<(i32, i32)> = self
            .traps
            .iter()
            .filter(|trap| trap.kind == TrapKind::GuardPost && trap.owner == keeper)
            .filter(|trap| {
                self.heroes.iter().any(|hero| {
                    hero.hp > 0
                        && (hero.at.0 - trap.at.0).abs() + (hero.at.1 - trap.at.1).abs()
                            <= GUARD_POST_RADIUS
                })
            })
            .map(|trap| trap.at)
            .collect();

        // Rival creatures are fought by id so this pass can keep its single
        // mutable borrow; the damage is applied once the loop is done.
        let rival_units: Vec<(u32, (i32, i32), u8)> = creatures
            .iter()
            .filter(|creature| {
                creature.is_rival(keeper) && !self.script_state.allied(keeper, creature.owner)
            })
            .map(|creature| (creature.id, creature.at, creature.owner))
            .collect();
        let mut rival_hits: Vec<(u32, i32)> = Vec::new();
        let mut fallen_heart: Option<String> = None;
        let mut departed: Vec<(u32, &'static str)> = Vec::new();
        // Creatures that finished a meal this tick. Kind 54 `Hunger Sated`
        // runs on the eater's own tree (`0x4729fc`).
        let mut sated = Vec::new();
        // A possessed creature's group follows its leader and turns on the
        // Keeper's attack order. The shipped manual (15.3.1) says a clicked
        // creature "will attack anything that you attack": the click
        // handler (`0x5083e0`) stores the thing tag (`player+0x4c3`) with the
        // `0x50b3c0` tick (`+0x4c5`), and the port keeps that target in
        // `possessed_target` until it falls, lapses, or possession ends. A
        // named target stands until it dies, leaves, or its thirteen ticks
        // run out: the per-player update (`FUN_00480e40`) clears the tag
        // once `PossessedTargetAttackTime + DAT_006dd618 * 3 <
        // FUN_0050b3c0()`, and the cadence word is 4 in every shipped
        // level. Level (re)init zeroes both fields (`FUN_0047f730`).
        let leader = self.possessed;
        if self
            .tick
            .saturating_sub(self.possessed_target_tick)
            > POSSESSED_TARGET_WINDOW
        {
            self.possessed_target = None;
        }
        match self.possessed_target {
            Some(PossessedTarget::Hero(id)) => {
                if !self.heroes.iter().any(|hero| hero.id == id && hero.hp > 0) {
                    self.possessed_target = None;
                }
            }
            Some(PossessedTarget::Creature(id)) => {
                if !creatures.iter().any(|creature| creature.id == id && creature.hp > 0)
                {
                    self.possessed_target = None;
                }
            }
            None => {}
        }
        let leader_at = leader.and_then(|id| {
            creatures
                .iter()
                .find(|creature| creature.id == id)
                .map(|creature| creature.at)
        });

        // Casters need their allies' wounds while holding one creature
        // mutably, so the roster is snapshotted once per tick. Heals are
        // applied after the walk so the target need not be borrowed.
        let allies: Vec<(u32, u8, (i32, i32), i32, i32)> = creatures
            .iter()
            .map(|creature| {
                (
                    creature.id,
                    creature.owner,
                    creature.at,
                    creature.hp,
                    creature.max_hp(),
                )
            })
            .collect();
        let mut pending_heals: Vec<(u32, i32)> = Vec::new();
        // A hostile cast at another creature cannot borrow the creature list
        // twice, so it is recorded with its caster and applied after the walk
        // like the heals and the rival hits.
        let mut pending_spell_hits: Vec<(u32, u32, CreatureSpell)> = Vec::new();

        for creature in creatures.iter_mut() {
            if self.tick_creature_clock(
                creature,
                &allies,
                &mut pending_heals,
                &mut pending_spell_hits,
            ) {
                continue;
            }
            if creature.is_rival(keeper) {
                // A computer Keeper's creatures take no player orders, but its
                // dungeon feeds and rests them on the same clocks as the
                // human Keeper's.
                if creature.kind.hunger_step() > 0 && tick % 12 == 0 {
                    creature.hunger = (creature.hunger + 1).min(100);
                }
                if creature.kind != CreatureKind::Imp && tick % 14 == 0 {
                    creature.fatigue = (creature.fatigue + 1).min(100);
                }
                if creature.kind.hunger_step() > 0
                    && creature.hunger >= 100
                    && tick % 30 == 0
                    && creature.hp > 1
                {
                    creature.take_damage(1);
                }
                let owner = creature.owner;
                // Finish a meal or a nap at the rival's own room. A meal
                // needs a bird on the tile: one chicken sates a `step`th of
                // the bar and heals by `health_per_chicken`, and with none
                // laid the creature holds its place and stays hungry.
                if creature.job == Job::Eat
                    && creature.hunger > 0
                    && grid.get(creature.at.0, creature.at.1) == Some(Tile::Hatchery)
                                        && grid.owner(creature.at.0, creature.at.1) == owner
                    && self.take_chicken(keeper, owner, creature.at)
                {
                    let step = creature.kind.hunger_step().max(1);
                    let bite = (100 + step - 1) / step;
                    creature.hunger = creature.hunger.saturating_sub(bite);
                    let max = creature.max_hp();
                    creature.hp = (creature.hp + creature.kind.health_per_chicken()).min(max);
                    if creature.hunger == 0 {
                        creature.job = Job::Idle;
                    }
                    continue;
                }
                if creature.job == Job::Sleep
                    && creature.fatigue > 0
                    && grid.get(creature.at.0, creature.at.1) == Some(Tile::Lair)
                    && grid.owner(creature.at.0, creature.at.1) == owner
                {
                    creature.fatigue = creature.fatigue.saturating_sub(4);
                    let max = creature.max_hp();
                    // Port policy. The engine's own repair step (`0x476600`)
                    // heals `min(missing health, variable 115)` once per
                    // cadence and runs for every creature, not only a
                    // sleeping one; variable 115 ships in no
                    // `GlobalVariables.kwd` record and in no level's
                    // `Variables.kld`, so the engine's number is zero. The
                    // three points a rest step are the port's own choice, not
                    // a recovered rate.
                    creature.hp = (creature.hp + 3).min(max);
                    if creature.fatigue == 0 {
                        creature.job = Job::Idle;
                    }
                    continue;
                }
                if creature.kind.hunger_step() > 0 && creature.hunger >= HUNGER_LIMIT {
                    let supper = self.nearest_supper(&grid, keeper, owner, creature.at);
                    if let Some(target) = supper.or_else(|| {
                        grid.find_nearest_usable(creature.at, Tile::Hatchery, owner, keeper)
                    }) {
                        creature.job = Job::Eat;
                        step_creature(creature, &mut grid, &mut doors, owner, target);
                    } else {
                        creature.job = Job::Idle;
                    }
                    continue;
                }
                if creature.fatigue >= FATIGUE_LIMIT {
                    if let Some(target) =
                        grid.find_nearest_usable(creature.at, Tile::Lair, owner, keeper)
                    {
                        creature.job = Job::Sleep;
                        step_creature(creature, &mut grid, &mut doors, owner, target);
                    } else {
                        creature.job = Job::Idle;
                    }
                    continue;
                }
                // Its own library seats its researchers: walk to that seat and
                // study there. The job point is banked by `income`, the same
                // as the human Keeper's researchers.
                if creature.kind.research_rate() > 0 {
                    let seats = library_seats.get(&owner).copied().unwrap_or(0);
                    if seats > 0 {
                        let employed = researchers.entry(owner).or_insert(0);
                        let was_researching = creature.job == Job::Research;
                        let seat_owner = grid.owner(creature.at.0, creature.at.1);
                        let at_seat = grid.get(creature.at.0, creature.at.1) == Some(Tile::Library)
                            && seat_owner == owner;
                        if at_seat || was_researching || *employed < seats {
                            if !was_researching {
                                *employed += 1;
                            }
                            creature.job = Job::Research;
                            if !at_seat {
                                if let Some(target) = grid.find_nearest_usable(
                                    creature.at,
                                    Tile::Library,
                                    owner,
                                    keeper,
                                ) {
                                    step_creature(creature, &mut grid, &mut doors, owner, target);
                                }
                            }
                            continue;
                        }
                    } else if creature.job == Job::Research {
                        creature.job = Job::Idle;
                    }
                }
                // Every other rival creature trains at its own training room
                // or combat pit, as the human Keeper's idle creatures do.
                let (training, pit) = if creature.kind == CreatureKind::Imp {
                    (None, None)
                } else {
                    (
                        grid.find_nearest_usable(creature.at, Tile::TrainingRoom, owner, keeper),
                        grid.find_nearest_usable(creature.at, Tile::CombatPit, owner, keeper),
                    )
                };
                let target = match (training, pit) {
                    (Some(a), Some(b)) => {
                        let da = (a.0 - creature.at.0).abs() + (a.1 - creature.at.1).abs();
                        let db = (b.0 - creature.at.0).abs() + (b.1 - creature.at.1).abs();
                        Some(if da <= db { a } else { b })
                    }
                    (a, b) => a.or(b),
                };
                if let Some(target) = target {
                    creature.job = Job::Train;
                    if creature.at == target {
                        let capped = grid.get(creature.at.0, creature.at.1)
                            == Some(Tile::TrainingRoom)
                            && creature.level() >= training_max_level;
                        if !capped {
                            creature.add_xp(creature.kind.training_rate());
                        }
                    } else {
                        step_creature(creature, &mut grid, &mut doors, owner, target);
                    }
                } else {
                    creature.job = Job::Idle;
                }
                continue;
            }
            // A creature that gave up walks to its Keeper's portal and leaves
            // through it. `0x450d80` is the departure; its effect `0x4510e0`
            // runs `0x4d1c20` and puts the player's `+0xb65` back to ten.
            if creature.job == Job::Leaving {
                match nearest_owned_portal(&grid, self.heart_at, keeper) {
                    Some(portal) if creature.at == portal => {
                        departed.push((creature.id, creature.kind.name()));
                    }
                    Some(portal) => step_creature(creature, &mut grid, &mut doors, keeper, portal),
                    // A Keeper with no portal still loses the creature.
                    None => departed.push((creature.id, creature.kind.name())),
                }
                continue;
            }
            // A feared creature runs for home instead of working or fighting.
            // Dread panic feeds the same flight: `FUN_0045df40` returns true
            // at panic 3, and the engine treats that as scared.
            if creature.fear > 0 || creature.panic >= 3 {
                if creature.fear > 0 {
                    creature.fear -= 1;
                }
                if creature.move_cooldown == 0 {
                    if let Some(step) =
                        path_step_for(&grid, &doors, keeper, creature.at, self.heart_at)
                    {
                        face_step(creature, step);
                        creature.move_cooldown = creature.kind.move_cooldown();
                    }
                }
                continue;
            }
            // A kind whose shipped hunger step is zero never eats: the Imp,
            // the undead and Horny. Fatigue is the port's own state and still
            // reaches every non-Imp.
            if creature.kind.hunger_step() > 0 && tick % 12 == 0 {
                creature.hunger = (creature.hunger + 1).min(100);
            }
            if creature.kind != CreatureKind::Imp && tick % 14 == 0 {
                creature.fatigue = (creature.fatigue + 1).min(100);
            }
            if creature.kind.hunger_step() > 0
                && creature.hunger >= 100
                && tick % 30 == 0
                && creature.hp > 1
            {
                creature.take_damage(1);
            }

            // A follower walks after its leader unless the group has an order
            // of its own: `order_group_move` sets each member's objective, and
            // the objective path below takes over until it is reached.
            if Some(creature.id) != leader
                && self.group.contains(&creature.id)
                && creature.objective.is_none()
            {
                if let Some(goal) = leader_at {
                    let distance = (goal.0 - creature.at.0).abs()
                        + (goal.1 - creature.at.1).abs();
                    if distance > 1 && creature.move_cooldown == 0 {
                        if let Some(step) =
                            path_step_for(&grid, &doors, keeper, creature.at, goal)
                        {
                            face_step(creature, step);
                            creature.move_cooldown = creature.kind.move_cooldown();
                        }
                    }
                }
            }

            // The possessed attack order outranks sighting: the leader and its
            // group close on the named enemy and strike it, the way the click
            // handler's tag (`player+0x4c3`) directs the followers. Imps never
            // pick the fight, as in the sighting pass below.
            let mut directed = false;
            if let Some(target) = self.possessed_target {
                let ordered =
                    Some(creature.id) == leader || self.group.contains(&creature.id);
                if ordered && creature.kind != CreatureKind::Imp {
                    let goal: Option<(i32, i32)> = match target {
                        PossessedTarget::Hero(id) => self
                            .heroes
                            .iter()
                            .find(|hero| hero.id == id && hero.hp > 0)
                            .map(|hero| hero.at),
                        PossessedTarget::Creature(id) => rival_units
                            .iter()
                            .find(|(victim, _, _)| *victim == id)
                            .map(|(_, at, _)| *at),
                    };
                    if let Some(goal) = goal {
                        let distance = (goal.0 - creature.at.0).abs()
                            + (goal.1 - creature.at.1).abs();
                        let turn = (goal.0 - creature.at.0, goal.1 - creature.at.1);
                        if turn != (0, 0) {
                            creature.facing = turn;
                        }
                        if distance <= creature.kind.range() {
                            match target {
                                PossessedTarget::Hero(id) => {
                                    if let Some(index) = self
                                        .heroes
                                        .iter()
                                        .position(|hero| hero.id == id)
                                    {
                                        if self.heroes[index].hp > 0 && creature.cooldown == 0
                                        {
                                            let damage = creature.damage();
                                            self.heroes[index].hp -= damage;
                                            creature.cooldown = CREATURE_ATTACK_COOLDOWN;
                                            if creature.kind == CreatureKind::Vampire {
                                                let max = creature.max_hp();
                                                creature.hp =
                                                    (creature.hp + damage / 2).min(max);
                                            }
                                            if self.heroes[index].hp <= 0 {
                                                creature.kills += 1;
                                                creature.add_xp(COMBAT_XP);
                                            }
                                        }
                                    }
                                }
                                PossessedTarget::Creature(id) => {
                                    if creature.cooldown == 0 {
                                        rival_hits.push((id, creature.damage()));
                                        creature.cooldown = CREATURE_ATTACK_COOLDOWN;
                                    }
                                }
                            }
                            creature.job = Job::Fight;
                            directed = true;
                        } else if creature.move_cooldown == 0 {
                            if let Some(step) =
                                path_step_for(&grid, &doors, keeper, creature.at, goal)
                            {
                                face_step(creature, step);
                                creature.move_cooldown = creature.kind.move_cooldown();
                            } else {
                                break_blocking_door(creature, &mut grid, &mut doors, keeper, goal);
                            }
                            creature.job = Job::Fight;
                            directed = true;
                        }
                    }
                }
            }

            let mut fighting = directed;
            // The original's attack pass walks the combat list in order and
            // takes the first live entry (`0x480772`). The port fills that
            // list with the opponents it engages, so a live linked hero wins
            // over a fresh nearest pick while it is still within aggro.
            let mut hero_target = nearest_hero(&self.heroes, creature.at);
            if let Some((linked, distance)) = self
                .combat_links
                .get(&creature.id)
                .map(|links| {
                    links
                        .iter()
                        .flatten()
                        .filter_map(|link| match *link {
                            CombatTarget::Hero(id) => self
                                .heroes
                                .iter()
                                .position(|hero| hero.id == id && hero.hp > 0),
                            CombatTarget::Creature(_) => None,
                        })
                        .map(|index| {
                            (
                                index,
                                (self.heroes[index].at.0 - creature.at.0).abs()
                                    + (self.heroes[index].at.1 - creature.at.1).abs(),
                            )
                        })
                        .next()
                })
                .flatten()
            {
                let heart_distance = (self.heart_at.0 - self.heroes[linked].at.0).abs()
                    + (self.heart_at.1 - self.heroes[linked].at.1).abs();
                let aggro = if creature.kind == CreatureKind::Imp {
                    1
                } else if heart_distance <= 8 {
                    12
                } else {
                    6
                };
                if distance <= aggro {
                    hero_target = Some(linked);
                }
            }
            if let Some(index) = hero_target {
                let target = self.heroes[index].at;
                let distance = (target.0 - creature.at.0).abs() + (target.1 - creature.at.1).abs();
                let heart_distance =
                    (self.heart_at.0 - target.0).abs() + (self.heart_at.1 - target.1).abs();
                let aggro = if creature.kind == CreatureKind::Imp {
                    1
                } else if heart_distance <= 8 {
                    12
                } else {
                    6
                };
                // A guard post's sighting reaches its owner's defenders
                // wherever the normal aggro would not.
                let alerted = creature.kind != CreatureKind::Imp
                    && watch_posts.iter().any(|post| {
                        (post.0 - creature.at.0).abs() + (post.1 - creature.at.1).abs()
                            <= GUARD_POST_RADIUS
                    });
                if distance <= aggro || alerted {
                    fighting = true;
                    creature.job = Job::Fight;
                    let hero_id = self.heroes[index].id;
                    self.link_combat(creature.id, CombatTarget::Hero(hero_id));
                    // The engine walks the caster's three shipped rows and
                    // keeps the last that passes: the row names a spell and the
                    // caster's level has opened it (`+0x17`). Its third test,
                    // bit 0 of the definition's `+0x27`, is bit 0 of the
                    // `CreatureSpells.kwd` record dword at `+0xD4`, which is
                    // set in all 39 shipped rows, so it filters nothing.
                    // A fighting creature turns to the hero it engages, and
                    // the picker below reads that stored facing.
                    let turn = (target.0 - creature.at.0, target.1 - creature.at.1);
                    if turn != (0, 0) {
                        creature.facing = turn;
                    }
                    self.cast_creature_spell(creature, &allies, &grid, keeper);
                    if distance <= creature.kind.range() && self.heroes[index].hp > 0 {
                        if creature.cooldown == 0 {
                            let guarded = guard_posts.iter().any(|post| {
                                (post.0 - creature.at.0).abs() + (post.1 - creature.at.1).abs() <= 5
                            });
                            let damage = if guarded {
                                creature.damage() * 3 / 2
                            } else {
                                creature.damage()
                            };
                            let hero = &mut self.heroes[index];
                            hero.hp -= damage;
                            creature.cooldown = CREATURE_ATTACK_COOLDOWN;
                            // Combat pays no experience in the original (see
                            // `add_xp`: one writer, work-room callers only).
                            if creature.kind == CreatureKind::Vampire {
                                let max = creature.max_hp();
                                creature.hp = (creature.hp + damage / 2).min(max);
                            }
                            if hero.hp <= 0 {
                                creature.kills += 1;
                                creature.add_xp(COMBAT_XP);
                            }
                        }
                    } else if creature.kind != CreatureKind::Imp && creature.move_cooldown == 0 {
                        if let Some(step) =
                            path_step_for(&grid, &doors, keeper, creature.at, target)
                        {
                            face_step(creature, step);
                            creature.move_cooldown = creature.kind.move_cooldown();
                        } else {
                            break_blocking_door(creature, &mut grid, &mut doors, keeper, target);
                        }
                    }
                }
            }
            // The spell picker has no hero requirement: a creature with no
            // hero in sight still casts at an enemy Keeper's creature or
            // mends an ally (the branch above already ran the same picker
            // when a hero was in sight, and a cooldown set there keeps this
            // call from issuing a second cast).
            self.cast_creature_spell(creature, &allies, &grid, keeper);
            // A rival's dungeon heart is the prize of its realm: strike it
            // when standing beside one of its heart tiles. The heart is the
            // objective, so it is struck before the guards are.
            if let Some(index) = rival_heart_under(&grid, &self.rivals, creature.at) {
                // A Keeper's creatures do not strike their own heart, nor an
                // allied one's.
                let creature_owner = if creature.owner == 0 {
                    keeper
                } else {
                    creature.owner
                };
                let heart_owner = self.rivals[index].id;
                if heart_owner != creature_owner
                    && !self.script_state.allied(creature_owner, heart_owner)
                {
                    if creature.cooldown == 0 {
                        let damage = creature.damage();
                        self.rivals[index].heart_hp -= damage;
                        creature.cooldown = CREATURE_ATTACK_COOLDOWN;
                        if self.rivals[index].heart_hp <= 0 {
                            self.rivals[index].heart_hp = 0;
                            // The heart's last attacker is the side that felled
                            // it, and the original stamps exactly that word on
                            // the owner's `KilledByPlayerId` (`0x49290b`).
                            self.rivals[index].killed_by = Some(creature_owner);
                            fallen_heart = Some(self.rivals[index].name.clone());
                        }
                    }
                    continue;
                }
            }
            // A rival Keeper's creatures are the second enemy: fight the
            // nearest one in reach, or close on it the way an intruding hero
            // is closed on. Imps do not pick that fight.
            if !fighting {
                // Prefer a live creature already on this attacker's combat
                // list, then fall back to the nearest enemy.
                let linked = self
                    .combat_links
                    .get(&creature.id)
                    .map(|links| {
                        links
                            .iter()
                            .flatten()
                            .filter_map(|link| match *link {
                                CombatTarget::Creature(id) => rival_units
                                    .iter()
                                    .find(|(unit, _, owner)| {
                                        *unit == id && *owner != creature.owner
                                    })
                                    .map(|(id, at, _)| {
                                        (
                                            *id,
                                            *at,
                                            (at.0 - creature.at.0).abs()
                                                + (at.1 - creature.at.1).abs(),
                                        )
                                    }),
                                CombatTarget::Hero(_) => None,
                            })
                            .next()
                    })
                    .flatten();
                let enemy = linked.or_else(|| {
                    rival_units
                        .iter()
                        // A Keeper's own creatures are its allies, not its enemies.
                        .filter(|(_, _, owner)| *owner != creature.owner)
                        .map(|(id, at, _)| {
                            (
                                *id,
                                *at,
                                (at.0 - creature.at.0).abs() + (at.1 - creature.at.1).abs(),
                            )
                        })
                        .min_by_key(|(_, _, distance)| *distance)
                });
                if let Some((id, target, distance)) = enemy {
                    if distance <= creature.kind.range() {
                        if creature.cooldown == 0 {
                            rival_hits.push((id, creature.damage()));
                            creature.cooldown = CREATURE_ATTACK_COOLDOWN;
                        }
                        self.link_combat(creature.id, CombatTarget::Creature(id));
                        fighting = true;
                        creature.job = Job::Fight;
                    } else if distance <= 6
                        && creature.kind != CreatureKind::Imp
                        && creature.move_cooldown == 0
                    {
                        if let Some(step) =
                            path_step_for(&grid, &doors, keeper, creature.at, target)
                        {
                            face_step(creature, step);
                            creature.move_cooldown = creature.kind.move_cooldown();
                        } else {
                            break_blocking_door(creature, &mut grid, &mut doors, keeper, target);
                        }
                        self.link_combat(creature.id, CombatTarget::Creature(id));
                        fighting = true;
                        creature.job = Job::Fight;
                    }
                }
            }
            if fighting || creature.kind == CreatureKind::Imp {
                continue;
            }
            if let Some(target) = creature.objective {
                let before = creature.at;
                self.step_objective(creature, &grid, &doors);
                if creature.at == before && creature.objective.is_some() {
                    break_blocking_door(creature, &mut grid, &mut doors, keeper, target);
                }
                continue;
            }

            // Finish a meal or a nap before choosing a new job. A meal
            // needs a bird on the tile: one chicken sates a `step`th of
            // the bar and heals by `health_per_chicken`, and with none
            // laid the creature holds its place and stays hungry.
            if creature.job == Job::Eat
                && creature.hunger > 0
                && grid.get(creature.at.0, creature.at.1) == Some(Tile::Hatchery)
                && self.take_chicken(keeper, creature_side(&*creature, keeper), creature.at)
            {
                // The shipped byte is the number of chickens a full meal
                // takes, so one bird sates a `step`th of the port's 0..100
                // bar (rounded up): a one-chicken eater is full at once.
                let step = creature.kind.hunger_step().max(1);
                let bite = (100 + step - 1) / step;
                creature.hunger = creature.hunger.saturating_sub(bite);
                let max = creature.max_hp();
                creature.hp = (creature.hp + creature.kind.health_per_chicken()).min(max);
                if creature.hunger == 0 {
                    creature.job = Job::Idle;
                    sated.push(creature.id);
                }
                continue;
            }
            if creature.job == Job::Sleep
                && creature.fatigue > 0
                && grid.get(creature.at.0, creature.at.1) == Some(Tile::Lair)
            {
                creature.fatigue = creature.fatigue.saturating_sub(4);
                let max = creature.max_hp();
                creature.hp = (creature.hp + 3).min(max);
                if creature.fatigue == 0 {
                    creature.job = Job::Idle;
                }
                continue;
            }

            if creature.kind.hunger_step() > 0 && creature.hunger >= HUNGER_LIMIT {
                let supper = self.nearest_supper(&grid, keeper, creature_side(&*creature, keeper), creature.at);
                if let Some(target) = supper
                    .or_else(|| grid.find_nearest(creature.at, Tile::Hatchery))
                {
                    creature.job = Job::Eat;
                    step_creature(creature, &mut grid, &mut doors, keeper, target);
                } else {
                    creature.job = Job::Idle;
                }
                continue;
            }
            if creature.fatigue >= FATIGUE_LIMIT {
                if let Some(target) = grid.find_nearest(creature.at, Tile::Lair) {
                    creature.job = Job::Sleep;
                    step_creature(creature, &mut grid, &mut doors, keeper, target);
                } else {
                    creature.job = Job::Idle;
                }
                continue;
            }

            // A researcher walks to a free library seat of its own Keeper and
            // studies there. A library with no researcher banks nothing, as
            // in the original.
            if creature.kind.research_rate() > 0 {
                // A creature nobody has claimed is the human Keeper's, as in
                // `Creature::is_rival`.
                let owner = if creature.owner == 0 {
                    keeper
                } else {
                    creature.owner
                };
                let seats = library_seats.get(&owner).copied().unwrap_or(0);
                let employed = researchers.entry(owner).or_insert(0);
                let was_researching = creature.job == Job::Research;
                let seat_owner = grid.owner(creature.at.0, creature.at.1);
                let at_seat = grid.get(creature.at.0, creature.at.1) == Some(Tile::Library)
                    && (seat_owner == owner || (seat_owner == 0 && owner == keeper));
                if at_seat {
                    creature.job = Job::Research;
                    if !was_researching {
                        *employed += 1;
                    }
                    continue;
                }
                // A researcher already walking keeps its seat reserved even
                // though the staff count includes it.
                if was_researching || *employed < seats {
                    creature.job = Job::Research;
                    if !was_researching {
                        *employed += 1;
                    }
                    if creature.move_cooldown == 0 {
                        if let Some(target) =
                            grid.find_nearest_usable(creature.at, Tile::Library, owner, keeper)
                        {
                            step_creature(creature, &mut grid, &mut doors, owner, target);
                        }
                    }
                    continue;
                }
            }

            // A troll or bile demon walks to a free workshop tile and works
            // there. The shipped worker rates are the Bile Demon's and the
            // Troll's, so no other Keeper kind takes the job.
            if creature.kind.manufacturing_rate() > 0 && workshop_seats > 0 {
                let was_manufacturing = creature.job == Job::Manufacture;
                if grid.get(creature.at.0, creature.at.1) == Some(Tile::Workshop) {
                    creature.job = Job::Manufacture;
                    if !was_manufacturing {
                        manufacturers += 1;
                    }
                    continue;
                }
                if manufacturers < workshop_seats {
                    creature.job = Job::Manufacture;
                    if !was_manufacturing {
                        manufacturers += 1;
                    }
                    if creature.move_cooldown == 0 {
                        if let Some(target) = grid.find_nearest(creature.at, Tile::Workshop) {
                            step_creature(creature, &mut grid, &mut doors, keeper, target);
                        }
                    }
                    continue;
                }
            }

            let training = grid.find_nearest(creature.at, Tile::TrainingRoom);
            let pit = grid.find_nearest(creature.at, Tile::CombatPit);
            let target = match (training, pit) {
                (Some(a), Some(b)) => {
                    let da = (a.0 - creature.at.0).abs() + (a.1 - creature.at.1).abs();
                    let db = (b.0 - creature.at.0).abs() + (b.1 - creature.at.1).abs();
                    Some(if da <= db { a } else { b })
                }
                (a, b) => a.or(b),
            };
            if let Some(target) = target {
                creature.job = Job::Train;
                if creature.at == target {
                    // The training room stops teaching at the shipped
                    // TRAINING_ROOM_MAX_EXPERIENCE_LEVEL; the combat pit keeps
                    // going, which is the only way past it in the original.
                    // The original pays once per action cycle through the table
                    // at 0x6cf088, and those nine cycles are untimed (duration
                    // 0), so the AI re-issues one every update: a working
                    // creature is paid each tick.
                    let capped = grid.get(creature.at.0, creature.at.1) == Some(Tile::TrainingRoom)
                        && creature.level() >= training_max_level;
                    if !capped {
                        creature.add_xp(creature.kind.training_rate());
                    }
                } else {
                    step_creature(creature, &mut grid, &mut doors, keeper, target);
                }
            } else {
                creature.job = Job::Idle;
            }
        }

        for (id, damage) in rival_hits {
            if let Some(target) = creatures.iter_mut().find(|creature| creature.id == id) {
                target.take_damage(damage);
            }
        }
        for (target_id, caster_id, spell) in pending_spell_hits {
            if target_id == caster_id {
                continue;
            }
            let Some(target) = creatures
                .iter()
                .position(|creature| creature.id == target_id && creature.hp > 0)
            else {
                continue;
            };
            let Some(caster) = creatures
                .iter()
                .position(|creature| creature.id == caster_id)
            else {
                continue;
            };
            if spell.drains() {
                let max = creatures[caster].max_hp();
                let moved = (max * spell.drain_percent() / 100)
                    .min(creatures[target].hp)
                    .max(0);
                creatures[target].hp -= moved;
                creatures[caster].hp = (creatures[caster].hp + moved).min(max);
            } else if spell.freezes() {
                creatures[target].frozen = spell.freeze_ticks();
                continue;
            } else if spell.sleeps() {
                // The gas puts a creature to sleep: the existing stun clock
                // skips its turn, and its 255-tick range covers the shipped
                // ten-second sleep.
                creatures[target].stun = SLEEP_DURATION.min(255) as u8;
                continue;
            } else if spell.slows() {
                // The speed handler refuses while `SpeedChangeTimer` is
                // nonzero, so a cast landing on a target that is still slowed
                // does nothing.
                if creatures[target].slow == 0 {
                    creatures[target].slow = SLOW_DURATION;
                }
                continue;
            } else {
                creatures[target].take_damage(spell.damage());
            }
            if creatures[target].hp <= 0 {
                creatures[caster].kills += 1;
                creatures[caster].add_xp(COMBAT_XP);
            }
        }
        for (id, amount) in pending_heals {
            if let Some(target) = creatures.iter_mut().find(|creature| creature.id == id) {
                if target.hp > 0 {
                    target.hp = (target.hp + amount).min(target.max_hp());
                }
            }
        }
        if let Some(name) = fallen_heart {
            self.log(format!("{name}'s dungeon heart is destroyed."));
        }
        let standing = doors.len();
        doors.retain(|door| door.hp > 0);
        if doors.len() < standing {
            self.log("A door splinters under your creatures' blows.");
        }
        self.grid = grid;
        self.doors = doors;
        self.creatures = creatures;
        // Kind 63 `Sacked` is raised on the leaving creature's own tree in
        // the departure test `FUN_00450d80`, before the portal effect takes
        // it out of the level.
        for (id, _) in &departed {
            self.script_raise(script::Subject::Creature(*id), 63);
        }
        if !departed.is_empty() {
            self.creatures
                .retain(|creature| !departed.iter().any(|(id, _)| *id == creature.id));
            self.portal_block = PORTAL_DEPARTURE_BLOCK;
            for (_, name) in &departed {
                self.log(format!(
                    "A {name} walks into the portal and leaves your dungeon."
                ));
            }
        }
        for id in sated {
            self.script_raise(script::Subject::Creature(id), 54);
        }
    }

    /// Computer Keepers earn, pay and recruit from their shipped records.
    ///
    /// The original gives every player its own treasury and portal. A rival's
    /// `Players.kld` record supplies the starting gold and mana the level
    /// stages, its `Variables.kld` `CREATURE_POOL` rows supply the creatures
    /// its portal may still draw, and its creatures' `Creatures.kwd` wages are
    /// paid from its own gold. The port gives a rival the same port-policy
    /// Casino yield as the human Keeper and the same per-creature mana tick; it
    /// does not invent a build or attack plan beyond the existing rival pass.
    fn run_rival_economy(&mut self) {
        if self.rivals.is_empty() {
            return;
        }
        if self.tick % TICKS_PER_SECOND as u64 == 0 {
            for index in 0..self.rivals.len() {
                let id = self.rivals[index].id;
                let paid: u32 = self
                    .creatures
                    .iter()
                    .filter(|creature| creature.owner == id && creature.hp > 0)
                    .fold(0u32, |total, creature| {
                        let share = MANA_PER_CREATURE
                            * creature.curves.mana_percent(creature.level())
                            / 100;
                        total.saturating_add(share)
                    });
                let mana = self.rivals[index]
                    .mana
                    .saturating_add(paid.min(MANA_INCOME_CAP))
                    .min(self.mana_max);
                self.rivals[index].mana = mana;
            }
        }
        // The same port-policy Casino yield the human Keeper gets. The room
        // object itself pays nothing (see `step`); the original's gambling
        // settings are not shipped, so this flat yield is the stand-in.
        if self.tick % 40 == 0 {
            let mut gains = vec![0u32; self.rivals.len()];
            for y in 0..self.grid.height() {
                for x in 0..self.grid.width() {
                    if self.grid.get(x, y) != Some(Tile::Casino) {
                        continue;
                    }
                    let owner = self.grid.owner(x, y);
                    if let Some(slot) = self.rivals.iter().position(|rival| rival.id == owner) {
                        gains[slot] = gains[slot].saturating_add(1);
                    }
                }
            }
            for (slot, gain) in gains.into_iter().enumerate() {
                if gain > 0 {
                    self.rivals[slot].gold = self.rivals[slot].gold.saturating_add(gain);
                }
            }
        }
        // Portal walks are per room in the original (`FUN_004d10a0` keeps
        // each room's own `+0x49`/`+0x4d`), so every rival portal runs the
        // same `stamp + (admitted^2 + base) * interval` schedule as the
        // Keeper's.
        for index in 0..self.rivals.len() {
            let id = self.rivals[index].id;
            // The room tick also skips a room whose owner thing has a nonzero
            // word at `+0x132` (`0x4d10be..0x4d10ca`). The player dump at
            // `0x4b3d31` names that word `KilledByPlayerId` (format
            // `0x6920e4`), the level reset zeroes it (`0x4af32c`), the
            // killed-player handler `0x4b1d90` reads it the same way, and
            // its only writer (`0x49290b`) copies the heart's last
            // attacker there, so a
            // player whose heart has fallen stops walking its portals. A
            // rival's fallen heart is that killed state here.
            if !self.rivals[index].alive() {
                continue;
            }
            let rooms = rival_portal_rooms(&self.grid, id);
            self.rivals[index]
                .portal_walks
                .retain(|at, _| rooms.contains(at));
            for portal in rooms {
                let due = {
                    let walk = self.rivals[index].portal_walks.entry(portal).or_default();
                    let admitted = u64::from(walk.admitted);
                    let wait = (admitted * admitted + u64::from(self.portal_walk_base))
                        * u64::from(self.portal_walk_interval)
                        * u64::from(TICKS_PER_ENGINE_TURN);
                    if self.tick < walk.stamp + wait {
                        false
                    } else {
                        walk.stamp = self.tick;
                        true
                    }
                };
                if !due {
                    continue;
                }
                let living = self
                    .creatures
                    .iter()
                    .filter(|creature| creature.owner == id && creature.hp > 0)
                    .count();
                let allowance = rival_portal_allowance(&self.grid, id);
                if allowance == 0 || living >= allowance {
                    continue;
                }
                let next = self.rivals[index].roster_next;
                let Some(&kind) = self.rivals[index].roster.get(next) else {
                    continue;
                };
                self.rivals[index].roster_next += 1;
                let at = self.free_spot(portal);
                let creature_id = self.next_id;
                self.next_id += 1;
                let mut creature = Creature::new(creature_id, kind, at);
                creature.owner = id;
                creature.curves = self.curves;
                self.creatures.push(creature);
                let name = self.rivals[index].name.clone();
                self.log(format!(
                    "A {} emerges from {}'s portal.",
                    kind.name(),
                    name
                ));
                if let Some(walk) = self.rivals[index].portal_walks.get_mut(&portal) {
                    walk.admitted = walk.admitted.saturating_add(1);
                }
            }
        }
    }

    /// Bank one rival's library points and unlock whatever the step names.
    fn rival_add_research_points(&mut self, index: usize, points: u32) {
        if points == 0 {
            return;
        }
        let mut messages = Vec::new();
        {
            let rival = &mut self.rivals[index];
            rival.research_progress = rival.research_progress.saturating_add(points);
            loop {
                // A step the realm already grants costs nothing and is skipped.
                while let Some(step) = rival.research_order.get(rival.research_step).copied() {
                    if !rival_has_target(rival, step.target) {
                        break;
                    }
                    rival.research_step += 1;
                }
                let Some(step) = rival.research_order.get(rival.research_step).copied() else {
                    break;
                };
                if rival.research_progress < step.points {
                    break;
                }
                rival.research_progress = 0;
                rival.research_step += 1;
                let name = rival.name.clone();
                match step.target {
                    ResearchTarget::Room(room) => {
                        if !rival.available_rooms.contains(&room) {
                            rival.available_rooms.push(room);
                            rival.available_rooms.sort_by_key(|kind| {
                                RoomKind::ALL.iter().position(|entry| entry == kind)
                            });
                        }
                        messages.push(format!("{name}'s library opens the {}.", room.name()));
                    }
                    ResearchTarget::Trap(kind) => {
                        if !rival.available_traps.contains(&kind) {
                            rival.available_traps.push(kind);
                            rival.available_traps.sort_by_key(|entry| {
                                TrapKind::ALL.iter().position(|candidate| candidate == entry)
                            });
                        }
                        messages.push(format!(
                            "{name}'s workshop can now make the {}.",
                            kind.name()
                        ));
                    }
                    ResearchTarget::Spell(spell) => {
                        if !rival.available_spells.contains(&spell) {
                            rival.available_spells.push(spell);
                            rival.available_spells.sort_by_key(|entry| {
                                Spell::ALL.iter().position(|candidate| candidate == entry)
                            });
                        }
                        messages
                            .push(format!("{name}'s spell book now holds {}.", spell.name()));
                    }
                    // A rival's portal draws the `CREATURE_POOL` rows its map
                    // authored. A researched creature has no authored count to
                    // join, so the step is recorded and changes nothing else.
                    ResearchTarget::Creature(kind) => {
                        messages.push(format!("{name}'s library studies the {}.", kind.name()));
                    }
                }
            }
        }
        for message in messages {
            self.log(message);
        }
    }

    /// Computer Keepers raise rooms with the gold they mine.
    ///
    /// The original gives every player the same build rules and its own
    /// treasury; the shipped `Rooms.kwd` records carry the per-tile cost the
    /// human Keeper's build menu already charges. A rival takes the first room
    /// in [`RIVAL_ROOM_ORDER`] that the realm offers and that is short of its
    /// target from [`rival_room_target`], then lays one tile of it. The first
    /// tile raises the room and each later tile extends it, so a rival's
    /// dungeon grows one tile at a time from its own heart outward, and its
    /// Lair and Hatchery follow the size of the army it actually holds.
    ///
    /// A rival keeps one payday's wages in hand: it will not spend its last
    /// gold on rooms and then lose its army to a short treasury. Only a rival
    /// with no tile of the room yet logs the raise; expansion is silent. The
    /// rooms are structure, exactly as they are for the human Keeper — the
    /// port-policy Casino yield is the one effect this pass gives a rival
    /// directly.
    fn run_rival_builders(&mut self) {
        if self.rivals.is_empty() || self.tick == 0 || self.tick % RIVAL_BUILD_INTERVAL != 0 {
            return;
        }
        for index in 0..self.rivals.len() {
            if !self.rivals[index].alive() {
                continue;
            }
            let id = self.rivals[index].id;
            let heart = self.rivals[index].heart_at;
            let army = self
                .creatures
                .iter()
                .filter(|creature| creature.owner == id && creature.hp > 0)
                .count();
            let mut want = None;
            for room in RIVAL_ROOM_ORDER {
                if !self.rivals[index].room_available(room) {
                    continue;
                }
                let have = self.rival_room_tiles(id, room).len();
                if have < rival_room_target(room, army) {
                    want = Some((room, have));
                    break;
                }
            }
            let Some((room, have)) = want else {
                continue;
            };
            let wages: u32 = self
                .creatures
                .iter()
                .filter(|creature| creature.owner == id && creature.hp > 0)
                .fold(0u32, |total, creature| {
                    total.saturating_add(creature.kind.pay())
                });
            let cost = room.cost();
            if self.rivals[index].gold < cost.saturating_add(wages) {
                continue;
            }
            let spot = if have == 0 {
                self.rival_room_site(id, heart)
            } else {
                self.rival_room_expansion(id, room, heart)
            };
            let Some((x, y)) = spot else {
                continue;
            };
            self.rivals[index].gold -= cost;
            self.grid.set(x, y, room.tile());
            self.grid.set_owner(x, y, id);
            if have == 0 {
                let name = self.rivals[index].name.clone();
                self.log(format!("{name} raises a {}.", room.name()));
            }
        }
    }

    /// Computer Keepers defend their dungeons with doors and traps.
    ///
    /// Like the room plan, this is the port's own policy: the original's trap
    /// and door placement is not recovered. A rival needs a Workshop tile
    /// first, then keeps a difficulty-dependent reserve of wages in hand and
    /// buys one defence per decision — a hard rival keeps the decision open
    /// for a trap after its door. It hangs a
    /// door on a corridor tile of its own — a floor tile with open ground on
    /// one axis and walls on the other, the shape that actually splits a
    /// passage — choosing the toughest affordable door the realm offers. When
    /// it has no new chokepoint it lays the strongest affordable trap within
    /// [`RIVAL_TRAP_RADIUS`] of its heart. Both are paid from its own treasury
    /// at the shipped `Doors.kwd`/manual costs; the workshop's manufacturing
    /// points are not modelled for either side's rival.
    fn run_rival_defences(&mut self) {
        if self.rivals.is_empty() || self.tick == 0 || self.tick % RIVAL_BUILD_INTERVAL != 0 {
            return;
        }
        for index in 0..self.rivals.len() {
            if !self.rivals[index].alive() {
                continue;
            }
            let id = self.rivals[index].id;
            let heart = self.rivals[index].heart_at;
            let name = self.rivals[index].name.clone();
            if self.rival_room_tiles(id, RoomKind::Workshop).is_empty() {
                continue;
            }
            let paydays = self.difficulty.rival_reserve_paydays();
            for _ in 0..self.difficulty.rival_defence_attempts() {
                let wages: u32 = self
                    .creatures
                    .iter()
                    .filter(|creature| creature.owner == id && creature.hp > 0)
                    .fold(0u32, |total, creature| {
                        total.saturating_add(creature.kind.pay())
                    });
                let reserve = wages.saturating_mul(paydays);
                let door = self.rivals[index]
                    .available_doors
                    .iter()
                    .copied()
                    .filter(|door| door.buildable())
                    .filter(|door| self.rivals[index].gold >= door.cost().saturating_add(reserve))
                    .max_by_key(|door| door.hp());
                if let Some(kind) = door {
                    if let Some(at) = self.rival_door_site(id, heart) {
                        self.rivals[index].gold -= kind.cost();
                        self.grid.set(at.0, at.1, Tile::Door);
                        self.grid.set_owner(at.0, at.1, id);
                        self.doors.push(Door {
                            at,
                            kind,
                            hp: kind.hp(),
                            owner: id,
                            retaliate: 0,
                        });
                        self.log(format!(
                            "{name} hangs a {} at ({}, {}).",
                            kind.name(),
                            at.0,
                            at.1
                        ));
                        continue;
                    }
                }
                if !self.difficulty.rival_uses_traps() {
                    break;
                }
                let trap = self.rivals[index]
                    .available_traps
                    .iter()
                    .copied()
                    .filter(|trap| self.rivals[index].gold >= trap.cost().saturating_add(reserve))
                    .max_by_key(|trap| trap.cost());
                if let Some(kind) = trap {
                    if let Some(at) = self.rival_trap_site(id, heart) {
                        self.rivals[index].gold -= kind.cost();
                        self.traps.push(Trap {
                            at,
                            kind,
                            charges: kind.charges(),
                            owner: id,
                            cooldown: 0,
                        });
                        self.log(format!(
                            "{name} sets a {} at ({}, {}).",
                            kind.name(),
                            at.0,
                            at.1
                        ));
                    }
                }
                break;
            }
        }
    }

    /// A corridor tile a rival can hang a door on: its own floor, with open
    /// ground on one axis and blocked ground on the other, and no trap or door
    /// yet. The nearest such tile to its heart wins.
    fn rival_door_site(&self, side: u8, heart: (i32, i32)) -> Option<(i32, i32)> {
        let mut best: Option<(i32, (i32, i32))> = None;
        let walkable = |at: (i32, i32)| {
            matches!(self.grid.get(at.0, at.1), Some(tile) if tile.is_walkable())
        };
        let blocked = |at: (i32, i32)| !walkable(at);
        for y in 0..self.grid.height() {
            for x in 0..self.grid.width() {
                let at = (x, y);
                if self.grid.get(x, y) != Some(Tile::Floor) || self.grid.owner(x, y) != side {
                    continue;
                }
                if self.doors.iter().any(|door| door.at == at)
                    || self.traps.iter().any(|trap| trap.at == at)
                {
                    continue;
                }
                let horizontal = walkable((x - 1, y))
                    && walkable((x + 1, y))
                    && blocked((x, y - 1))
                    && blocked((x, y + 1));
                let vertical = walkable((x, y - 1))
                    && walkable((x, y + 1))
                    && blocked((x - 1, y))
                    && blocked((x + 1, y));
                if !horizontal && !vertical {
                    continue;
                }
                let distance = (x - heart.0).abs() + (y - heart.1).abs();
                if distance > RIVAL_SENSE {
                    continue;
                }
                if best.map(|(closest, _)| distance < closest).unwrap_or(true) {
                    best = Some((distance, at));
                }
            }
        }
        best.map(|(_, at)| at)
    }

    /// A floor tile within [`RIVAL_TRAP_RADIUS`] of a rival's heart that holds
    /// no trap, door, creature or hero.
    fn rival_trap_site(&self, side: u8, heart: (i32, i32)) -> Option<(i32, i32)> {
        let mut best: Option<(i32, (i32, i32))> = None;
        for y in 0..self.grid.height() {
            for x in 0..self.grid.width() {
                let at = (x, y);
                if self.grid.get(x, y) != Some(Tile::Floor) || self.grid.owner(x, y) != side {
                    continue;
                }
                let distance = (x - heart.0).abs() + (y - heart.1).abs();
                if distance == 0 || distance > RIVAL_TRAP_RADIUS {
                    continue;
                }
                if self.traps.iter().any(|trap| trap.at == at)
                    || self.doors.iter().any(|door| door.at == at)
                    || self.creatures.iter().any(|creature| creature.at == at)
                    || self.heroes.iter().any(|hero| hero.at == at)
                {
                    continue;
                }
                if best.map(|(closest, _)| distance < closest).unwrap_or(true) {
                    best = Some((distance, at));
                }
            }
        }
        best.map(|(_, at)| at)
    }

    /// Computer Keepers cast Keeper spells from their own mana.
    ///
    /// Every player in the original keeps its own mana bar and spell book; the
    /// shipped `KeeperSpells.kwd` costs are shared, so a rival pays the same
    /// price the human Keeper does out of its own [`RivalKeeper::mana`]. Which
    /// spell a computer Keeper picks is the port's policy — the original's AI
    /// tables are not recovered. The normal plan is cheapest-and-safest first:
    /// mend a badly hurt creature, turn or strike an enemy inside the rival's
    /// sight, call the army home when one is close, conjure gold when the purse
    /// cannot meet two paydays, and finally summon Horny when the mana bar
    /// allows it. Difficulty changes that plan and the cadence (see
    /// [`Difficulty::rival_spell_interval`]). A rival casts at most one spell
    /// per decision.
    fn run_rival_spells(&mut self) {
        if self.rivals.is_empty()
            || self.tick == 0
            || self.tick % self.difficulty.rival_spell_interval() != 0
        {
            return;
        }
        for index in 0..self.rivals.len() {
            if !self.rivals[index].alive() {
                continue;
            }
            let id = self.rivals[index].id;
            let heart = self.rivals[index].heart_at;
            let mana = self.rivals[index].mana;
            let Some(spell) = self.rival_spell_choice(id, heart, mana) else {
                continue;
            };
            self.rivals[index].mana = mana - spell.cost();
            self.rival_cast(id, heart, spell);
        }
    }

    /// The spell a rival would cast with `mana` in hand, if any.
    ///
    /// Difficulty changes the plan, not just the cost: an easy rival only
    /// heals, calls its army home and conjures gold when broke; a normal
    /// rival uses the cautious order below; a hard rival strikes first and
    /// only then heals, then summons Horny before conjuring gold.
    fn rival_spell_choice(&self, side: u8, heart: (i32, i32), mana: u32) -> Option<Spell> {
        // Each Keeper casts from its own spell book: the realm's availability
        // rows are per player, and its library can research more.
        let rival = self.rivals.iter().find(|rival| rival.id == side)?;
        let offered = |spell: Spell| rival.spell_available(spell) && mana >= spell.cost();
        let wounded = self.creatures.iter().any(|creature| {
            creature.owner == side && creature.hp > 0 && creature.hp * 2 < creature.max_hp()
        });
        let target = self.rival_spell_target(side, heart);
        let gold = self
            .rivals
            .iter()
            .find(|rival| rival.id == side)
            .map(|rival| rival.gold)
            .unwrap_or(0);
        let wages: u32 = self
            .creatures
            .iter()
            .filter(|creature| creature.owner == side && creature.hp > 0)
            .fold(0u32, |total, creature| {
                total.saturating_add(creature.kind.pay())
            });
        let broke = gold < wages.saturating_mul(2);
        match self.difficulty {
            Difficulty::Easy => {
                if wounded && offered(Spell::Heal) {
                    return Some(Spell::Heal);
                }
                if target.is_some() && offered(Spell::CallToArms) {
                    return Some(Spell::CallToArms);
                }
                if broke && offered(Spell::CreateGold) {
                    return Some(Spell::CreateGold);
                }
            }
            Difficulty::Normal => {
                if wounded && offered(Spell::Heal) {
                    return Some(Spell::Heal);
                }
                if let Some((hero, _)) = target {
                    if hero && offered(Spell::Turncoat) {
                        return Some(Spell::Turncoat);
                    }
                    if offered(Spell::Thunderbolt) {
                        return Some(Spell::Thunderbolt);
                    }
                    if offered(Spell::CallToArms) {
                        return Some(Spell::CallToArms);
                    }
                }
                if broke && offered(Spell::CreateGold) {
                    return Some(Spell::CreateGold);
                }
                if offered(Spell::SummonHorny) {
                    return Some(Spell::SummonHorny);
                }
            }
            Difficulty::Hard => {
                if let Some((hero, _)) = target {
                    if hero && offered(Spell::Turncoat) {
                        return Some(Spell::Turncoat);
                    }
                    if offered(Spell::Thunderbolt) {
                        return Some(Spell::Thunderbolt);
                    }
                    if offered(Spell::CallToArms) {
                        return Some(Spell::CallToArms);
                    }
                }
                if wounded && offered(Spell::Heal) {
                    return Some(Spell::Heal);
                }
                if offered(Spell::SummonHorny) {
                    return Some(Spell::SummonHorny);
                }
                if broke && offered(Spell::CreateGold) {
                    return Some(Spell::CreateGold);
                }
            }
        }
        None
    }

    /// The nearest hostile thing inside a rival's sight, and whether it is a
    /// hero. Heroes are hostile to every Keeper, so they are candidates too.
    fn rival_spell_target(&self, side: u8, heart: (i32, i32)) -> Option<(bool, (i32, i32))> {
        let mut best: Option<(i32, bool, (i32, i32))> = None;
        for hero in &self.heroes {
            if hero.hp <= 0 {
                continue;
            }
            let distance = (hero.at.0 - heart.0).abs() + (hero.at.1 - heart.1).abs();
            if distance <= RIVAL_SENSE
                && best.map(|(closest, _, _)| distance < closest).unwrap_or(true)
            {
                best = Some((distance, true, hero.at));
            }
        }
        for creature in &self.creatures {
            if creature.owner == side || creature.hp <= 0 {
                continue;
            }
            let distance =
                (creature.at.0 - heart.0).abs() + (creature.at.1 - heart.1).abs();
            if distance <= RIVAL_SENSE
                && best.map(|(closest, _, _)| distance < closest).unwrap_or(true)
            {
                best = Some((distance, false, creature.at));
            }
        }
        best.map(|(_, hero, at)| (hero, at))
    }

    /// Work one chosen spell, with the same effect the human Keeper's cast has.
    fn rival_cast(&mut self, side: u8, heart: (i32, i32), spell: Spell) {
        let name = self
            .rivals
            .iter()
            .find(|rival| rival.id == side)
            .map(|rival| rival.name.clone())
            .unwrap_or_else(|| "The rival".to_string());
        match spell {
            Spell::Heal => {
                let index = self
                    .creatures
                    .iter()
                    .enumerate()
                    .filter(|(_, creature)| {
                        creature.owner == side && creature.hp > 0 && creature.hp < creature.max_hp()
                    })
                    .min_by_key(|(_, creature)| {
                        (creature.hp as i64) * 1000 / creature.max_hp().max(1) as i64
                    })
                    .map(|(index, _)| index);
                if let Some(index) = index {
                    let max = self.creatures[index].max_hp();
                    self.creatures[index].hp = (self.creatures[index].hp + 25_000).min(max);
                    let kind = self.creatures[index].kind.name();
                    self.log(format!("{name} heals a {kind}."));
                }
            }
            Spell::Thunderbolt => {
                if let Some((_, at)) = self.rival_spell_target(side, heart) {
                    if let Some(hero) = self.heroes.iter_mut().find(|hero| hero.at == at) {
                        hero.hp -= 200;
                    } else if let Some(creature) = self
                        .creatures
                        .iter_mut()
                        .find(|creature| creature.at == at && creature.owner != side)
                    {
                        creature.take_damage(200);
                    }
                    self.log(format!("{name} calls down a thunderbolt."));
                }
            }
            Spell::Turncoat => {
                if let Some((true, at)) = self.rival_spell_target(side, heart) {
                    if let Some(index) = self.heroes.iter().position(|hero| hero.at == at) {
                        let hero = self.heroes.remove(index);
                        let kind = creature_for_hero(hero.kind);
                        self.spawn_owned_creature(kind, at, side);
                        self.log(format!(
                            "{name} bends a {} to its service.",
                            hero.kind.name()
                        ));
                    }
                }
            }
            Spell::CallToArms => {
                let ids: Vec<u32> = self
                    .creatures
                    .iter()
                    .filter(|creature| creature.owner == side && creature.hp > 0)
                    .map(|creature| creature.id)
                    .collect();
                for id in ids {
                    let at = self.free_spot(heart);
                    if let Some(creature) = self
                        .creatures
                        .iter_mut()
                        .find(|creature| creature.id == id)
                    {
                        creature.at = at;
                    }
                }
                self.log(format!("{name}'s creatures converge on its heart."));
            }
            Spell::CreateGold => {
                let at = self.free_spot(heart);
                self.add_gold_pile(at, 300);
                self.log(format!("{name} hardens mana into 300 gold at {}, {}.", at.0, at.1));
            }
            Spell::SummonHorny => {
                self.spawn_owned_creature(CreatureKind::Horny, heart, side);
                self.log(format!("{name} summons the Horned Reaper!"));
                self.event(GameEvent::Summon);
            }
            _ => {}
        }
    }

    /// Spawn a creature owned by a computer Keeper rather than the human.
    fn spawn_owned_creature(&mut self, kind: CreatureKind, at: (i32, i32), owner: u8) -> u32 {
        let id = self.spawn_creature(kind, at);
        if let Some(creature) = self.creatures.iter_mut().find(|creature| creature.id == id) {
            creature.owner = owner;
        }
        id
    }

    /// The tiles a rival owns of one room kind.
    fn rival_room_tiles(&self, side: u8, room: RoomKind) -> Vec<(i32, i32)> {
        let tile = room.tile();
        let mut tiles = Vec::new();
        for y in 0..self.grid.height() {
            for x in 0..self.grid.width() {
                if self.grid.get(x, y) == Some(tile) && self.grid.owner(x, y) == side {
                    tiles.push((x, y));
                }
            }
        }
        tiles
    }

    /// Whether a rival may lay a room tile here: open ground it owns or that
    /// nobody has claimed, with no door or trap on it.
    fn rival_buildable(&self, side: u8, at: (i32, i32)) -> bool {
        if !matches!(self.grid.get(at.0, at.1), Some(Tile::Dirt | Tile::Floor)) {
            return false;
        }
        let owner = self.grid.owner(at.0, at.1);
        if owner != 0 && owner != side {
            return false;
        }
        !self.doors.iter().any(|door| door.at == at)
            && !self.traps.iter().any(|trap| trap.at == at)
    }

    /// The tile a rival starts a new room on: the open ground nearest its
    /// heart that touches no other room, so two rooms never merge.
    fn rival_room_site(&self, side: u8, heart: (i32, i32)) -> Option<(i32, i32)> {
        let mut best: Option<(i32, (i32, i32))> = None;
        for y in 0..self.grid.height() {
            for x in 0..self.grid.width() {
                if !self.rival_buildable(side, (x, y)) {
                    continue;
                }
                let distance = (x - heart.0).abs() + (y - heart.1).abs();
                if distance > 12 {
                    continue;
                }
                let neighbours = [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)];
                if neighbours.iter().any(|(nx, ny)| {
                    self.grid
                        .get(*nx, *ny)
                        .map(|tile| tile.room().is_some() || tile == Tile::Heart)
                        .unwrap_or(false)
                }) {
                    continue;
                }
                let open = neighbours
                    .iter()
                    .filter(|(nx, ny)| self.rival_buildable(side, (*nx, *ny)))
                    .count();
                if open < 2 {
                    continue;
                }
                if best.map(|(closest, _)| distance < closest).unwrap_or(true) {
                    best = Some((distance, (x, y)));
                }
            }
        }
        best.map(|(_, at)| at)
    }

    /// The tile a rival adds to a room it already has: the open ground beside
    /// one of its own tiles that lies nearest its heart.
    fn rival_room_expansion(
        &self,
        side: u8,
        room: RoomKind,
        heart: (i32, i32),
    ) -> Option<(i32, i32)> {
        let mut best: Option<(i32, (i32, i32))> = None;
        for (x, y) in self.rival_room_tiles(side, room) {
            for next in [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)] {
                if !self.rival_buildable(side, next) {
                    continue;
                }
                let distance = (next.0 - heart.0).abs() + (next.1 - heart.1).abs();
                if best.map(|(closest, _)| distance < closest).unwrap_or(true) {
                    best = Some((distance, next));
                }
            }
        }
        best.map(|(_, at)| at)
    }

    /// Pay each rival's army from its own treasury.
    ///
    /// `payday` covers the human Keeper; a rival's gold is the `Players.kld`
    /// starting purse plus the port-policy Casino yield. A short treasury costs its
    /// creatures heart, and a creature at zero morale abandons the dungeon.
    fn rival_payday(&mut self) {
        if self.tick % self.payday_interval != 0 || self.rivals.is_empty() {
            return;
        }
        for index in 0..self.rivals.len() {
            let id = self.rivals[index].id;
            let due: u32 = self
                .creatures
                .iter()
                .filter(|creature| creature.owner == id && creature.hp > 0)
                .fold(0u32, |total, creature| {
                    total.saturating_add(creature.kind.pay())
                });
            if due == 0 {
                continue;
            }
            if self.rivals[index].gold >= due {
                self.rivals[index].gold -= due;
                for creature in &mut self.creatures {
                    if creature.owner == id {
                        creature.morale = creature.morale.saturating_add(5).min(100);
                    }
                }
                continue;
            }
            self.rivals[index].gold = 0;
            let mut abandoned = Vec::new();
            let mut angry = Vec::new();
            for creature in &mut self.creatures {
                if creature.owner != id {
                    continue;
                }
                let before = creature.morale;
                creature.morale = before.saturating_sub(25);
                if before > ANGRY_MORALE && creature.morale <= ANGRY_MORALE {
                    angry.push(creature.id);
                }
                if creature.morale == 0 {
                    abandoned.push((creature.id, creature.kind.name()));
                }
            }
            for angry_id in angry {
                self.script_raise(script::Subject::Creature(angry_id), 11);
            }
            for (abandoned_id, _) in &abandoned {
                self.script_raise(script::Subject::Creature(*abandoned_id), 63);
            }
            let ids: Vec<u32> = abandoned.iter().map(|(id, _)| *id).collect();
            self.creatures.retain(|creature| !ids.contains(&creature.id));
            self.log(format!(
                "{} cannot meet its wages; {} creature{} abandon the dungeon.",
                self.rivals[index].name,
                abandoned.len(),
                if abandoned.len() == 1 { "" } else { "s" }
            ));
        }
    }

    /// Computer Keepers hold their dungeon.
    ///
    /// Their creatures are the ones `Things.kld` placed for them plus any
    /// their portal draws. They fight anything of another Keeper that comes
    /// within sight or sets foot on their ground, break doors in the way, and
    /// otherwise stand by their own heart; a researcher instead holds the
    /// library seat `run_creatures` gives it. Gold, rooms and research are the
    /// rival's own and are run by their own passes.
    fn run_rivals(&mut self) {
        // Wild creatures use the same pass but have no heart, so a realm with
        // only wild creatures must still run it.
        let wild = self
            .creatures
            .iter()
            .any(|creature| creature.owner == NEUTRAL_PLAYER);
        if self.rivals.is_empty() && !wild {
            return;
        }
        let keeper = self.keeper_id();
        let mut creatures = std::mem::take(&mut self.creatures);
        let mut heroes = std::mem::take(&mut self.heroes);
        let mut doors = std::mem::take(&mut self.doors);
        let mut grid = std::mem::take(&mut self.grid);
        let hearts: Vec<(u8, (i32, i32))> = self
            .rivals
            .iter()
            .filter(|rival| rival.alive())
            .map(|rival| (rival.id, rival.heart_at))
            .collect();
        // Caster spells read their allies' wounds from a snapshot, as the
        // human pass does; a rival warlock or dark angel casts through the
        // same shipped rows and picker.
        let allies: Vec<(u32, u8, (i32, i32), i32, i32)> = creatures
            .iter()
            .map(|creature| {
                (
                    creature.id,
                    creature.owner,
                    creature.at,
                    creature.hp,
                    creature.max_hp(),
                )
            })
            .collect();

        for index in 0..creatures.len() {
            if !creatures[index].is_rival(keeper) {
                continue;
            }
            // The stun, freeze and cooldown clocks already ran for every
            // creature in `run_creatures` this tick; decrementing them here
            // as well made rival timers run at double speed.
            let owner = creatures[index].owner;
            let at = creatures[index].at;
            // The human Keeper's heart is the mirror of a rival's: a creature
            // of an unallied side standing beside one of its heart tiles
            // strikes it before it looks for guards. The original's damage
            // entry `0x4a98b0` is owner-agnostic — it stores whatever side
            // swung on the heart — so the heart's own rule carries across
            // sides, and a rival's or a wild creature's blow can end the
            // realm the way the Keeper's ends a rival's.
            if !self.script_state.allied(owner, keeper) && keeper_heart_under(&grid, keeper, at) {
                if creatures[index].cooldown == 0 {
                    let damage = creatures[index].damage();
                    self.heart_hp -= damage;
                    creatures[index].cooldown = CREATURE_ATTACK_COOLDOWN;
                    if self.heart_hp <= 0 {
                        self.heart_hp = 0;
                        // The last striker fells it, and that side is the word
                        // the Keeper's `KilledByPlayerId` carries.
                        self.heart_killed_by = Some(owner);
                    }
                }
                continue;
            }
            // Another rival's heart is the same prize the Keeper's creatures
            // chase: a creature of an unallied side strikes it where it
            // stands. The original's heart damage is owner-agnostic, so two
            // computer Keepers that go to war can take each other's realms.
            if let Some(enemy) = rival_heart_under(&grid, &self.rivals, at) {
                let heart_owner = self.rivals[enemy].id;
                if heart_owner != owner && !self.script_state.allied(owner, heart_owner) {
                    if creatures[index].cooldown == 0 {
                        let damage = creatures[index].damage();
                        self.rivals[enemy].heart_hp -= damage;
                        creatures[index].cooldown = CREATURE_ATTACK_COOLDOWN;
                        if self.rivals[enemy].heart_hp <= 0 {
                            self.rivals[enemy].heart_hp = 0;
                            // The last striker is the side that felled it, and
                            // the original stamps exactly that word on the
                            // felled Keeper's `KilledByPlayerId`.
                            self.rivals[enemy].killed_by = Some(owner);
                            let name = self.rivals[enemy].name.clone();
                            self.log(format!("{name}'s dungeon heart is destroyed."));
                        }
                    }
                    continue;
                }
            }
            // The nearest thing that is not its own: a hero or the human
            // Keeper's creature.
            let mut target: Option<((i32, i32), Option<usize>, Option<usize>)> = None;
            let mut nearest = i32::MAX;
            for (slot, hero) in heroes.iter().enumerate() {
                if hero.hp <= 0 {
                    continue;
                }
                let distance = (hero.at.0 - at.0).abs() + (hero.at.1 - at.1).abs();
                if distance < nearest {
                    nearest = distance;
                    target = Some((hero.at, Some(slot), None));
                }
            }
            for (slot, unit) in creatures.iter().enumerate() {
                if unit.hp <= 0 {
                    continue;
                }
                // Another rival is a target too, unless the script allied the
                // two Keepers; the human Keeper is an enemy unless a script
                // allied it as well.
                let hostile = if unit.is_rival(keeper) {
                    unit.owner != owner && !self.script_state.allied(owner, unit.owner)
                } else {
                    !self.script_state.allied(owner, keeper)
                };
                if !hostile {
                    continue;
                }
                let distance = (unit.at.0 - at.0).abs() + (unit.at.1 - at.1).abs();
                if distance < nearest {
                    nearest = distance;
                    target = Some((unit.at, None, Some(slot)));
                }
            }
            if let Some((target_at, hero, unit)) = target {
                // A unit standing on the rival's own ground is an intruder
                // whatever the distance; elsewhere the creature answers at
                // sight.
                let intruding = grid.owner(target_at.0, target_at.1) == owner;
                if nearest <= RIVAL_SENSE || intruding {
                    if nearest <= creatures[index].kind.range() {
                        if creatures[index].cooldown == 0 {
                            let damage = creatures[index].damage();
                            if let Some(slot) = hero {
                                heroes[slot].hp -= damage;
                            }
                            if let Some(slot) = unit {
                                creatures[slot].take_damage(damage);
                            }
                            creatures[index].cooldown = CREATURE_ATTACK_COOLDOWN;
                        }
                    } else if creatures[index].kind != CreatureKind::Imp {
                        // Out of reach: face the intruder and cast through the
                        // same rows and picker the human's creatures use. The
                        // issued cast releases from `tick_creature_clock` on
                        // the slot's own cooldown; this is the port's field AI
                        // choosing to aim, not a recovered priority.
                        let step = (target_at.0 - at.0, target_at.1 - at.1);
                        creatures[index].facing = if step.0.abs() >= step.1.abs() {
                            (step.0.signum(), 0)
                        } else {
                            (0, step.1.signum())
                        };
                        self.cast_creature_spell(&mut creatures[index], &allies, &grid, keeper);
                        if creatures[index].move_cooldown == 0 {
                            if let Some(step) = path_step_for(&grid, &doors, owner, at, target_at)
                            {
                                creatures[index].at = step;
                                creatures[index].move_cooldown =
                                    creatures[index].kind.move_cooldown();
                            } else {
                                break_blocking_door(
                                    &mut creatures[index],
                                    &mut grid,
                                    &mut doors,
                                    owner,
                                    target_at,
                                );
                            }
                        }
                    }
                    continue;
                }
            }
            // Nothing hostile in sight: a caster still runs its shipped rows,
            // which is how a wounded ally in front of it draws a Heal. The
            // picker spends nothing when its cone is empty.
            self.cast_creature_spell(&mut creatures[index], &allies, &grid, keeper);
            // A creature with work holds its post instead of drifting back to
            // the heart; `run_creatures` walks it to the seat or room.
            if matches!(
                creatures[index].job,
                Job::Research | Job::Eat | Job::Sleep | Job::Train
            ) {
                continue;
            }
            // Nothing in sight: stand by the heart the level gave it.
            let Some(heart) = hearts
                .iter()
                .find(|(id, _)| *id == owner)
                .map(|(_, at)| *at)
            else {
                continue;
            };
            if (heart.0 - at.0).abs() + (heart.1 - at.1).abs() > 2
                && creatures[index].move_cooldown == 0
            {
                if let Some(step) = path_step_for(&grid, &doors, owner, at, heart) {
                    creatures[index].at = step;
                    creatures[index].move_cooldown = creatures[index].kind.move_cooldown();
                }
            }
        }

        self.creatures = creatures;
        self.heroes = heroes;
        self.grid = grid;
        self.doors = doors;
    }

    /// Heroes march on the heart, break down doors, and hit what is in reach.
    fn run_heroes(&mut self) {
        let mut heroes = std::mem::take(&mut self.heroes);
        let mut creatures = std::mem::take(&mut self.creatures);
        let mut doors = std::mem::take(&mut self.doors);
        let mut grid = std::mem::take(&mut self.grid);
        // The heroes' dig route, worked out once and reused: walls only ever
        // come down, so a route through them stays good. A hero that needs it
        // walks to the neighbour the field marks closest to the heart.
        let mut dig_field = self.hero_dig_field.take();
        let mut attacked: Vec<u32> = Vec::new();
        for (index, hero) in heroes.iter_mut().enumerate() {
            if hero.cooldown > 0 {
                hero.cooldown -= 1;
            }
            if hero.move_cooldown > 0 {
                hero.move_cooldown -= 1;
            }
            if hero.enraged > 0 {
                hero.enraged -= 1;
            }
            if hero.poison > 0 {
                hero.poison -= 1;
                hero.hp -= 2;
            }
            if hero.slow > 0 {
                hero.slow -= 1;
                // Quarter pace: the shipped Slow clamps the target to a quarter
                // of its base speed, so its movement clock only advances one
                // tick in four.
                let elapsed = SLOW_DURATION - hero.slow;
                if hero.move_cooldown > 0 && elapsed % SLOW_TICKS_PER_STEP != 0 {
                    hero.move_cooldown += 1;
                }
            }
            if hero.sleep > 0 {
                hero.sleep -= 1;
                continue;
            }
            // Frozen heroes cannot move or fight; fearful heroes fall back on
            // their gate.
            if hero.frozen > 0 {
                hero.frozen -= 1;
                continue;
            }
            if hero.fear > 0 || hero.panic >= 3 {
                if hero.fear > 0 {
                    hero.fear -= 1;
                }
                if hero.move_cooldown == 0 {
                    if let Some(step) =
                        path_step_for(&grid, &doors, GOOD_PLAYER, hero.at, self.gate_at)
                    {
                        hero.at = step;
                        hero.move_cooldown = hero.kind.move_cooldown();
                    }
                }
                continue;
            }

            // A spell-casting hero spends its next attack on the shipped slot
            // its level opens. The engine walks the three rows in table order,
            // drops a row whose minimum level is above the caster's, and keeps
            // the last row that passes; the port uses the same rule here, so a
            // level-4 Wizard casts Firebomb and a level-4 Fairy its Lightning.
            // Casting replaces the basic attack for that cycle instead of
            // adding to it, and never runs faster than the hero's normal
            // attack clock.
            if hero.cooldown == 0 {
                if let Some(slot) = hero
                    .kind
                    .spell_slots()
                    .iter()
                    .copied()
                    .rev()
                    .find(|slot| u32::from(slot.level) <= hero.level)
                {
                    let pace = slot.cooldown_ticks().max(ATTACK_COOLDOWN);
                    // Spell strength rides the hero's own statistics. A retail
                    // map places heroes at their shipped level, and the
                    // generated campaign scales the same fields down (or the
                    // boss up), so the ratio keeps both on one scale without a
                    // separate level field.
                    let scale = hero.damage as i64 * 100 / i64::from(hero.kind.damage().max(1));
                    let power = |base: i32| {
                        ((i64::from(base) * scale / 100).max(1)) as i32
                    };
                    if slot.spell.heals() {
                        if hero.hp < hero.max_hp {
                            hero.hp =
                                (hero.hp + power(slot.spell.heal_amount())).min(hero.max_hp);
                            hero.cooldown = pace;
                            continue;
                        }
                    } else if slot.spell.damage() > 0 {
                        let range = hero.kind.range();
                        let target = creatures.iter().position(|creature| {
                            creature.hp > 0
                                && (creature.at.0 - hero.at.0).abs()
                                    + (creature.at.1 - hero.at.1).abs()
                                    <= range
                        });
                        if let Some(index) = target {
                            creatures[index].take_damage(power(slot.spell.damage()));
                            hero.cooldown = pace;
                            continue;
                        }
                    }
                }
            }

            let adjacent = creatures.iter().position(|creature| {
                creature.hp > 0
                    && (creature.at.0 - hero.at.0).abs() + (creature.at.1 - hero.at.1).abs() <= 1
            });
            if let Some(index) = adjacent {
                if hero.cooldown == 0 {
                    creatures[index].take_damage(hero.damage_now());
                    hero.cooldown = ATTACK_COOLDOWN;
                    self.script_state.creatures_attacked =
                        self.script_state.creatures_attacked.saturating_add(1);
                    attacked.push(creatures[index].id);
                }
                continue;
            }

            let range = hero.kind.range();
            if range > 1 {
                let in_range = creatures.iter().position(|creature| {
                    creature.hp > 0
                        && (creature.at.0 - hero.at.0).abs()
                            + (creature.at.1 - hero.at.1).abs()
                            <= range
                });
                if let Some(index) = in_range {
                    if hero.cooldown == 0 {
                        creatures[index].take_damage(hero.damage_now());
                        hero.cooldown = ATTACK_COOLDOWN;
                    }
                    continue;
                }
            }

            // A Thief is after the gold before the heart: the level that
            // introduces him says he will steal the Keeper's gold. The port's
            // bank is a number rather than a roomful of chests, so the loose
            // piles a level exposes as things are what he carries off, at the
            // pile's own shipped amount. A pile he cannot reach falls through
            // to the heart. The theft raises "Creature Steals" (kind 13) on
            // the thief's own tree, the event hook the original's thing layer
            // runs for a thief that takes something.
            if hero.kind == HeroKind::Thief {
                let adjacent_loot = self.gold_piles.iter().position(|pile| {
                    pile.amount > 0
                        && (pile.at.0 - hero.at.0).abs() + (pile.at.1 - hero.at.1).abs() <= 1
                });
                if let Some(index) = adjacent_loot {
                    if hero.cooldown == 0 {
                        let pile = self.gold_piles.remove(index);
                        self.log(&format!("A thief makes off with {} gold.", pile.amount));
                        self.script_raise(script::Subject::Hero(hero.id), 13);
                        hero.cooldown = ATTACK_COOLDOWN;
                    }
                    continue;
                }
                if hero.move_cooldown == 0 {
                    let target = self
                        .gold_piles
                        .iter()
                        .filter(|pile| pile.amount > 0)
                        .min_by_key(|pile| {
                            (pile.at.0 - hero.at.0).abs() + (pile.at.1 - hero.at.1).abs()
                        })
                        .map(|pile| pile.at);
                    if let Some(at) = target {
                        if let Some(step) =
                            path_step_for(&grid, &doors, GOOD_PLAYER, hero.at, at)
                        {
                            hero.at = step;
                            hero.move_cooldown = hero.kind.move_cooldown();
                            continue;
                        }
                    }
                }
            }

            // Placed heroes hold their posts until the realm calls the wave
            // their slice is released with. The original releases each party
            // from a map script, and without that stand-in the whole garrison
            // storms the heart on the opening tick. They still fight anything
            // that comes within reach, because the attack checks above run
            // first.
            // The Lord of the Land and whoever carries the Portal Gem are
            // the realm's prize and wait for its last wave. The original
            // keeps both in the hero dungeon behind a script; without this a
            // placed knight walked into the dungeon with the Gem on wave one,
            // and level 6 was over at tick 1805 with nine waves unspent.
            if self.waves_spawned < self.waves_total
                && (hero.boss
                    || self
                        .gem_carriers
                        .contains(&script::Subject::Creature(hero.id)))
            {
                continue;
            }
            if !self.hero_released(index) {
                continue;
            }

            let heart_distance =
                (self.heart_at.0 - hero.at.0).abs() + (self.heart_at.1 - hero.at.1).abs();
            if heart_distance <= 1 {
                if hero.cooldown == 0 {
                    self.heart_hp -= hero.damage_now();
                    hero.cooldown = ATTACK_COOLDOWN;
                    if self.heart_hp <= 0 {
                        self.heart_hp = 0;
                        // The heroes' blow fells the heart, so the Keeper's
                        // `KilledByPlayerId` names the good player.
                        self.heart_killed_by = Some(GOOD_PLAYER);
                    }
                }
                continue;
            }

            if hero.move_cooldown == 0 {
                // The road to the heart first, then the nearest door of the
                // Keeper's, and only when neither can be walked does the hero
                // break its own way in. The door leg has to fall through as
                // well: level 10 has doors the heroes can see and cannot
                // reach, and a hero that stopped at "there is a door" stood
                // at the water's edge for 17 000 ticks with the heart
                // untouched while 187 of them queued behind.
                let mut moved = false;
                if let Some(step) =
                    path_step_for(&grid, &doors, GOOD_PLAYER, hero.at, self.heart_at)
                {
                    hero.at = step;
                    hero.move_cooldown = hero.kind.move_cooldown();
                    moved = true;
                }
                if !moved {
                    if let Some(index) = nearest_door_index(&doors, hero.at, GOOD_PLAYER) {
                        let door_at = doors[index].at;
                        let distance =
                            (door_at.0 - hero.at.0).abs() + (door_at.1 - hero.at.1).abs();
                        if distance <= 1 {
                            if hero.cooldown == 0 {
                                doors[index].hp -= hero.damage_now().max(5);
                                hero.cooldown = ATTACK_COOLDOWN;
                                if doors[index].kind == DoorKind::Magic
                                    && doors[index].retaliate == 0
                                {
                                    hero.hp -= MAGIC_DOOR_DAMAGE;
                                    doors[index].retaliate = MAGIC_DOOR_RECHARGE;
                                }
                                if doors[index].hp <= 0 {
                                    grid.set(door_at.0, door_at.1, Tile::Floor);
                                    self.log("A door splinters.");
                                }
                            }
                            moved = true;
                        } else if let Some(step) =
                            path_step_for(&grid, &doors, GOOD_PLAYER, hero.at, door_at)
                        {
                            hero.at = step;
                            hero.move_cooldown = hero.kind.move_cooldown();
                            moved = true;
                        }
                    }
                }
                if !moved {
                    // No road and no door: the hero breaks the rock in its
                    // way. A Keeper who walls the gate off would otherwise
                    // stall the realm forever. The original's heroes tunnel
                    // into a sealed dungeon, so this is the port's stand-in,
                    // and it only runs when the ordinary path fails. It uses
                    // the same [`DIG_WORK_SCALE`] the imps do, or a hero would
                    // spend an hour on one tile and the realm would stall all
                    // the same.
                    let damage = (hero.damage_now().max(5) as u32 * u32::from(DIG_WORK_SCALE))
                        .min(u32::from(u16::MAX)) as u16;
                    let field = dig_field
                        .get_or_insert_with(|| hero_dig_field(&grid, self.heart_at));
                    if let Some(at) = hero_route_step(&mut grid, field, hero.at, damage) {
                        hero.at = at;
                        hero.move_cooldown = hero.kind.move_cooldown();
                    } else {
                        hero.cooldown = ATTACK_COOLDOWN;
                    }
                }
            }
        }

        doors.retain(|door| door.hp > 0);
        self.grid = grid;
        self.doors = doors;
        self.heroes = heroes;
        self.creatures = creatures;
        self.hero_dig_field = dig_field;
        // Kind 6 is raised on the creature a hero struck, once the taken
        // lists are back in the world.
        for id in attacked {
            self.script_raise(script::Subject::Creature(id), 6);
        }
    }

    fn run_traps(&mut self) {
        if self.traps.is_empty() {
            return;
        }
        let keeper = self.keeper_id();
        let mut traps = std::mem::take(&mut self.traps);
        let mut heroes = std::mem::take(&mut self.heroes);
        let mut creatures = std::mem::take(&mut self.creatures);
        let mut boulders = std::mem::take(&mut self.rolling_boulders);
        let mut logs = Vec::new();
        let mut newly_afraid: Vec<script::Subject> = Vec::new();
        // Traps a trigger has set off, by index in `traps`, and the tile the
        // trigger caught its intruder on. Every trap in the chain fires at
        // that target, as the manual describes.
        let mut pending: Vec<(usize, (i32, i32))> = Vec::new();

        for index in 0..traps.len() {
            if traps[index].charges == 0 {
                continue;
            }
            let kind = traps[index].kind;
            let at = traps[index].at;
            let owner = traps[index].owner;
            // A sentry shoots the nearest intruder in range rather than
            // waiting for it to step on the trap, and then needs to recharge
            // before it can fire again.
            if kind == TrapKind::Sentry {
                if traps[index].cooldown > 0 {
                    continue;
                }
                if !fire_sentry(at, owner, keeper, &mut heroes, &mut creatures) {
                    continue;
                }
                logs.push("A sentry bolt cracks out.");
                traps[index].cooldown = SENTRY_COOLDOWN;
                traps[index].charges -= 1;
                continue;
            }
            // A guard post never fires: it watches its sphere and warns the
            // defenders, who answer in `run_creatures`.
            if kind == TrapKind::GuardPost {
                if traps[index].cooldown > 0 {
                    continue;
                }
                let spotted = if owner == keeper {
                    heroes.iter().any(|hero| {
                        hero.hp > 0
                            && (hero.at.0 - at.0).abs() + (hero.at.1 - at.1).abs()
                                <= GUARD_POST_RADIUS
                    })
                } else {
                    // A post watches the other side, never its owner's own
                    // creatures, so a rival's post does not alarm itself.
                    creatures.iter().any(|creature| {
                        creature.hp > 0
                            && creature_side(creature, keeper) != owner
                            && (creature.at.0 - at.0).abs() + (creature.at.1 - at.1).abs()
                                <= GUARD_POST_RADIUS
                    })
                };
                if !spotted {
                    continue;
                }
                logs.push("A guard post spots an intruder and raises the alarm.");
                traps[index].cooldown = GUARD_POST_ALERT_TIME;
                continue;
            }
            // A trigger has no effect of its own: it sets off the trap on the
            // next tile, as the manual describes, and that trap may be another
            // trigger, so a line of them walks the chain along.
            if kind == TrapKind::Trigger {
                let Some(target) = intruder_at(at, owner, keeper, &heroes, &creatures) else {
                    continue;
                };
                if activate_neighbours(&traps, index, owner, target, &mut pending) == 0 {
                    continue;
                }
                logs.push("A trigger trap sets off the trap beside it.");
                traps[index].charges -= 1;
                continue;
            }
            // A trap fires only for the other side: the Keeper's traps are set
            // against heroes, and every other player's against the Keeper's
            // creatures. A rival Keeper's trap fires for both.
            if fire_trap_effect(
                kind,
                at,
                owner,
                keeper,
                &mut heroes,
                &mut creatures,
                &mut newly_afraid,
                &mut boulders,
                &mut logs,
            ) {
                traps[index].charges -= 1;
            }
        }

        // A trigger's chain. Each activation spends a charge, so the walk
        // always ends even when two triggers face each other.
        while let Some((index, target)) = pending.pop() {
            if traps[index].charges == 0 {
                continue;
            }
            let kind = traps[index].kind;
            let at = traps[index].at;
            let owner = traps[index].owner;
            match kind {
                TrapKind::Trigger => {
                    activate_neighbours(&traps, index, owner, target, &mut pending);
                    logs.push("A trigger trap sets off the trap beside it.");
                }
                TrapKind::Sentry => {
                    if fire_sentry(at, owner, keeper, &mut heroes, &mut creatures) {
                        logs.push("A sentry bolt cracks out.");
                    }
                    traps[index].cooldown = SENTRY_COOLDOWN;
                }
                TrapKind::GuardPost => {
                    // A guard post never fires; a trigger beside one merely
                    // rouses it early.
                    traps[index].cooldown = 0;
                    continue;
                }
                _ => {
                    // A triggered trap fires at the intruder the trigger
                    // caught, not at its own empty tile.
                    fire_trap_effect(
                        kind,
                        target,
                        owner,
                        keeper,
                        &mut heroes,
                        &mut creatures,
                        &mut newly_afraid,
                        &mut boulders,
                        &mut logs,
                    );
                }
            }
            traps[index].charges -= 1;
        }

        traps.retain(|trap| trap.charges > 0);
        self.script_state.creatures_afraid = self
            .script_state
            .creatures_afraid
            .saturating_add(newly_afraid.len() as u32);
        self.heroes = heroes;
        self.creatures = creatures;
        self.traps = traps;
        self.rolling_boulders = boulders;
        // Kind 12 is raised on each victim's own tree, now that the lists are
        // back in the world and the actions can address them by id.
        for subject in newly_afraid {
            self.script_raise(subject, 12);
        }
        for line in logs {
            self.log(line);
        }
    }

    /// Whether a rolling boulder treats `cell` as a wall.
    ///
    /// `0x44C760` reports a cell blocked when its terrain carries the first
    /// flag bit (the impenetrable rock rows), when a door occupies it fully,
    /// or when a large thing stands there. The port has no door open/closed
    /// state, so a door tile blocks; rock blocks and the map edge does.
    /// Water and lava do not: the boulder rolls on and wears instead.
    fn boulder_cell_blocked(&self, cell: (i32, i32)) -> bool {
        match self.grid.get(cell.0, cell.1) {
            Some(Tile::Rock) => true,
            Some(Tile::Door) => true,
            Some(_) => false,
            None => true,
        }
    }

    /// One tick of every rolling boulder, the state-17 handler `0x4983D0`.
    fn run_boulders(&mut self) {
        if self.rolling_boulders.is_empty() {
            return;
        }
        let keeper = self.keeper_id();
        let mut boulders = std::mem::take(&mut self.rolling_boulders);
        let mut logs: Vec<&'static str> = Vec::new();
        for boulder in boulders.iter_mut() {
            let health = boulder.health;
            if health <= 0 {
                continue;
            }
            // `0x498110`: the ground under the boulder wears it every tick.
            // Water and lava are the shipped `Terrain.kwd` bits; Portal,
            // Temple and Combat Pit are the room kinds 3, 0xD and 0x10 the
            // occupant test names (kind = `Rooms.kwd` row + 1). The original
            // asks for the boulder to be within 0x1000 of that occupant's
            // shape, which the port cannot express per tile, so any tile of
            // those rooms wears it.
            match self.grid.get(boulder.at.0, boulder.at.1) {
                Some(Tile::Water) => boulder.wear += health / 10,
                Some(Tile::Lava) => boulder.wear += health / 6,
                Some(Tile::Portal)
                | Some(Tile::ClaimedPortal)
                | Some(Tile::Temple)
                | Some(Tile::CombatPit) => boulder.wear += health / 3,
                _ => {}
            }
            if boulder.wear >= health {
                logs.push("A boulder grinds to a halt and shatters.");
                continue;
            }
            // `0x497E70`: speed is variable 158 blended with the wear through
            // variable 160 (50), so it falls from 1228 to 614 at the break.
            let speed = BOULDER_SPEED * (2 * health - boulder.wear) / (2 * health);
            boulder.step += speed;
            while boulder.step >= TILE_UNITS {
                boulder.step -= TILE_UNITS;
                let ahead = (boulder.at.0 + boulder.dir.0, boulder.at.1 + boulder.dir.1);
                if self.boulder_cell_blocked(ahead) {
                    // The turn helpers `0x497610`/`0x4977E0`/`0x497270`/
                    // `0x497440`: both perpendicular cells open reverses the
                    // boulder, one open turns into it, and neither leaves it
                    // nowhere to go - the original picks a random
                    // perpendicular there, while the port shatters it so a
                    // boulder can never stall forever.
                    let dir = boulder.dir;
                    let left = (-dir.1, dir.0);
                    let right = (dir.1, -dir.0);
                    let open = |offset: (i32, i32)| {
                        !self.boulder_cell_blocked((boulder.at.0 + offset.0, boulder.at.1 + offset.1))
                    };
                    let (left_open, right_open) = (open(left), open(right));
                    let behind_open = open((-dir.0, -dir.1));
                    boulder.dir = if left_open && right_open {
                        (-dir.0, -dir.1)
                    } else if left_open {
                        left
                    } else if right_open {
                        right
                    } else if behind_open {
                        (-dir.0, -dir.1)
                    } else {
                        boulder.wear = health;
                        logs.push("A boulder shatters against the wall it cannot pass.");
                        break;
                    };
                    // Each turn adds health/10 of wear and shouts
                    // `(0x14, 0x32, owner, 0x0A)`.
                    boulder.wear += health / 10;
                    if boulder.wear >= health {
                        logs.push("A boulder grinds to a halt and shatters.");
                        break;
                    }
                    continue;
                }
                boulder.at = ahead;
                // `0x4979B0`: the thing on the tile is hit for its own maximum
                // health (`def+0x91`), which is why a contact is lethal, and
                // the boulder wears by the same amount.
                if boulder.owner != GOOD_PLAYER {
                    for hero in self
                        .heroes
                        .iter_mut()
                        .filter(|hero| hero.hp > 0 && hero.at == ahead)
                    {
                        let hit = hero.max_hp.min((health - boulder.wear).max(0));
                        hero.hp = (hero.hp - hit).max(0);
                        boulder.wear += hit;
                    }
                }
                for creature in self.creatures.iter_mut().filter(|creature| {
                    creature.hp > 0
                        && creature.at == ahead
                        && creature_side(creature, keeper) != boulder.owner
                }) {
                    let hit = creature.max_hp().min((health - boulder.wear).max(0));
                    creature.take_damage(hit);
                    boulder.wear += hit;
                }
                if boulder.wear >= health {
                    logs.push("A boulder shatters against what it struck.");
                    break;
                }
            }
        }
        boulders.retain(|boulder| boulder.wear < boulder.health);
        self.rolling_boulders = boulders;
        for line in logs {
            self.log(line);
        }
    }

    fn run_prisoners(&mut self) {
        if self.prisoners.is_empty() {
            return;
        }
        let has_prison = self.room_count(RoomKind::Prison) > 0;
        let torture = self.room_count(RoomKind::TortureChamber) > 0;
        if !has_prison && !torture {
            return;
        }
        if self.tick % 120 != 0 {
            return;
        }

        let steps = if torture { 2 } else { 1 };
        let mut converted = Vec::new();
        for (index, prisoner) in self.prisoners.iter_mut().enumerate() {
            // A captive standing on a temple tile is waiting as an offering,
            // not turning into a skeleton.
            if matches!(
                self.grid.get(prisoner.at.0, prisoner.at.1),
                Some(Tile::Temple)
            ) {
                continue;
            }
            prisoner.progress = prisoner.progress.saturating_add(steps);
            if prisoner.progress >= 3 {
                converted.push(index);
            }
        }
        if torture {
            self.script_state.creatures_tortured = self
                .script_state
                .creatures_tortured
                .saturating_add(converted.len() as u32);
        }

        for index in converted.into_iter().rev() {
            let prisoner = self.prisoners.remove(index);
            let id = self.spawn_creature(CreatureKind::Skeleton, prisoner.at);
            // A broken prisoner is a converted creature, so kind 9 runs on the
            // new creature's own tree the way the original's conversion does.
            self.script_raise(script::Subject::Creature(id), 9);
            if torture {
                self.mana = (self.mana + 2_500).min(self.mana_max);
                self.log(format!(
                    "A {} breaks under torture and rises as a skeleton.",
                    prisoner.kind.name()
                ));
            } else {
                self.log(format!(
                    "A captive {} turns, and joins your dungeon as a skeleton.",
                    prisoner.kind.name()
                ));
            }
        }
    }

    fn cleanup(&mut self) {
        let capacity =
            self.room_count(RoomKind::Prison) + self.room_count(RoomKind::TortureChamber);
        let mut gold_gain = 0u32;

        let mut survivors = Vec::with_capacity(self.heroes.len());
        let mut dying_heroes = Vec::new();
        let mut captured_heroes = Vec::new();
        for hero in std::mem::take(&mut self.heroes) {
            if hero.hp > 0 {
                survivors.push(hero);
                continue;
            }
            dying_heroes.push(hero.id);
            if self
                .gem_carriers
                .remove(&script::Subject::Hero(hero.id))
            {
                self.gem_claimed = true;
                self.log(format!(
                    "A {} falls with the Portal Gem.",
                    hero.kind.name()
                ));
            }
            if hero.boss {
                self.boss_slain = true;
                self.gem_claimed = true;
                self.log(format!(
                    "{} falls. Horny seizes the Portal Gem!",
                    self.boss_name()
                ));
                gold_gain = gold_gain.saturating_add(hero.bounty);
                self.heroes_slain += 1;
                self.score = self
                    .score
                    .saturating_add(hero.bounty * 20 + self.level * 100);
                self.note_party_casualty(hero.id, false);
                self.event(GameEvent::HeroFell);
            } else if hero.kind != HeroKind::Chicken
                && self.prisoners.len() < capacity
                && self.rng.percent() < 45
            {
                self.prisoners.push(Prisoner {
                    kind: hero.kind,
                    at: hero.at,
                    progress: 0,
                });
                captured_heroes.push(hero.id);
                self.note_party_casualty(hero.id, true);
                self.log(format!(
                    "A {} is dragged off to the prison.",
                    hero.kind.name()
                ));
            } else {
                gold_gain = gold_gain.saturating_add(hero.bounty);
                self.heroes_slain += 1;
                self.score = self
                    .score
                    .saturating_add(hero.bounty * 10 + self.waves_spawned * 5);
                self.note_party_casualty(hero.id, false);
                self.event(GameEvent::HeroFell);
                self.log(format!("A {} falls.", hero.kind.name()));
            }
        }
        self.heroes = survivors;
        // Kind 16 is raised on the dying thing's own tree, as the original's
        // death path does at `0x483d4d`.
        for id in dying_heroes {
            self.script_raise(script::Subject::Hero(id), 16);
        }
        // A captured hero is an imprisoned thing, so kind 7 `Imprisoned`
        // runs on its own tree (`0x476464`).
        for id in captured_heroes {
            self.script_raise(script::Subject::Hero(id), 7);
        }
        if gold_gain > 0 {
            self.gold = self.gold.saturating_add(gold_gain);
            self.log(format!("The dungeon collects {gold_gain} gold in bounty."));
        }

        // A fallen Keeper's army dies with its heart, as the original's does
        // when a dungeon is razed.
        for rival in &self.rivals {
            if rival.alive() {
                continue;
            }
            for creature in &mut self.creatures {
                if creature.owner == rival.id {
                    creature.hp = 0;
                }
            }
        }
        let keeper = self.keeper_id();
        let mut yours = 0u32;
        let mut theirs = 0u32;
        for creature in &self.creatures {
            if creature.hp > 0 {
                continue;
            }
            if creature.is_rival(keeper) {
                theirs += 1;
            } else {
                yours += 1;
            }
        }
        let fallen: Vec<(u32, &'static str)> = self
            .creatures
            .iter()
            .filter(|creature| creature.hp <= 0)
            .map(|creature| (creature.id, creature.kind.name()))
            .collect();
        for (id, name) in fallen {
            self.script_raise(script::Subject::Creature(id), 16);
            self.script_raise(script::Subject::Creature(id), 4);
            if self
                .gem_carriers
                .remove(&script::Subject::Creature(id))
            {
                self.gem_claimed = true;
                self.log(format!("A {name} falls with the Portal Gem."));
            }
        }
        self.creatures.retain(|creature| creature.hp > 0);
        if yours > 0 {
            self.script_state.creatures_killed = self.script_state.creatures_killed.saturating_add(yours);
            self.script_state.creatures_dying = self.script_state.creatures_dying.saturating_add(yours);
            self.log("One of your creatures has been slain.");
        }
        if theirs > 0 {
            self.log("A rival Keeper's creature falls.");
        }
    }

    fn check_outcome(&mut self) {
        let rivals_fallen =
            !self.rivals.is_empty() && self.rivals.iter().all(|rival| !rival.alive());
        if self.heart_hp <= 0 {
            self.heart_hp = 0;
            self.outcome = Some(Outcome::Defeat);
            self.event(GameEvent::Defeat);
            // The original stamps the heart's last attacker on its owner as
            // `KilledByPlayerId`, so the defeat can name the side that took
            // the realm.
            let message = match self.heart_killed_by {
                Some(GOOD_PLAYER) => {
                    "The heroes break your dungeon heart. Defeat.".to_string()
                }
                Some(side) => match self.rivals.iter().find(|rival| rival.id == side) {
                    Some(rival) => format!(
                        "{}'s creatures break your dungeon heart. Defeat.",
                        rival.name
                    ),
                    None => "Your dungeon heart is destroyed. Defeat.".to_string(),
                },
                None => "Your dungeon heart is destroyed. Defeat.".to_string(),
            };
            self.log(message);
        } else if rivals_fallen && !self.campaign {
            // Razing the last rival's heart ends a skirmish map, where the
            // Keepers are the whole contest. A campaign realm's goal is its
            // Portal Gem: the hero waves keep coming whether or not a rival
            // falls, and playtests showed a realm declaring itself won at
            // tick 957 because a rival's heart had been chewed down while the
            // player's own objective was untouched.
            self.outcome = Some(Outcome::Victory);
            self.score = self.score.saturating_add(1000 * (self.level + 1));
            self.event(GameEvent::Victory);
            self.log("Every rival Keeper's heart is rubble. The realm is yours.");
        } else if self.campaign
            && (self.boss_slain
                || (self.waves_spawned >= self.waves_total && self.heroes.is_empty()))
        {
            self.outcome = Some(Outcome::Victory);
            self.score = self.score.saturating_add(1000 * (self.level + 1));
            self.event(GameEvent::Victory);
            if self.level + 1 >= CAMPAIGN_LEVELS {
                self.campaign_complete = true;
                self.log(
                    "King Reginald is dead. All twenty Portal Gems are yours. Campaign complete!",
                );
            } else {
                self.log("The Portal Gem is claimed. Your dungeon endures. Victory!");
            }
        }
    }

    /// Short status line.
    pub fn status(&self) -> String {
        let realm = if self.campaign {
            format!("level {}/{}", self.level + 1, CAMPAIGN_LEVELS)
        } else {
            self.level_name().to_string()
        };
        let gems = if self.campaign {
            format!("  gems {}/{}", self.portal_gems(), CAMPAIGN_LEVELS)
        } else {
            String::new()
        };
        let waves = if self.campaign {
            format!(
                "  wave {}/{}",
                self.waves_spawned.min(self.waves_total),
                self.waves_total
            )
        } else {
            String::new()
        };
        format!(
            "tick {:>5}  {realm}{gems}  gold {:>5}  mana {:>4}  research {:>3}  workshop {:>3}  heart {:>4}/{}  creatures {}  heroes {}{waves}",
            self.tick,
            self.gold,
            self.mana,
            self.research,
            self.manufacturing,
            self.heart_hp,
            self.heart_max,
            self.creatures.len(),
            self.heroes.len()
        )
    }

    /// Count of tiles of a kind.
    pub fn tile_count(&self, tile: Tile) -> usize {
        self.grid.count(tile)
    }

    /// Stable hash of the whole state.
    pub fn state_hash(&self) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |value: u64| {
            hash ^= value;
            hash = hash.wrapping_mul(0x100_0000_01b3);
        };
        mix(self.level as u64);
        mix(self.tick);
        mix(self.gold as u64);
        mix(self.mana as u64);
        mix(self.research as u64);
        mix(self.research_step as u64);
        mix(self.research_progress as u64);
        for room in &self.available_rooms {
            mix(*room as u64 + 1);
        }
        mix(self.heart_hp as u64);
        mix(self.waves_spawned as u64);
        mix(self.waves_total as u64);
        mix(self.heroes_slain as u64);
        mix(self.gem_claimed as u64);
        for carrier in &self.gem_carriers {
            match carrier {
                script::Subject::Creature(id) => mix(*id as u64 + 1),
                script::Subject::Hero(id) => mix(*id as u64 + 0x1_0000_0000),
                script::Subject::ActionPoint(_) | script::Subject::Player(_) => {}
            }
        }
        mix(self.boss_slain as u64);
        mix(self.portal_arrivals as u64);
        for (record, count) in &self.script_state.keeper_spells_cast {
            mix(*record as u64);
            mix(*count as u64);
        }
        for ((kind, id), count) in &self.script_state.gui_buttons {
            mix(*kind as u64);
            mix(*id as u64);
            mix(*count as u64);
        }
        for (x, y) in &self.dig_orders {
            mix(*x as u64);
            mix(*y as u64);
        }
        mix(self.next_id as u64);
        mix(self.rng.0);
        for tile in self.grid.tiles() {
            mix(*tile as u64 + 1);
        }
        for wall in self.grid.walls() {
            mix(*wall as u64);
        }
        for creature in &self.creatures {
            mix(creature.id as u64);
            mix(creature.kind as u64);
            mix(creature.at.0 as u64);
            mix(creature.at.1 as u64);
            mix(creature.hp as u64);
            mix(creature.xp as u64);
            mix(creature.kills as u64);
            mix(creature.hunger as u64);
            mix(creature.fatigue as u64);
            mix(creature.job as u64);
            mix(creature.stun as u64);
            mix(creature.frozen as u64);
            mix(creature.morale as u64);
            mix(creature.fear as u64);
            mix(creature.purse as u64);
            mix(creature.sacrificing as u64);
            mix(creature.owner as u64);
        }
        for bird in &self.chickens {
            mix(bird.id as u64);
            mix(bird.owner as u64);
            mix(bird.at.0 as u64);
            mix(bird.at.1 as u64);
        }
        for (side, stamp) in &self.hatchery_last {
            mix(*side as u64);
            mix(*stamp);
        }
        for (at, walk) in &self.portal_walks {
            mix(at.0 as u64);
            mix(at.1 as u64);
            mix(walk.stamp);
            mix(walk.admitted as u64);
        }
        for rival in &self.rivals {
            mix(rival.id as u64);
            mix(rival.gold as u64);
            mix(rival.mana as u64);
            mix(rival.personality as u64);
            mix(rival.heart_at.0 as u64);
            mix(rival.heart_at.1 as u64);
            mix(rival.heart_hp as u64);
            mix(rival.heart_max as u64);
            mix(rival.roster_next as u64);
            mix(rival.roster.len() as u64);
            for kind in &rival.roster {
                mix(*kind as u64);
            }
            for (at, walk) in &rival.portal_walks {
                mix(at.0 as u64);
                mix(at.1 as u64);
                mix(walk.stamp);
                mix(walk.admitted as u64);
            }
        }
        for hero in &self.heroes {
            mix(hero.id as u64);
            mix(hero.kind as u64);
            mix(hero.at.0 as u64);
            mix(hero.at.1 as u64);
            mix(hero.hp as u64);
            mix(hero.max_hp as u64);
            mix(hero.boss as u64);
            mix(hero.damage as u64);
            mix(hero.enraged as u64);
            mix(hero.poison as u64);
            mix(hero.frozen as u64);
            mix(hero.fear as u64);
        }
        for trap in &self.traps {
            mix(trap.at.0 as u64);
            mix(trap.at.1 as u64);
            mix(trap.kind as u64);
            mix(trap.charges as u64);
            mix(trap.owner as u64);
            mix(trap.cooldown as u64);
        }
        for door in &self.doors {
            mix(door.at.0 as u64);
            mix(door.at.1 as u64);
            mix(door.kind as u64);
            mix(door.hp as u64);
            mix(door.owner as u64);
            mix(door.retaliate as u64);
        }
        for pile in &self.gold_piles {
            mix(pile.at.0 as u64);
            mix(pile.at.1 as u64);
            mix(pile.amount as u64);
        }
        for gem in &self.portal_gems {
            mix(gem.at.0 as u64);
            mix(gem.at.1 as u64);
            mix(gem.owner as u64);
        }
        for loose in &self.crates {
            mix(loose.at.0 as u64);
            mix(loose.at.1 as u64);
            let (slot, kind) = match loose.contents {
                CrateKind::Trap(kind) => (1u64, kind as u64),
                CrateKind::Door(kind) => (2u64, kind as u64),
            };
            mix(slot);
            mix(kind);
        }
        for spare in &self.spares {
            let (slot, kind) = match spare {
                CrateKind::Trap(kind) => (1u64, *kind as u64),
                CrateKind::Door(kind) => (2u64, *kind as u64),
            };
            mix(slot);
            mix(kind);
        }
        for prisoner in &self.prisoners {
            mix(prisoner.kind as u64);
            mix(prisoner.at.0 as u64);
            mix(prisoner.at.1 as u64);
            mix(prisoner.progress as u64);
        }
        hash
    }

    // -----------------------------------------------------------------------
    // Save and load
    // -----------------------------------------------------------------------

    /// Serialise the whole game to a portable text format.
    pub fn save_text(&self) -> String {
        let mut out = String::new();
        out.push_str("freedkii-save 58\n");
        out.push_str(&format!("curves{}\n", self.curves.save_words()));
        out.push_str(&format!("level {}\n", self.level));
        out.push_str(&format!("map_part {}\n", self.map_part));
        if let Some(code) = &self.level_code {
            out.push_str(&format!("level_code {code}\n"));
        }
        out.push_str(&format!("campaign {}\n", self.campaign as u8));
        if let Some(name) = &self.map_name {
            out.push_str(&format!("map_name {name}\n"));
        }
        out.push_str(&format!("difficulty {}\n", self.difficulty.token()));
        out.push_str(&format!("score {}\n", self.score));
        out.push_str(&format!("seed {}\n", self.seed));
        out.push_str(&format!("tick {}\n", self.tick));
        out.push_str(&format!("gold {}\n", self.gold));
        out.push_str(&format!("gold_mined {}\n", self.gold_mined));
        out.push_str(&format!("mana {}\n", self.mana));
        out.push_str(&format!("mana_max {}\n", self.mana_max));
        out.push_str(&format!("payday {}\n", self.payday_interval));
        out.push_str(&format!("special_gold {}\n", self.special_gold));
        out.push_str(&format!("spell_cone {}\n", self.spell_cone));
        out.push_str("flags");
        for flag in self.script_state.flags {
            out.push_str(&format!(" {flag}"));
        }
        out.push('\n');
        out.push_str("timers");
        for timer in self.script_state.timers {
            out.push_str(&format!(" {timer}"));
        }
        out.push('\n');
        out.push_str("script_fired");
        for (id, count) in &self.script_state.fired {
            out.push_str(&format!(" {id}:{count}"));
        }
        out.push('\n');
        out.push_str(&format!(
            "script_events {} {} {} {} {} {} {} {} {} {}\n",
            self.script_state.creatures_attacked,
            self.script_state.creatures_killed,
            self.script_state.creatures_created,
            self.script_state.creatures_dying,
            self.script_state.creatures_tortured,
            self.script_state.slaps,
            self.script_state.creatures_picked_up,
            self.script_state.creatures_dropped,
            self.script_state.creatures_afraid,
            self.script_state.walls_breached
        ));
        out.push_str(&format!(
            "script_transition {}\n",
            u8::from(self.script_state.transition_ended)
        ));
        out.push_str(&format!(
            "script_widescreen {}\n",
            u8::from(self.script_state.widescreen)
        ));
        out.push_str(&format!("script_slap_limit {}\n", self.script_state.slap_limit));
        out.push_str("script_alliances");
        for (a, b) in &self.script_state.alliances {
            out.push_str(&format!(" {a}:{b}"));
        }
        out.push('\n');
        out.push_str("script_objective_marks");
        for (subject, kind) in &self.script_state.objective_marks {
            match subject {
                script::Subject::Creature(id) => out.push_str(&format!(" c:{id}:{kind}")),
                script::Subject::Hero(id) => out.push_str(&format!(" h:{id}:{kind}")),
                script::Subject::ActionPoint(id) => out.push_str(&format!(" a:{id}:{kind}")),
                script::Subject::Player(id) => out.push_str(&format!(" p:{id}:{kind}")),
            }
        }
        out.push('\n');
        out.push_str("keeper_spells");
        for (record, count) in &self.script_state.keeper_spells_cast {
            out.push_str(&format!(" {record}:{count}"));
        }
        out.push('\n');
        out.push_str("gui_buttons");
        for ((kind, id), count) in &self.script_state.gui_buttons {
            out.push_str(&format!(" {kind}:{id}:{count}"));
        }
        out.push('\n');
        out.push_str("script_areas");
        for id in &self.script_state.revealed {
            out.push_str(&format!(" {id}"));
        }
        out.push('\n');
        out.push_str("script_flashes");
        for (kind, id) in &self.script_state.flashed_buttons {
            out.push_str(&format!(" {kind}:{id}"));
        }
        out.push('\n');
        out.push_str("party_members");
        for (party, members) in &self.script_state.party_members {
            let ids: Vec<String> = members.iter().map(u32::to_string).collect();
            out.push_str(&format!(" {party}:{}", ids.join(",")));
        }
        out.push('\n');
        out.push_str("party_kills");
        for (party, count) in &self.script_state.party_kills {
            out.push_str(&format!(" {party}:{count}"));
        }
        out.push('\n');
        out.push_str("party_captures");
        for (party, count) in &self.script_state.party_captures {
            out.push_str(&format!(" {party}:{count}"));
        }
        out.push('\n');
        out.push_str("party_converts");
        for (party, ids) in &self.script_state.party_turncoats {
            let ids: Vec<String> = ids.iter().map(u32::to_string).collect();
            out.push_str(&format!(" {party}:{}", ids.join(",")));
        }
        out.push('\n');
        out.push_str("rooms");
        for room in &self.available_rooms {
            out.push_str(&format!(" {}", room.token()));
        }
        out.push('\n');
        out.push_str("creatures");
        for kind in &self.available_creatures {
            out.push_str(&format!(" {}", kind.token()));
        }
        out.push('\n');
        if let Some(roster) = &self.portal_roster {
            out.push_str("portal_roster");
            for kind in roster {
                out.push_str(&format!(" {}", kind.token()));
            }
            out.push('\n');
        }
        out.push_str("traps");
        for kind in &self.available_traps {
            out.push_str(&format!(" {}", kind.token()));
        }
        out.push('\n');
        out.push_str("doors");
        for kind in &self.available_doors {
            out.push_str(&format!(" {}", kind.token()));
        }
        out.push('\n');
        out.push_str("spells");
        for spell in &self.available_spells {
            out.push_str(&format!(" {}", spell.token()));
        }
        out.push('\n');
        out.push_str(&format!("research {}\n", self.research));
        out.push_str(&format!("manufacturing {}\n", self.manufacturing));
        out.push_str(&format!("research_step {}\n", self.research_step));
        out.push_str(&format!("research_progress {}\n", self.research_progress));
        for step in &self.research_order {
            let (kind, token) = match step.target {
                ResearchTarget::Room(room) => ("room", room.token()),
                ResearchTarget::Creature(kind) => ("creature", kind.token()),
                ResearchTarget::Trap(kind) => ("trap", kind.token()),
                ResearchTarget::Spell(spell) => ("spell", spell.token()),
            };
            out.push_str(&format!("research_next {} {kind} {token}\n", step.points));
        }
        for recipe in &self.sacrifices {
            out.push_str(&format!(
                "sacrifice {} {} {} {} {} {} {} {} {}\n",
                recipe.items[0].kind,
                recipe.items[0].id,
                recipe.items[1].kind,
                recipe.items[1].id,
                recipe.items[2].kind,
                recipe.items[2].id,
                recipe.reward,
                recipe.reward_id,
                recipe.speech
            ));
        }
        out.push_str(&format!("heart {}\n", self.heart_hp));
        out.push_str(&format!("heart_max {}\n", self.heart_max));
        out.push_str(&format!(
            "waves {} {}\n",
            self.waves_spawned, self.waves_total
        ));
        out.push_str(&format!("placed_heroes {}\n", self.placed_heroes));
        out.push_str(&format!("summon_cooldown {}\n", self.summon_cooldown));
        out.push_str(&format!("heroes_slain {}\n", self.heroes_slain));
        out.push_str(&format!("gem_claimed {}\n", self.gem_claimed as u8));
        out.push_str(&format!("boss_slain {}\n", self.boss_slain as u8));
        out.push_str(&format!("portal_arrivals {}\n", self.portal_arrivals));
        out.push_str(&format!("portal_block {}\n", self.portal_block));
        out.push_str("portal_walks");
        for (at, walk) in &self.portal_walks {
            out.push_str(&format!(
                " {}:{}:{}:{}",
                at.0, at.1, walk.stamp, walk.admitted
            ));
        }
        out.push('\n');
                    out.push_str(&format!(
                "portal_schedule {} {}\n",
                self.portal_walk_base, self.portal_walk_interval
            ));
            out.push_str(&format!("hatchery_base {}\n", self.hatchery_base));
            out.push_str(&format!("chicken_cap {}\n", self.chicken_cap));
        out.push_str(&format!("next_id {}\n", self.next_id));
        out.push_str(&format!("rng {}\n", self.rng.0));
        out.push_str(&format!(
            "heart_at {} {}\n",
            self.heart_at.0, self.heart_at.1
        ));
        out.push_str(&format!("gate_at {} {}\n", self.gate_at.0, self.gate_at.1));
        out.push_str(&format!(
            "size {} {}\n",
            self.grid.width(),
            self.grid.height()
        ));
        out.push_str(&format!(
            "outcome {}\n",
            match self.outcome {
                None => "none",
                Some(Outcome::Victory) => "victory",
                Some(Outcome::Defeat) => "defeat",
            }
        ));
        out.push_str(&format!(
            "campaign_complete {}\n",
            self.campaign_complete as u8
        ));
        out.push_str("codes");
        for y in 0..self.grid.height() {
            for x in 0..self.grid.width() {
                let code = self.grid.terrain_code(x, y);
                let canonical = self.grid.get(x, y).unwrap_or(Tile::Rock).terrain_code();
                if code != 0 && code != canonical {
                    out.push_str(&format!(" {x} {y} {code}"));
                }
            }
        }
        out.push('\n');
        out.push_str("walls");
        for y in 0..self.grid.height() {
            for x in 0..self.grid.width() {
                let hp = self.grid.wall(x, y).unwrap_or(0);
                let max = wall_max_for_code(self.grid.terrain_code(x, y));
                if hp != max {
                    out.push_str(&format!(" {x} {y} {hp}"));
                }
            }
        }
        out.push('\n');
        out.push_str("owners");
        for y in 0..self.grid.height() {
            for x in 0..self.grid.width() {
                let owner = self.grid.owner(x, y);
                if owner != 0 {
                    out.push_str(&format!(" {x} {y} {owner}"));
                }
            }
        }
        out.push('\n');
        out.push_str("bridges");
        for ((x, y), under) in &self.bridge_under {
            out.push_str(&format!(" {x} {y} {}", under.save_code()));
        }
        out.push('\n');
        out.push_str("grid\n");
        for y in 0..self.grid.height() {
            for x in 0..self.grid.width() {
                out.push(self.grid.get(x, y).unwrap_or(Tile::Rock).save_code());
            }
            out.push('\n');
        }
        for creature in &self.creatures {
            out.push_str(&format!(
                "creature {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}\n",
                creature.id,
                creature.kind.token(),
                creature.at.0,
                creature.at.1,
                creature.hp,
                creature.xp,
                creature.kills,
                creature.cooldown,
                creature.move_cooldown,
                creature.hunger,
                creature.fatigue,
                creature.job.token(),
                creature.stun,
                creature.morale,
                creature.objective.map(|at| at.0).unwrap_or(-1),
                creature.objective.map(|at| at.1).unwrap_or(-1),
                creature.fear,
                creature.purse,
                creature.sacrificing as u8,
                creature.frozen,
                creature.owner,
                creature.trigger,
                creature.spell_cooldown,
                creature.facing.0,
                creature.facing.1,
                creature.panic
            ));
        }
        for bird in &self.chickens {
            out.push_str(&format!(
                "chicken {} {} {} {}\n",
                bird.id, bird.owner, bird.at.0, bird.at.1
            ));
        }
        out.push_str("hatchery_last");
        for (side, stamp) in &self.hatchery_last {
            out.push_str(&format!(" {side}:{stamp}"));
        }
        out.push('\n');
        out.push_str("group");
        for id in &self.group {
            out.push_str(&format!(" {id}"));
        }
        out.push('\n');
        for rival in &self.rivals {
            out.push_str(&format!(
                "rival {} {} {} {} {} {} {} {} {}\n",
                rival.id,
                rival.gold,
                rival.mana,
                rival.personality,
                rival.heart_at.0,
                rival.heart_at.1,
                rival.heart_hp,
                rival.heart_max,
                rival.name
            ));
        }
        // Format 58 keeps the word a fallen rival's heart was struck with, so
        // a reloaded game still knows who killed that Keeper.
        for rival in &self.rivals {
            if let Some(killer) = rival.killed_by {
                out.push_str(&format!("rival_killed_by {} {}\n", rival.id, killer));
            }
        }
        for rival in &self.rivals {
            out.push_str(&format!("rival_roster {} {}", rival.id, rival.roster_next));
            for kind in &rival.roster {
                out.push_str(&format!(" {}", kind.token()));
            }
            out.push('\n');
        }
        for rival in &self.rivals {
            out.push_str(&format!("rival_portal_walks {}", rival.id));
            for (at, walk) in &rival.portal_walks {
                out.push_str(&format!(
                    " {}:{}:{}:{}",
                    at.0, at.1, walk.stamp, walk.admitted
                ));
            }
            out.push('\n');
        }
        // Format 49 writes each rival's own availability and library state;
        // the realm's rows are per player, so it is not the Keeper's list.
        for rival in &self.rivals {
            out.push_str(&format!("rival_rooms {}", rival.id));
            for room in &rival.available_rooms {
                out.push_str(&format!(" {}", room.token()));
            }
            out.push('\n');
            out.push_str(&format!("rival_spells {}", rival.id));
            for spell in &rival.available_spells {
                out.push_str(&format!(" {}", spell.token()));
            }
            out.push('\n');
            out.push_str(&format!("rival_traps {}", rival.id));
            for kind in &rival.available_traps {
                out.push_str(&format!(" {}", kind.token()));
            }
            out.push('\n');
            out.push_str(&format!("rival_doors {}", rival.id));
            for kind in &rival.available_doors {
                out.push_str(&format!(" {}", kind.token()));
            }
            out.push('\n');
            out.push_str(&format!(
                "rival_research {} {} {}\n",
                rival.id, rival.research_step, rival.research_progress
            ));
            for step in &rival.research_order {
                let (kind, token) = match step.target {
                    ResearchTarget::Room(room) => ("room", room.token()),
                    ResearchTarget::Creature(kind) => ("creature", kind.token()),
                    ResearchTarget::Trap(kind) => ("trap", kind.token()),
                    ResearchTarget::Spell(spell) => ("spell", spell.token()),
                };
                out.push_str(&format!(
                    "rival_research_next {} {} {kind} {token}\n",
                    rival.id, step.points
                ));
            }
        }
        for hero in &self.heroes {
            out.push_str(&format!(
                "hero {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}\n",
                hero.id,
                hero.kind.token(),
                hero.at.0,
                hero.at.1,
                hero.hp,
                hero.damage,
                hero.bounty,
                hero.cooldown,
                hero.move_cooldown,
                hero.enraged,
                hero.poison,
                hero.max_hp,
                hero.boss as u8,
                hero.frozen,
                hero.fear,
                hero.level,
                hero.panic
            ));
        }
        out.push_str("hero_trees");
        for (id, trigger) in &self.hero_trees {
            out.push_str(&format!(" {id}:{trigger}"));
        }
        out.push('\n');
        out.push_str("gem_carriers");
        for carrier in &self.gem_carriers {
            match carrier {
                script::Subject::Creature(id) => out.push_str(&format!(" c:{id}")),
                script::Subject::Hero(id) => out.push_str(&format!(" h:{id}")),
                script::Subject::ActionPoint(_) | script::Subject::Player(_) => {}
            }
        }
        out.push('\n');
        for trap in &self.traps {
            out.push_str(&format!(
                "trap {} {} {} {} {} {}\n",
                trap.at.0,
                trap.at.1,
                trap.kind.token(),
                trap.charges,
                trap.owner,
                trap.cooldown
            ));
        }
        for door in &self.doors {
            out.push_str(&format!(
                "door {} {} {} {} {} {}\n",
                door.at.0,
                door.at.1,
                door.kind.token(),
                door.hp,
                door.owner,
                door.retaliate
            ));
        }
        for prisoner in &self.prisoners {
            out.push_str(&format!(
                "prisoner {} {} {} {}\n",
                prisoner.kind.token(),
                prisoner.at.0,
                prisoner.at.1,
                prisoner.progress
            ));
        }
        for pile in &self.gold_piles {
            out.push_str(&format!(
                "goldpile {} {} {}\n",
                pile.at.0, pile.at.1, pile.amount
            ));
        }
        for gem in &self.portal_gems {
            out.push_str(&format!(
                "portal_gem {} {} {}\n",
                gem.at.0, gem.at.1, gem.owner
            ));
        }
        for special in &self.specials {
            out.push_str(&format!(
                "special {} {} {}\n",
                special.at.0, special.at.1, special.object_id
            ));
        }
        for book in &self.spellbooks {
            out.push_str(&format!(
                "spellbook {} {} {}\n",
                book.at.0, book.at.1, book.spell_id
            ));
        }
        for loose in &self.crates {
            let (kind, token) = loose.contents.save_words();
            out.push_str(&format!(
                "crate {} {} {} {}\n",
                loose.at.0, loose.at.1, kind, token
            ));
        }
        for spare in &self.spares {
            let (kind, token) = spare.save_words();
            out.push_str(&format!("spare {kind} {token}\n"));
        }
        for (x, y) in &self.dig_orders {
            out.push_str(&format!("dig {x} {y}\n"));
        }
        out.push_str("end\n");
        out
    }

    /// Parse a save produced by [`World::save_text`].
    pub fn load_text(text: &str) -> Result<World, String> {
        let mut lines = text.lines();
        let header = lines.next().ok_or("empty save")?;
        if !matches!(
            header.trim(),
            "freedkii-save 2"
                | "freedkii-save 3"
                | "freedkii-save 4"
                | "freedkii-save 5"
                | "freedkii-save 6"
                | "freedkii-save 7"
                | "freedkii-save 8"
                | "freedkii-save 9"
                | "freedkii-save 10"
                | "freedkii-save 11"
                | "freedkii-save 12"
                | "freedkii-save 13"
                | "freedkii-save 14"
                | "freedkii-save 15"
                | "freedkii-save 16"
                | "freedkii-save 17"
                | "freedkii-save 18"
                | "freedkii-save 19"
                | "freedkii-save 20"
                | "freedkii-save 21"
                | "freedkii-save 22"
                | "freedkii-save 23"
                | "freedkii-save 24"
                | "freedkii-save 25"
                | "freedkii-save 26"
                | "freedkii-save 27"
                | "freedkii-save 28"
                | "freedkii-save 29"
                | "freedkii-save 30"
                | "freedkii-save 31"
                | "freedkii-save 32"
                | "freedkii-save 33"
                | "freedkii-save 34"
                | "freedkii-save 35"
                | "freedkii-save 36"
                | "freedkii-save 37"
                | "freedkii-save 38"
                | "freedkii-save 39"
                | "freedkii-save 40"
                | "freedkii-save 41"
                | "freedkii-save 42"
                | "freedkii-save 43"
                | "freedkii-save 44"
                | "freedkii-save 45"
                | "freedkii-save 46"
                | "freedkii-save 47"
                | "freedkii-save 48"
                | "freedkii-save 49"
                | "freedkii-save 50"
                | "freedkii-save 51"
                | "freedkii-save 52"
                | "freedkii-save 53"
                | "freedkii-save 54"
                | "freedkii-save 55"
                | "freedkii-save 56"
                | "freedkii-save 57"
                | "freedkii-save 58"
        ) {
            return Err(format!("unsupported save header '{header}'"));
        }
        // Saves from before format 18 wrote no owner beside a door or trap;
        // everything they staged was the human Keeper's, whose campaign id
        // is 3.
        let version: u32 = header
            .trim()
            .rsplit(' ')
            .next()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);

        let mut level = 0u32;
        let mut map_part = 0u8;
        let mut level_code: Option<String> = None;
        let mut map_name: Option<String> = None;
        let mut campaign = true;
        let mut difficulty = Difficulty::Normal;
        let mut score = 0u32;
        let mut seed = 1u64;
        let mut tick = 0u64;
        let mut curves = LevelCurves::default();
        let mut gold = STARTING_GOLD;
        let mut gold_mined = 0u32;
        let mut mana = STARTING_MANA;
        let mut mana_max = MANA_MAX;
        let mut payday_interval = PAYDAY_INTERVAL;
        let mut special_gold = SPECIAL_GOLD;
        let mut spell_cone = SPELL_TARGET_CONE;
        let mut portal_walk_base = PORTAL_WALK_BASE;
        let mut portal_walk_interval = PORTAL_WALK_INTERVAL;
        let mut hatchery_base = HATCHERY_BASE;
        let mut chicken_cap = CHICKEN_CAP_PER_SIDE;
        let mut research = 0u32;
        let mut manufacturing = 0u32;
        // The order is the level's, so a save written before it was stored
        // restores an empty one; the level loader supplies it again.
        let mut research_order: Vec<ResearchStep> = Vec::new();
        // The temple's table is realm data too; it is written out so a save
        // loaded without going through the level loader still has recipes.
        let mut sacrifices: Vec<SacrificeRecipe> = Vec::new();
        let mut research_step = 0usize;
        let mut research_progress = 0u32;
        // A save from before the realm's build list was written offers every
        // room, which is what those versions did.
        let mut available_rooms = RoomKind::ALL.to_vec();
        // Likewise a save from before the recruit list and the spell book.
        let mut available_creatures = CreatureKind::ALL.to_vec();
        let mut portal_roster: Option<Vec<CreatureKind>> = None;
        let mut available_traps = TrapKind::ALL.to_vec();
        let mut available_doors = DoorKind::ALL.to_vec();
        let mut available_spells = Spell::ALL.to_vec();
        let mut script_flags = [0u32; script::FLAGS];
        let mut script_timers = [0u32; script::TIMERS];
        let mut script_fired = std::collections::BTreeMap::new();
        let mut script_attacked = 0u32;
        let mut script_killed = 0u32;
        let mut script_created = 0u32;
        let mut script_dying = 0u32;
        let mut script_tortured = 0u32;
        let mut script_afraid = 0u32;
        let mut script_slaps = 0u32;
        let mut script_picked_up = 0u32;
        let mut script_dropped = 0u32;
        // Saves written before the front end reported its transition load
        // straight into the level, which is past it.
        let mut script_transition = true;
        let mut script_widescreen = false;
        let mut script_slap_limit = u32::MAX;
        let mut script_alliances: Vec<(u8, u8)> = Vec::new();
        let mut script_objective_marks: Vec<(script::Subject, u8)> = Vec::new();
        let mut script_keeper_spells = std::collections::BTreeMap::new();
        let mut script_gui_buttons = std::collections::BTreeMap::new();
        let mut script_party_members = std::collections::BTreeMap::new();
        let mut script_party_kills = std::collections::BTreeMap::new();
        let mut script_party_captures = std::collections::BTreeMap::new();
        let mut script_party_turncoats = std::collections::BTreeMap::new();
        let mut script_walls_breached = 0u32;
        let mut script_areas: Vec<u8> = Vec::new();
        let mut script_flashes: Vec<(u8, u8)> = Vec::new();
        let mut heart_hp = HEART_HP;
        let mut heart_max = HEART_HP;
        let (mut waves_spawned, mut waves_total) = (0u32, 5u32);
        let mut placed_heroes = 0u32;
        let mut summon_cooldown = 0u32;
        let mut heroes_slain = 0u32;
        let mut gem_claimed = false;
        let mut boss_slain = false;
        let mut portal_arrivals = 0u32;
        // Saves before format 57 kept one walk stamp per side and no
        // admission count; it seeds every portal room's record on load.
        let mut legacy_portal_walk: Option<u64> = None;
        let mut portal_walks: std::collections::BTreeMap<(i32, i32), PortalWalk> =
            Default::default();
        let mut rival_portal_walks: std::collections::BTreeMap<
            u8,
            std::collections::BTreeMap<(i32, i32), PortalWalk>,
        > = Default::default();
        // Format 58; an older save leaves every heart standing with no killer
        // recorded, which is what those versions kept.
        let mut rival_killed_by: std::collections::BTreeMap<u8, u8> = Default::default();
        let mut portal_block = 0u32;
        let mut next_id = 1u32;
        let mut rng_state = 1u64;
        let mut heart_at = (0, 0);
        let mut gate_at = (0, 0);
        let mut outcome = None;
        let mut campaign_complete = false;
        let mut grid: Option<Grid> = None;
        // `None` when the save predates stored owners; those rebuild them from
        // the tiles, which is the only ownership they ever had.
        let mut owners: Option<Vec<(i32, i32, u8)>> = None;
        // Only codes that differ from the tile type's canonical code are
        // written, so an older save has none and starts canonical.
        let mut codes: Vec<(i32, i32, u8)> = Vec::new();
        // Only walls that have been hit are written; every other tile starts
        // at its terrain's full health.
        let mut walls: Vec<(i32, i32, u16)> = Vec::new();
        // The hazard under each Keeper-built bridge, keyed by position.
        let mut bridges: Option<Vec<((i32, i32), Tile)>> = None;
        let (mut map_w, mut map_h) = (MAP_WIDTH, MAP_HEIGHT);
        let mut creatures = Vec::new();
        // Appended in v44; older saves have no group.
        let mut group: Vec<u32> = Vec::new();
        let mut heroes = Vec::new();
        let mut hero_trees: std::collections::BTreeMap<u32, u16> =
            std::collections::BTreeMap::new();
        let mut gem_carriers = std::collections::BTreeSet::new();
        let mut rivals: Vec<RivalKeeper> = Vec::new();
        let mut rival_rosters: Vec<(u8, usize, Vec<CreatureKind>)> = Vec::new();
        let mut rival_walks: std::collections::BTreeMap<u8, u64> = Default::default();
        // Rival availability and research arrived in format 49. A save that
        // predates them keeps the old behaviour, where every rival shared the
        // human Keeper's lists.
        let mut rival_rooms: std::collections::BTreeMap<u8, Vec<RoomKind>> = Default::default();
        let mut rival_spells: std::collections::BTreeMap<u8, Vec<Spell>> = Default::default();
        let mut rival_traps: std::collections::BTreeMap<u8, Vec<TrapKind>> = Default::default();
        let mut rival_doors: std::collections::BTreeMap<u8, Vec<DoorKind>> = Default::default();
        let mut rival_research: std::collections::BTreeMap<u8, (usize, u32)> = Default::default();
        let mut rival_orders: std::collections::BTreeMap<u8, Vec<ResearchStep>> =
            Default::default();
        let mut traps = Vec::new();
        let mut doors = Vec::new();
        let mut prisoners = Vec::new();
        let mut chickens = Vec::new();
        let mut hatchery_last: std::collections::BTreeMap<u8, u64> =
            std::collections::BTreeMap::new();
        let mut gold_piles = Vec::new();
        let mut portal_gems = Vec::new();
        let mut specials = Vec::new();
        let mut spellbooks = Vec::new();
        let mut crates = Vec::new();
        let mut spares = Vec::new();
        let mut dig_orders = Vec::new();

        let mut rest = lines.peekable();
        while let Some(raw) = rest.next() {
            let line = raw.trim();
            if line.is_empty() {
                continue;
            }
            if line == "grid" {
                let mut tiles = Vec::new();
                for _ in 0..map_h {
                    let row = rest.next().ok_or("save ends inside the map")?;
                    let row: Vec<char> = row.trim().chars().collect();
                    if row.len() != map_w as usize {
                        return Err(format!(
                            "map row has {} tiles, expected {}",
                            row.len(),
                            map_w
                        ));
                    }
                    for code in row {
                        tiles.push(
                            Tile::from_save_code(code)
                                .ok_or_else(|| format!("unknown map code '{code}'"))?,
                        );
                    }
                }
                grid = Grid::new(map_w, map_h, tiles);
                continue;
            }
            let mut parts = line.split_whitespace();
            let key = parts.next().unwrap_or("");
            match key {
                "level" => level = take_num(&mut parts, key)?,
                "map_part" => map_part = take_num(&mut parts, key)? as u8,
                "level_code" => level_code = parts.next().map(str::to_string),
                "map_name" => map_name = parts.next().map(str::to_string),
                "campaign" => campaign = take_num(&mut parts, key)? != 0,
                "difficulty" => {
                    let value = parts.next().ok_or("difficulty: missing value")?;
                    difficulty = Difficulty::parse(value)
                        .ok_or_else(|| format!("difficulty: unknown value '{value}'"))?;
                }
                "score" => score = take_num(&mut parts, key)?,
                "seed" => {
                    seed = parts
                        .next()
                        .ok_or("seed: missing value")?
                        .parse()
                        .map_err(|_| "seed: bad number")?
                }
                "tick" => {
                    tick = parts
                        .next()
                        .ok_or("tick: missing value")?
                        .parse()
                        .map_err(|_| "tick: bad number")?
                }
                "gold" => gold = take_num(&mut parts, key)?,
                "gold_mined" => gold_mined = take_num(&mut parts, key)?,
                "mana" => mana = take_num(&mut parts, key)?,
                "mana_max" => mana_max = take_num(&mut parts, key)?,
                "payday" => payday_interval = take_num(&mut parts, key)? as u64,
                "special_gold" => special_gold = take_num(&mut parts, key)?,
                // Appended in v50; older saves keep the shipped cone.
                "spell_cone" => spell_cone = (take_num(&mut parts, key)? as i32).clamp(0, 360),
                "flags" => {
                    for slot in &mut script_flags {
                        if let Some(value) = parts.next() {
                            *slot = value.parse().unwrap_or(0);
                        }
                    }
                }
                "timers" => {
                    for slot in &mut script_timers {
                        if let Some(value) = parts.next() {
                            *slot = value.parse().unwrap_or(0);
                        }
                    }
                }
                "script_fired" => {
                    for entry in parts {
                        if let Some((id, count)) = entry.split_once(':') {
                            if let (Ok(id), Ok(count)) = (id.parse(), count.parse()) {
                                script_fired.insert(id, count);
                            }
                        }
                    }
                }
                "script_events" => {
                    script_attacked = take_num(&mut parts, key)?;
                    script_killed = take_num(&mut parts, key)?;
                    // Later saves add counters; an older save stops after the
                    // first two, and the rest keep their zeroes.
                    script_created = take_opt_num(&mut parts);
                    script_dying = take_opt_num(&mut parts);
                    script_tortured = take_opt_num(&mut parts);
                    script_slaps = take_opt_num(&mut parts);
                    script_picked_up = take_opt_num(&mut parts);
                    script_dropped = take_opt_num(&mut parts);
                    script_afraid = take_opt_num(&mut parts);
                    script_walls_breached = take_opt_num(&mut parts);
                }
                "script_transition" => {
                    script_transition = parts.next().and_then(|n| n.parse().ok()).unwrap_or(1) != 0;
                }
                "script_widescreen" => {
                    script_widescreen =
                        parts.next().and_then(|n| n.parse().ok()).unwrap_or(0) != 0;
                }
                "script_slap_limit" => {
                    script_slap_limit = parts
                        .next()
                        .and_then(|n| n.parse().ok())
                        .unwrap_or(u32::MAX);
                }
                "script_alliances" => {
                    for entry in parts {
                        let Some((a, b)) = entry.split_once(':') else {
                            continue;
                        };
                        if let (Ok(a), Ok(b)) = (a.parse::<u8>(), b.parse::<u8>()) {
                            let pair = (a.min(b), a.max(b));
                            if a != b && !script_alliances.contains(&pair) {
                                script_alliances.push(pair);
                            }
                        }
                    }
                }
                "script_objective_marks" => {
                    for entry in parts {
                        let mut fields = entry.split(':');
                        let side = fields.next().unwrap_or("");
                        let Some(id) = fields.next().and_then(|value| value.parse::<u32>().ok())
                        else {
                            continue;
                        };
                        let kind = fields
                            .next()
                            .and_then(|value| value.parse::<u8>().ok())
                            .unwrap_or(0);
                        match side {
                            "c" => script_objective_marks
                                .push((script::Subject::Creature(id), kind)),
                            "h" => script_objective_marks.push((script::Subject::Hero(id), kind)),
                            "a" => {
                                if let Ok(id) = u8::try_from(id) {
                                    script_objective_marks
                                        .push((script::Subject::ActionPoint(id), kind));
                                }
                            }
                            "p" => {
                                if let Ok(id) = u8::try_from(id) {
                                    script_objective_marks
                                        .push((script::Subject::Player(id), kind));
                                }
                            }
                            _ => {}
                        }
                    }
                }
                "keeper_spells" => {
                    for entry in parts {
                        if let Some((record, count)) = entry.split_once(':') {
                            if let (Ok(record), Ok(count)) = (record.parse(), count.parse()) {
                                script_keeper_spells.insert(record, count);
                            }
                        }
                    }
                }
                "gui_buttons" => {
                    for entry in parts {
                        let mut fields = entry.split(':');
                        let (Some(kind), Some(id), Some(count)) =
                            (fields.next(), fields.next(), fields.next())
                        else {
                            continue;
                        };
                        if let (Ok(kind), Ok(id), Ok(count)) =
                            (kind.parse(), id.parse(), count.parse())
                        {
                            script_gui_buttons.insert((kind, id), count);
                        }
                    }
                }
                "party_members" => {
                    for entry in parts {
                        let Some((party, ids)) = entry.split_once(':') else {
                            continue;
                        };
                        let Ok(party) = party.parse::<u8>() else {
                            continue;
                        };
                        let ids = ids
                            .split(',')
                            .filter_map(|id| id.parse::<u32>().ok())
                            .collect();
                        script_party_members.insert(party, ids);
                    }
                }
                "party_kills" => {
                    for entry in parts {
                        if let Some((party, count)) = entry.split_once(':') {
                            if let (Ok(party), Ok(count)) = (party.parse(), count.parse()) {
                                script_party_kills.insert(party, count);
                            }
                        }
                    }
                }
                "party_captures" => {
                    for entry in parts {
                        if let Some((party, count)) = entry.split_once(':') {
                            if let (Ok(party), Ok(count)) = (party.parse(), count.parse()) {
                                script_party_captures.insert(party, count);
                            }
                        }
                    }
                }
                "party_converts" => {
                    for entry in parts {
                        let Some((party, ids)) = entry.split_once(':') else {
                            continue;
                        };
                        let Ok(party) = party.parse::<u8>() else {
                            continue;
                        };
                        let ids = ids
                            .split(',')
                            .filter_map(|id| id.parse::<u32>().ok())
                            .collect();
                        script_party_turncoats.insert(party, ids);
                    }
                }
                "script_areas" => {
                    for entry in parts {
                        if let Ok(id) = entry.parse() {
                            script_areas.push(id);
                        }
                    }
                }
                "script_flashes" => {
                    for entry in parts {
                        if let Some((kind, id)) = entry.split_once(':') {
                            if let (Ok(kind), Ok(id)) = (kind.parse(), id.parse()) {
                                script_flashes.push((kind, id));
                            }
                        }
                    }
                }
                "research" => research = take_num(&mut parts, key)?,
                "manufacturing" => manufacturing = take_num(&mut parts, key)?,
                "research_step" => research_step = take_num(&mut parts, key)? as usize,
                "research_progress" => research_progress = take_num(&mut parts, key)?,
                "research_next" => {
                    let points = take_num(&mut parts, key)?;
                    let kind = parts.next().ok_or("research_next: missing kind")?;
                    let token = parts.next().ok_or("research_next: missing target")?;
                    let target = match kind {
                        "room" => RoomKind::parse(token).map(ResearchTarget::Room),
                        "creature" => CreatureKind::parse(token).map(ResearchTarget::Creature),
                        "trap" => TrapKind::parse(token).map(ResearchTarget::Trap),
                        "spell" => Spell::parse(token).map(ResearchTarget::Spell),
                        _ => None,
                    }
                    .ok_or_else(|| format!("research_next: unknown target '{kind} {token}'"))?;
                    research_order.push(ResearchStep { target, points });
                }
                "sacrifice" => {
                    let mut slots = [SacrificeItem::default(); 3];
                    for slot in &mut slots {
                        slot.kind = take_num(&mut parts, key)? as u8;
                        slot.id = take_num(&mut parts, key)? as u8;
                    }
                    let reward = take_num(&mut parts, key)? as u8;
                    let reward_id = take_num(&mut parts, key)? as i32;
                    let speech = take_num(&mut parts, key)? as u8;
                    sacrifices.push(SacrificeRecipe {
                        items: slots,
                        reward,
                        reward_id,
                        speech,
                    });
                }
                "heart" => heart_hp = take_num(&mut parts, key)? as i32,
                "heart_max" => heart_max = take_num(&mut parts, key)? as i32,
                "waves" => {
                    waves_spawned = take_num(&mut parts, key)?;
                    waves_total = take_num(&mut parts, key)?;
                }
                // Appended after v56; a save without it releases every hero
                // as it always did.
                "placed_heroes" => placed_heroes = take_num(&mut parts, key)?,
                "summon_cooldown" => summon_cooldown = take_num(&mut parts, key)?,
                "heroes_slain" => heroes_slain = take_num(&mut parts, key)?,
                "gem_claimed" => gem_claimed = take_num(&mut parts, key)? != 0,
                "boss_slain" => boss_slain = take_num(&mut parts, key)? != 0,
                "portal_arrivals" => portal_arrivals = take_num(&mut parts, key)?,
                "portal_block" => portal_block = take_num(&mut parts, key)?,
                "portal_walk_at" => {
                    legacy_portal_walk = Some(take_num(&mut parts, key)? as u64);
                }
                "portal_walks" => {
                    for token in parts {
                        let (at, walk) = parse_portal_walk(token)
                            .ok_or("portal_walks: expected x:y:stamp:admitted")?;
                        portal_walks.insert(at, walk);
                    }
                }
                "rival_killed_by" => {
                    let id = take_num(&mut parts, key)? as u8;
                    let killer = take_num(&mut parts, key)? as u8;
                    rival_killed_by.insert(id, killer);
                }
                "rival_portal_walks" => {
                    let id = take_num(&mut parts, key)? as u8;
                    let mut walks = std::collections::BTreeMap::new();
                    for token in parts {
                        let (at, walk) = parse_portal_walk(token)
                            .ok_or("rival_portal_walks: expected x:y:stamp:admitted")?;
                        walks.insert(at, walk);
                    }
                    rival_portal_walks.insert(id, walks);
                }
                "portal_schedule" => {
                    portal_walk_base = take_num(&mut parts, key).unwrap_or(PORTAL_WALK_BASE);
                    portal_walk_interval = take_num(&mut parts, key)
                        .unwrap_or(PORTAL_WALK_INTERVAL)
                        .max(1);
                },
                "next_id" => next_id = take_num(&mut parts, key)?,
                "hatchery_base" => {
                    hatchery_base = take_num(&mut parts, key).unwrap_or(HATCHERY_BASE).max(1);
                },
                "chicken_cap" => {
                    chicken_cap = take_num(&mut parts, key)
                        .unwrap_or(CHICKEN_CAP_PER_SIDE)
                        .max(1);
                },
                "rng" => {
                    rng_state = parts
                        .next()
                        .ok_or("rng: missing value")?
                        .parse()
                        .map_err(|_| "rng: bad number")?
                }
                "heart_at" => {
                    heart_at = (
                        take_num(&mut parts, key)? as i32,
                        take_num(&mut parts, key)? as i32,
                    );
                }
                "gate_at" => {
                    gate_at = (
                        take_num(&mut parts, key)? as i32,
                        take_num(&mut parts, key)? as i32,
                    );
                }
                "size" => {
                    map_w = take_num(&mut parts, key)? as i32;
                    map_h = take_num(&mut parts, key)? as i32;
                    if map_w <= 0 || map_h <= 0 || map_w > 1024 || map_h > 1024 {
                        return Err("size: map dimensions out of range".to_string());
                    }
                }
                "bridges" => {
                    let mut rows = Vec::new();
                    loop {
                        let (Some(x), Some(y), Some(under)) =
                            (parts.next(), parts.next(), parts.next())
                        else {
                            break;
                        };
                        let (Ok(x), Ok(y)) = (x.parse::<i32>(), y.parse::<i32>()) else {
                            return Err(format!("{key}: bad coordinate"));
                        };
                        let tile = under
                            .chars()
                            .next()
                            .and_then(Tile::from_save_code)
                            .ok_or_else(|| format!("{key}: unknown hazard '{under}'"))?;
                        rows.push(((x, y), tile));
                    }
                    bridges = Some(rows);
                }
                "codes" | "owners" => {
                    let mut rows = Vec::new();
                    loop {
                        let (Some(x), Some(y), Some(value)) =
                            (parts.next(), parts.next(), parts.next())
                        else {
                            break;
                        };
                        let (Ok(x), Ok(y), Ok(value)) =
                            (x.parse::<i32>(), y.parse::<i32>(), value.parse::<u8>())
                        else {
                            return Err(format!("{key}: bad coordinate or value"));
                        };
                        rows.push((x, y, value));
                    }
                    if key == "owners" {
                        owners = Some(rows);
                    } else {
                        codes = rows;
                    }
                }
                "walls" => {
                    loop {
                        let (Some(x), Some(y), Some(value)) =
                            (parts.next(), parts.next(), parts.next())
                        else {
                            break;
                        };
                        let (Ok(x), Ok(y), Ok(value)) = (
                            x.parse::<i32>(),
                            y.parse::<i32>(),
                            value.parse::<u16>(),
                        ) else {
                            return Err(format!("{key}: bad coordinate or value"));
                        };
                        walls.push((x, y, value));
                    }
                }
                "outcome" => {
                    outcome = match parts.next().unwrap_or("none") {
                        "none" => None,
                        "victory" => Some(Outcome::Victory),
                        "defeat" => Some(Outcome::Defeat),
                        other => return Err(format!("unknown outcome '{other}'")),
                    }
                }
                "campaign_complete" => campaign_complete = take_num(&mut parts, key)? != 0,
                "rooms" => {
                    let mut rooms = Vec::new();
                    for token in parts {
                        let room = RoomKind::ALL
                            .iter()
                            .copied()
                            .find(|room| room.token() == token)
                            .ok_or_else(|| format!("rooms: unknown room '{token}'"))?;
                        rooms.push(room);
                    }
                    available_rooms = rooms;
                }
                "creatures" => {
                    let mut creatures = Vec::new();
                    for token in parts {
                        let kind = CreatureKind::ALL
                            .iter()
                            .copied()
                            .find(|kind| kind.token() == token)
                            .ok_or_else(|| format!("creatures: unknown creature '{token}'"))?;
                        creatures.push(kind);
                    }
                    available_creatures = creatures;
                }
                "portal_roster" => {
                    let mut roster = Vec::new();
                    for token in parts {
                        let kind = CreatureKind::ALL
                            .iter()
                            .copied()
                            .find(|kind| kind.token() == token)
                            .ok_or_else(|| format!("portal_roster: unknown creature '{token}'"))?;
                        roster.push(kind);
                    }
                    portal_roster = Some(roster);
                }
                "traps" => {
                    let mut traps = Vec::new();
                    for token in parts {
                        let kind = TrapKind::parse(token)
                            .ok_or_else(|| format!("traps: unknown trap '{token}'"))?;
                        traps.push(kind);
                    }
                    available_traps = traps;
                }
                "doors" => {
                    let mut doors = Vec::new();
                    for token in parts {
                        let kind = DoorKind::parse(token)
                            .ok_or_else(|| format!("doors: unknown door '{token}'"))?;
                        doors.push(kind);
                    }
                    available_doors = doors;
                }
                "spells" => {
                    let mut spells = Vec::new();
                    for token in parts {
                        let spell = Spell::parse(token)
                            .ok_or_else(|| format!("spells: unknown spell '{token}'"))?;
                        spells.push(spell);
                    }
                    available_spells = spells;
                }
                "creature" => {
                    let id = take_num(&mut parts, key)?;
                    let kind = parts.next().ok_or("creature: missing kind")?;
                    let kind = CreatureKind::parse(kind)
                        .ok_or_else(|| format!("creature: unknown kind '{kind}'"))?;
                    let at = (
                        take_num(&mut parts, key)? as i32,
                        take_num(&mut parts, key)? as i32,
                    );
                    let hp = take_num(&mut parts, key)? as i32;
                    let xp = take_num(&mut parts, key)?;
                    let kills = take_num(&mut parts, key)?;
                    let cooldown = take_num(&mut parts, key)?;
                    let move_cooldown = take_num(&mut parts, key)?;
                    // Older saves predate needs and jobs; give those creatures
                    // a fresh start rather than rejecting the save.
                    let hunger = parts
                        .next()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(20);
                    let fatigue = parts
                        .next()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(10);
                    let job = parts.next().and_then(Job::parse).unwrap_or(Job::Idle);
                    let stun = parts
                        .next()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0);
                    let morale = parts
                        .next()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(STARTING_MORALE);
                    let ox = parts.next().and_then(|value| value.parse::<i32>().ok());
                    let oy = parts.next().and_then(|value| value.parse::<i32>().ok());
                    let objective = match (ox, oy) {
                        (Some(x), Some(y)) if x >= 0 && y >= 0 => Some((x, y)),
                        _ => None,
                    };
                    // Appended in v21; older saves leave the creature unafraid.
                    let fear = parts
                        .next()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0);
                    // Appended in v24; older saves carry no treat gold.
                    let purse = parts
                        .next()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0);
                    // Appended in v26; older saves hold no temple offering.
                    let sacrificing = parts
                        .next()
                        .and_then(|value| value.parse::<u8>().ok())
                        .map(|value| value != 0)
                        .unwrap_or(false);
                    // Appended in v27; older saves carry no freeze.
                    let frozen = parts
                        .next()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0);
                    // Appended in v30; older creatures are the human's.
                    let owner = parts
                        .next()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0);
                    // Appended in v35; older saves carry no creature tree.
                    let trigger = parts
                        .next()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0);
                    // Appended in v48; older saves have no spell timer.
                    let spell_cooldown = parts
                        .next()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0);
                    // Appended in v51; older saves face the creature east, its
                    // spawn heading, and it turns on its first step.
                    let fx = parts.next().and_then(|value| value.parse().ok());
                    let fy = parts.next().and_then(|value| value.parse().ok());
                    let facing = match (fx, fy) {
                        (Some(x), Some(y)) if (x, y) != (0, 0) => (x, y),
                        _ => (1, 0),
                    };
                    // Appended in v55; older saves start with steady nerves.
                    let panic = parts
                        .next()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0);
                    creatures.push(Creature {
                        id,
                        kind,
                        owner,
                        trigger,
                        at,
                        hp,
                        xp,
                        kills,
                        // Slow is transient and not part of the save text.
                        slow: 0,
                        cooldown,
                        move_cooldown,
                        hunger,
                        fatigue,
                        job,
                        stun,
                        objective,
                        morale,
                        fear,
                        panic,
                        purse,
                        sacrificing,
                        frozen,
                        spell_cooldown,
                        facing,
                        // A cast in flight is not in the save: the timer is,
                        // so the caster simply picks again when it runs out.
                        casting: None,
                        curves: LevelCurves::default(),
                    });
                }
                "group" => {
                    for token in parts {
                        group.push(
                            token
                                .parse()
                                .map_err(|_| format!("group: bad creature id '{token}'"))?,
                        );
                    }
                }
                "rival" => {
                    let id = take_num(&mut parts, key)? as u8;
                    let gold = take_num(&mut parts, key)?;
                    let mana = take_num(&mut parts, key)?;
                    let personality = take_num(&mut parts, key)? as u8;
                    let heart_at = (
                        take_num(&mut parts, key)? as i32,
                        take_num(&mut parts, key)? as i32,
                    );
                    let heart_hp = take_num(&mut parts, key)? as i32;
                    let heart_max = take_num(&mut parts, key)? as i32;
                    let name = parts.collect::<Vec<_>>().join(" ");
                    rivals.push(RivalKeeper {
                        id,
                        name,
                        personality,
                        gold,
                        mana,
                        heart_at,
                        heart_hp,
                        heart_max,
                        killed_by: None,
                        roster: Vec::new(),
                        roster_next: 0,
                        portal_walks: BTreeMap::new(),
                        // Format 49 fills these from their own lines below;
                        // the post-load pass gives older saves the Keeper's
                        // lists back.
                        available_rooms: RoomKind::ALL.to_vec(),
                        available_spells: Spell::ALL.to_vec(),
                        available_traps: TrapKind::ALL.to_vec(),
                        available_doors: DoorKind::ALL.to_vec(),
                        research_order: Vec::new(),
                        research_step: 0,
                        research_progress: 0,
                    });
                }
                "rival_roster" => {
                    let id = take_num(&mut parts, key)? as u8;
                    let roster_next = take_num(&mut parts, key)? as usize;
                    let mut roster = Vec::new();
                    for token in parts {
                        let kind = CreatureKind::parse(token).ok_or_else(|| {
                            format!("rival_roster: unknown creature '{token}'")
                        })?;
                        roster.push(kind);
                    }
                    rival_rosters.push((id, roster_next, roster));
                }
                "rival_walk" => {
                    let id = take_num(&mut parts, key)? as u8;
                    rival_walks.insert(id, take_num(&mut parts, key)? as u64);
                }
                "rival_rooms" => {
                    let id = take_num(&mut parts, key)? as u8;
                    let mut rooms = Vec::new();
                    for token in parts {
                        let room = RoomKind::parse(token)
                            .ok_or_else(|| format!("rival_rooms: unknown room '{token}'"))?;
                        rooms.push(room);
                    }
                    rival_rooms.insert(id, rooms);
                }
                "rival_spells" => {
                    let id = take_num(&mut parts, key)? as u8;
                    let mut spells = Vec::new();
                    for token in parts {
                        let spell = Spell::parse(token)
                            .ok_or_else(|| format!("rival_spells: unknown spell '{token}'"))?;
                        spells.push(spell);
                    }
                    rival_spells.insert(id, spells);
                }
                "rival_traps" => {
                    let id = take_num(&mut parts, key)? as u8;
                    let mut traps = Vec::new();
                    for token in parts {
                        let trap = TrapKind::parse(token)
                            .ok_or_else(|| format!("rival_traps: unknown trap '{token}'"))?;
                        traps.push(trap);
                    }
                    rival_traps.insert(id, traps);
                }
                "rival_doors" => {
                    let id = take_num(&mut parts, key)? as u8;
                    let mut doors = Vec::new();
                    for token in parts {
                        let door = DoorKind::parse(token)
                            .ok_or_else(|| format!("rival_doors: unknown door '{token}'"))?;
                        doors.push(door);
                    }
                    rival_doors.insert(id, doors);
                }
                "rival_research" => {
                    let id = take_num(&mut parts, key)? as u8;
                    let step = take_num(&mut parts, key)? as usize;
                    let progress = take_num(&mut parts, key)?;
                    rival_research.insert(id, (step, progress));
                }
                "rival_research_next" => {
                    let id = take_num(&mut parts, key)? as u8;
                    let points = take_num(&mut parts, key)?;
                    let kind = parts.next().ok_or("rival_research_next: missing kind")?;
                    let token = parts
                        .next()
                        .ok_or("rival_research_next: missing target")?;
                    let target = match kind {
                        "room" => RoomKind::parse(token).map(ResearchTarget::Room),
                        "creature" => CreatureKind::parse(token).map(ResearchTarget::Creature),
                        "trap" => TrapKind::parse(token).map(ResearchTarget::Trap),
                        "spell" => Spell::parse(token).map(ResearchTarget::Spell),
                        other => {
                            return Err(format!("rival_research_next: bad kind '{other}'"))
                        }
                    };
                    let target = target.ok_or_else(|| {
                        format!("rival_research_next: unknown target '{token}'")
                    })?;
                    rival_orders
                        .entry(id)
                        .or_default()
                        .push(ResearchStep { target, points });
                }
                "hero" => {
                    let id = take_num(&mut parts, key)?;
                    let kind = parts.next().ok_or("hero: missing kind")?;
                    let kind = HeroKind::parse(kind)
                        .ok_or_else(|| format!("hero: unknown kind '{kind}'"))?;
                    let at = (
                        take_num(&mut parts, key)? as i32,
                        take_num(&mut parts, key)? as i32,
                    );
                    let hp = take_num(&mut parts, key)? as i32;
                    let damage = take_num(&mut parts, key)? as i32;
                    let bounty = take_num(&mut parts, key)?;
                    let cooldown = take_num(&mut parts, key)?;
                    let move_cooldown = take_num(&mut parts, key)?;
                    let enraged = take_num(&mut parts, key)?;
                    let poison = take_num(&mut parts, key)?;
                    // Appended in v5; old saves have neither field.
                    let max_hp = parts
                        .next()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(hp as u32) as i32;
                    let boss = parts
                        .next()
                        .and_then(|value| value.parse().ok())
                        .map(|value: u32| value != 0)
                        .unwrap_or(false);
                    // Appended in v21; older saves carry neither timer.
                    let frozen = parts
                        .next()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0);
                    let fear = parts
                        .next()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0);
                    // Appended in v54; older saves predate hero levels.
                    let level = parts
                        .next()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(1);
                    // Appended in v56; older saves start with steady nerves.
                    let panic = parts
                        .next()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0);
                    heroes.push(Hero {
                        id,
                        kind,
                        level,
                        at,
                        hp,
                        max_hp,
                        boss,
                        damage,
                        bounty,
                        cooldown,
                        move_cooldown,
                        enraged,
                        poison,
                        frozen,
                        // Slow and sleep are transient and not in the save
                        // text, so a loaded hero starts clear-headed.
                        slow: 0,
                        sleep: 0,
                        fear,
                        panic,
                    });
                }
                "hero_trees" => {
                    for pair in parts {
                        let (id, trigger) = pair
                            .split_once(':')
                            .ok_or_else(|| format!("{key}: bad pair '{pair}'"))?;
                        let id = id
                            .parse()
                            .map_err(|_| format!("{key}: bad hero id '{id}'"))?;
                        let trigger = trigger
                            .parse()
                            .map_err(|_| format!("{key}: bad trigger '{trigger}'"))?;
                        hero_trees.insert(id, trigger);
                    }
                }
                "gem_carriers" => {
                    for token in parts {
                        let (kind, id) = token
                            .split_once(':')
                            .ok_or_else(|| format!("{key}: bad carrier '{token}'"))?;
                        let id = id
                            .parse()
                            .map_err(|_| format!("{key}: bad carrier id '{id}'"))?;
                        match kind {
                            "c" => {
                                gem_carriers.insert(script::Subject::Creature(id));
                            }
                            "h" => {
                                gem_carriers.insert(script::Subject::Hero(id));
                            }
                            _ => return Err(format!("{key}: bad carrier kind '{kind}'")),
                        }
                    }
                }
                "trap" => {
                    let at = (
                        take_num(&mut parts, key)? as i32,
                        take_num(&mut parts, key)? as i32,
                    );
                    let kind = parts.next().ok_or("trap: missing kind")?;
                    let kind = TrapKind::parse(kind)
                        .ok_or_else(|| format!("trap: unknown kind '{kind}'"))?;
                    let charges = take_num(&mut parts, key)? as u8;
                    let owner = if version >= 18 {
                        take_num(&mut parts, key)? as u8
                    } else {
                        3
                    };
                    let cooldown = if version >= 20 {
                        take_num(&mut parts, key)? as u32
                    } else {
                        0
                    };
                    traps.push(Trap {
                        at,
                        kind,
                        charges,
                        owner,
                        cooldown,
                    });
                }
                "door" => {
                    let at = (
                        take_num(&mut parts, key)? as i32,
                        take_num(&mut parts, key)? as i32,
                    );
                    let kind = parts.next().ok_or("door: missing kind")?;
                    let kind = DoorKind::parse(kind)
                        .ok_or_else(|| format!("door: unknown kind '{kind}'"))?;
                    let hp = take_num(&mut parts, key)? as i32;
                    let owner = if version >= 18 {
                        take_num(&mut parts, key)? as u8
                    } else {
                        3
                    };
                    let retaliate = if version >= 19 {
                        take_num(&mut parts, key)? as u32
                    } else {
                        0
                    };
                    doors.push(Door {
                        at,
                        kind,
                        hp,
                        owner,
                        retaliate,
                    });
                }
                "prisoner" => {
                    let kind = parts.next().ok_or("prisoner: missing kind")?;
                    let kind = HeroKind::parse(kind)
                        .ok_or_else(|| format!("prisoner: unknown kind '{kind}'"))?;
                    let at = (
                        take_num(&mut parts, key)? as i32,
                        take_num(&mut parts, key)? as i32,
                    );
                    let progress = take_num(&mut parts, key)? as u8;
                    prisoners.push(Prisoner { kind, at, progress });
                }
                // Written since format 52; older saves lay no chickens.
                "chicken" => {
                    let id = take_num(&mut parts, key)?;
                    let owner = take_num(&mut parts, key)? as u8;
                    let at = (
                        take_num(&mut parts, key)? as i32,
                        take_num(&mut parts, key)? as i32,
                    );
                    chickens.push(Chicken { id, owner, at });
                }
                // Written since format 52; older saves restart every clock.
                "hatchery_last" => {
                    for pair in parts {
                        let (side, stamp) = pair.split_once(':').ok_or(
                            "hatchery_last: expected owner:tick"
                        )?;
                        let side: u8 = side
                            .parse()
                            .map_err(|_| "hatchery_last: bad owner")?;
                        let stamp: u64 = stamp
                            .parse()
                            .map_err(|_| "hatchery_last: bad tick")?;
                        hatchery_last.insert(side, stamp);
                    }
                }
                "curves" => {
                    let mut words = Vec::new();
                    while let Some(word) = parts.next() {
                        words.push(
                            word.parse::<u16>()
                                .map_err(|_| "curves: bad number".to_string())?,
                        );
                    }
                    if !curves.set_save_words(&words) {
                        return Err("curves: wrong number of values".to_string());
                    }
                }
                "goldpile" => {
                    let at = (
                        take_num(&mut parts, key)? as i32,
                        take_num(&mut parts, key)? as i32,
                    );
                    let amount = take_num(&mut parts, key)?;
                    gold_piles.push(GoldPile { at, amount });
                }
                "portal_gem" => {
                    let at = (
                        take_num(&mut parts, key)? as i32,
                        take_num(&mut parts, key)? as i32,
                    );
                    let owner = take_num(&mut parts, key)? as u8;
                    portal_gems.push(PortalGem { at, owner });
                }
                "special" => {
                    let at = (
                        take_num(&mut parts, key)? as i32,
                        take_num(&mut parts, key)? as i32,
                    );
                    let object_id = take_num(&mut parts, key)? as u8;
                    specials.push(PlacedSpecial { at, object_id });
                }
                "spellbook" => {
                    let at = (
                        take_num(&mut parts, key)? as i32,
                        take_num(&mut parts, key)? as i32,
                    );
                    let spell_id = take_num(&mut parts, key)? as u8;
                    spellbooks.push(PlacedSpellbook { at, spell_id });
                }
                "crate" => {
                    let at = (
                        take_num(&mut parts, key)? as i32,
                        take_num(&mut parts, key)? as i32,
                    );
                    let kind = parts.next().ok_or("crate: missing contents kind")?;
                    let token = parts.next().ok_or("crate: missing contents")?;
                    let contents = CrateKind::parse(kind, token)
                        .ok_or_else(|| format!("crate: unknown contents '{kind} {token}'"))?;
                    crates.push(Crate { at, contents });
                }
                "spare" => {
                    let kind = parts.next().ok_or("spare: missing contents kind")?;
                    let token = parts.next().ok_or("spare: missing contents")?;
                    let contents = CrateKind::parse(kind, token)
                        .ok_or_else(|| format!("spare: unknown contents '{kind} {token}'"))?;
                    spares.push(contents);
                }
                "dig" => {
                    dig_orders.push((
                        take_num(&mut parts, key)? as i32,
                        take_num(&mut parts, key)? as i32,
                    ));
                }
                "end" => break,
                other => return Err(format!("unknown save field '{other}'")),
            }
        }

        for (id, next, roster) in rival_rosters {
            if let Some(rival) = rivals.iter_mut().find(|rival| rival.id == id) {
                rival.roster = roster;
                rival.roster_next = next.min(rival.roster.len());
            }
        }
        let bridge_under = bridges.unwrap_or_default();
        let mut grid = grid.ok_or("save has no map")?;
        for (x, y, code) in codes {
            grid.set_terrain_code(x, y, code);
        }
        for (x, y, hp) in walls {
            grid.set_wall(x, y, hp);
        }
        match owners {
            Some(rows) => {
                for (x, y, owner) in rows {
                    grid.set_owner(x, y, owner);
                }
            }
            None => {
                // Saves written before v15 stored no owner at all. The tiles
                // those saves could claim are floor, rooms and the heart, and
                // all of them were the human Keeper's.
                for y in 0..grid.height() {
                    for x in 0..grid.width() {
                        if grid.get(x, y).map(Tile::claimed_by_keeper) == Some(true) {
                            grid.set_owner(x, y, 3);
                        }
                    }
                }
            }
        }
        let mut world = World {
            combat_links: BTreeMap::new(),
            hero_dig_field: None,
            level,
            level_code,
            map_name,
            map_part,
            campaign,
            difficulty,
            seed,
            tick,
            gold,
            gold_mined,
            mana,
            mana_max,
            payday_interval,
            special_gold,
            spell_cone,
            imp_minimum: MINIMUM_IMPS,
            free_imp_interval: FREE_IMP_INTERVAL,
            training_max_level: TRAINING_ROOM_MAX_LEVEL,
            script: None,
            rolling_boulders: Vec::new(),
            script_state: script::ScriptState {
                flags: script_flags,
                timers: script_timers,
                fired: script_fired,
                creatures_attacked: script_attacked,
                creatures_killed: script_killed,
                creatures_created: script_created,
                creatures_dying: script_dying,
                creatures_tortured: script_tortured,
                creatures_afraid: script_afraid,
                walls_breached: script_walls_breached,
                slaps: script_slaps,
                creatures_picked_up: script_picked_up,
                creatures_dropped: script_dropped,
                transition_ended: script_transition,
                widescreen: script_widescreen,
                slap_limit: script_slap_limit,
                alliances: script_alliances,
                objective_marks: script_objective_marks,
                keeper_spells_cast: script_keeper_spells,
                gui_buttons: script_gui_buttons,
                party_members: script_party_members,
                party_kills: script_party_kills,
                party_captures: script_party_captures,
                party_turncoats: script_party_turncoats,
                revealed: script_areas,
                flashed_buttons: script_flashes,
                ..script::ScriptState::default()
            },
            research,
            manufacturing,
            research_order,
            research_step,
            research_progress,
            sacrifices,
            sacrifices_made: 0,
            available_rooms,
            available_creatures,
            portal_roster,
            available_traps,
            available_doors,
            available_spells,
            heart_hp,
            heart_max,
            heart_killed_by: None,
            grid,
            creatures,
            group,
            group_cap: 8,
            heroes,
            hero_trees,
            gem_carriers,
            rivals,
            traps,
            doors,
            gold_piles,
            portal_gems,
            specials,
            spellbooks,
            crates,
            spares,
            bridge_under,
            prisoners,
            heart_at,
            gate_at,
            curves,
            waves_spawned,
            waves_total,
            placed_heroes,
            summon_cooldown,
            log: vec!["Game resumed.".to_string()],
            outcome,
            campaign_complete,
            gem_claimed,
            boss_slain,
            portal_arrivals,
            portal_block,
            portal_walks,
            portal_walk_base,
            portal_walk_interval,
            chickens,
            hatchery_base,
            chicken_cap,
            hatchery_last,
            heroes_slain,
            score,
            events: Vec::new(),
            dig_orders,
            possessed: None,
            possessed_target: None,
            possessed_target_tick: 0,
            next_id,
            rng: Rng(rng_state),
        };
        // Format 57 stores each room's walk record. Older saves kept one
        // stamp per side, so it seeds every room that side holds; their
        // admissions were never written and start at zero.
        let keeper = world.keeper_id();
        if let Some(stamp) = legacy_portal_walk {
            let rooms = keeper_portal_rooms(&world.grid, keeper);
            for room in rooms {
                world.portal_walks.insert(
                    room,
                    PortalWalk {
                        stamp,
                        admitted: 0,
                    },
                );
            }
        }
        for rival in &mut world.rivals {
            if let Some(stamp) = rival_walks.remove(&rival.id) {
                let rooms = rival_portal_rooms(&world.grid, rival.id);
                for room in rooms {
                    rival.portal_walks.insert(
                        room,
                        PortalWalk {
                            stamp,
                            admitted: 0,
                        },
                    );
                }
            }
            if let Some(walks) = rival_portal_walks.remove(&rival.id) {
                rival.portal_walks.extend(walks);
            }
            rival.killed_by = rival_killed_by.remove(&rival.id);
        }
        // Rival availability arrived in format 49. Older saves had one shared
        // list per realm, so their rivals take the Keeper's lists back.
        let keeper_rooms = world.available_rooms.clone();
        let keeper_spells = world.available_spells.clone();
        let keeper_traps = world.available_traps.clone();
        let keeper_doors = world.available_doors.clone();
        let keeper_order = world.research_order.clone();
        for rival in &mut world.rivals {
            let id = rival.id;
            rival.available_rooms = rival_rooms
                .remove(&id)
                .unwrap_or_else(|| keeper_rooms.clone());
            rival.available_spells = rival_spells
                .remove(&id)
                .unwrap_or_else(|| keeper_spells.clone());
            rival.available_traps = rival_traps
                .remove(&id)
                .unwrap_or_else(|| keeper_traps.clone());
            rival.available_doors = rival_doors
                .remove(&id)
                .unwrap_or_else(|| keeper_doors.clone());
            rival.research_order = rival_orders
                .remove(&id)
                .unwrap_or_else(|| keeper_order.clone());
            if let Some((step, progress)) = rival_research.remove(&id) {
                rival.research_step = step.min(rival.research_order.len());
                rival.research_progress = progress;
            }
        }
        let curves = world.curves;
        for creature in &mut world.creatures {
            creature.curves = curves;
        }
        Ok(world)
    }
}

/// Read one number when the save carries it, or zero when it stops early.
fn take_opt_num<'a>(parts: &mut impl Iterator<Item = &'a str>) -> u32 {
    parts
        .next()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0)
}

fn take_num<'a>(parts: &mut impl Iterator<Item = &'a str>, key: &str) -> Result<u32, String> {
    parts
        .next()
        .ok_or_else(|| format!("{key}: missing value"))?
        .parse()
        .map_err(|_| format!("{key}: bad number"))
}

/// Parse one `x:y:stamp:admitted` portal walk token.
fn parse_portal_walk(token: &str) -> Option<((i32, i32), PortalWalk)> {
    let mut fields = token.split(':');
    let x = fields.next()?.parse().ok()?;
    let y = fields.next()?.parse().ok()?;
    let stamp = fields.next()?.parse().ok()?;
    let admitted = fields.next()?.parse().ok()?;
    if fields.next().is_some() {
        return None;
    }
    Some(((x, y), PortalWalk { stamp, admitted }))
}

/// Move a creature one step and turn it to face that step.
fn face_step(creature: &mut Creature, step: (i32, i32)) {
    let delta = (step.0 - creature.at.0, step.1 - creature.at.1);
    if delta != (0, 0) {
        creature.facing = delta;
    }
    creature.at = step;
}

fn step_creature(
    creature: &mut Creature,
    grid: &mut Grid,
    doors: &mut [Door],
    side: u8,
    target: (i32, i32),
) {
    if creature.move_cooldown > 0 || creature.at == target {
        return;
    }
    if let Some(step) = path_step_for(grid, doors, side, creature.at, target) {
        face_step(creature, step);
        creature.move_cooldown = creature.kind.move_cooldown();
    } else {
        break_blocking_door(creature, grid, doors, side, target);
    }
}

/// One creature's turn against a door of another side that is in its way:
/// break it when adjacent, otherwise take a step toward it.
///
/// Only a door that is actually the obstruction is attacked. If the target is
/// unreachable even with every door open, the creature stays where it is.
fn break_blocking_door(
    creature: &mut Creature,
    grid: &mut Grid,
    doors: &mut [Door],
    side: u8,
    target: (i32, i32),
) -> bool {
    if creature.stun > 0
        || creature.frozen > 0
        || path_step(grid, creature.at, target, true).is_none()
    {
        return false;
    }
    let Some(index) = doors
        .iter()
        .enumerate()
        .filter(|(_, door)| door.kind.blocks_everyone() || door.owner != side)
        .min_by_key(|(_, door)| {
            (door.at.0 - creature.at.0).abs() + (door.at.1 - creature.at.1).abs()
        })
        .map(|(index, _)| index)
    else {
        return false;
    };
    let door_at = doors[index].at;
    let distance = (door_at.0 - creature.at.0).abs() + (door_at.1 - creature.at.1).abs();
    if distance <= 1 {
        if creature.cooldown > 0 {
            return true;
        }
        doors[index].hp -= creature.damage();
        creature.cooldown = CREATURE_ATTACK_COOLDOWN;
        if doors[index].kind == DoorKind::Magic && doors[index].retaliate == 0 {
            creature.take_damage(MAGIC_DOOR_DAMAGE);
            doors[index].retaliate = MAGIC_DOOR_RECHARGE;
        }
        if doors[index].hp <= 0 {
            grid.set(door_at.0, door_at.1, Tile::Floor);
        }
        return true;
    }
    if creature.move_cooldown == 0 {
        if let Some(step) = path_step_for(grid, doors, side, creature.at, door_at) {
            face_step(creature, step);
            creature.move_cooldown = creature.kind.move_cooldown();
        }
    }
    true
}

/// The tile of the first intruder of `owner`'s opposite side standing on `at`.
fn intruder_at(
    at: (i32, i32),
    owner: u8,
    keeper: u8,
    heroes: &[Hero],
    creatures: &[Creature],
) -> Option<(i32, i32)> {
    if owner != GOOD_PLAYER {
        if let Some(hero) = heroes.iter().find(|hero| hero.at == at && hero.hp > 0) {
            return Some(hero.at);
        }
    }
    if let Some(creature) = creatures.iter().find(|creature| {
        creature.at == at && creature.hp > 0 && creature_side(creature, keeper) != owner
    }) {
        return Some(creature.at);
    }
    None
}

/// The Keeper a creature fights for. Zero is the human Keeper, which is how
/// saves written before rival Keepers existed read.
fn creature_side(creature: &Creature, keeper: u8) -> u8 {
    if creature.owner == 0 {
        keeper
    } else {
        creature.owner
    }
}

/// Queue every trap of `owner` on a tile next to `index`, returning how many.
fn activate_neighbours(
    traps: &[Trap],
    index: usize,
    owner: u8,
    target: (i32, i32),
    pending: &mut Vec<(usize, (i32, i32))>,
) -> usize {
    let at = traps[index].at;
    let mut queued = 0;
    for (other, trap) in traps.iter().enumerate() {
        if other == index || trap.charges == 0 || trap.owner != owner {
            continue;
        }
        if (trap.at.0 - at.0).abs() + (trap.at.1 - at.1).abs() == 1 {
            pending.push((other, target));
            queued += 1;
        }
    }
    queued
}

/// One sentry volley: the nearest intruder in range takes a bolt.
fn fire_sentry(
    at: (i32, i32),
    owner: u8,
    keeper: u8,
    heroes: &mut [Hero],
    creatures: &mut [Creature],
) -> bool {
    let distance = |pos: (i32, i32)| (pos.0 - at.0).abs() + (pos.1 - at.1).abs();
    let hero_target = if owner != GOOD_PLAYER {
        heroes
            .iter()
            .filter(|hero| hero.hp > 0 && distance(hero.at) <= SENTRY_RANGE)
            .min_by_key(|hero| distance(hero.at))
            .map(|hero| hero.at)
    } else {
        None
    };
    let creature_target = creatures
        .iter()
        .filter(|creature| {
            creature.hp > 0
                && creature_side(creature, keeper) != owner
                && distance(creature.at) <= SENTRY_RANGE
        })
        .min_by_key(|creature| distance(creature.at))
        .map(|creature| creature.at);
    if hero_target.is_none() && creature_target.is_none() {
        return false;
    }
    if let Some(target) = hero_target {
        for hero in heroes.iter_mut().filter(|hero| hero.at == target) {
            hero.hp -= SENTRY_DAMAGE;
        }
    }
    if let Some(target) = creature_target {
        for creature in creatures
            .iter_mut()
            .filter(|creature| creature.at == target)
        {
            creature.take_damage(SENTRY_DAMAGE);
        }
    }
    true
}

/// Resolve one trap's effect on the intruders in its reach. Returns whether it
/// found anyone to affect, which is when a charge is spent.
fn fire_trap_effect(
    kind: TrapKind,
    at: (i32, i32),
    owner: u8,
    keeper: u8,
    heroes: &mut Vec<Hero>,
    creatures: &mut Vec<Creature>,
    newly_afraid: &mut Vec<script::Subject>,
    boulders: &mut Vec<RollingBoulder>,
    logs: &mut Vec<&'static str>,
) -> bool {
    let radius = kind.radius();
    let within = |pos: (i32, i32)| (pos.0 - at.0).abs() + (pos.1 - at.1).abs() <= radius;
    // A trap only ever hurts the other side. The gate and the damage loops
    // share these two predicates so a trap never catches its owner's own
    // creatures (or a hero trap its own heroes) when it fires.
    let foe_hero = |hero: &Hero| owner != GOOD_PLAYER && hero.hp > 0 && within(hero.at);
    let foe_creature = |creature: &Creature| {
        creature.hp > 0 && creature_side(creature, keeper) != owner && within(creature.at)
    };
    let hits_heroes = heroes.iter().any(foe_hero);
    let hits_creatures = creatures.iter().any(foe_creature);
    if !hits_heroes && !hits_creatures {
        return false;
    }
    match kind {
        TrapKind::Spike => {
            for hero in heroes.iter_mut().filter(|hero| foe_hero(hero)) {
                hero.hp -= kind.damage();
            }
            for creature in creatures.iter_mut().filter(|creature| foe_creature(creature)) {
                creature.take_damage(kind.damage());
            }
            logs.push("Spikes erupt from the floor.");
        }
        TrapKind::Lightning => {
            for hero in heroes.iter_mut().filter(|hero| foe_hero(hero)) {
                hero.hp -= kind.damage();
            }
            for creature in creatures.iter_mut().filter(|creature| foe_creature(creature)) {
                creature.take_damage(kind.damage());
            }
            logs.push("A lightning trap discharges.");
        }
        TrapKind::Gas => {
            for hero in heroes.iter_mut().filter(|hero| foe_hero(hero)) {
                hero.hp -= kind.damage();
                hero.poison = 14;
            }
            for creature in creatures.iter_mut().filter(|creature| foe_creature(creature)) {
                creature.take_damage(kind.damage());
            }
            logs.push("Poison gas floods the corridor.");
        }
        TrapKind::Fireburst => {
            for hero in heroes.iter_mut().filter(|hero| foe_hero(hero)) {
                hero.hp -= kind.damage();
            }
            for creature in creatures.iter_mut().filter(|creature| foe_creature(creature)) {
                creature.take_damage(kind.damage());
            }
            logs.push("A fireburst trap detonates.");
        }
        TrapKind::Boulder => {
            // The `Boulder` shot row carries no damage: its impact handler
            // `0x4A5AF0` creates the `Objects.kwd` row 74 object at the impact
            // tile (`0x4AE5F0`), looks up the thing standing there
            // (vtable `+0x1D8`), and destroys it outright through
            // `0x44C1C0(thing, 3, ..)` and vtable `+0x20` (`0x4A5B91`..
            // `0x4A5BA7`) before starting the roll. So the spawn is a crush,
            // not a damage number.
            //
            // The roll is state 17 (`SetState(0x11)` at `0x4A5CBE`, handler
            // `0x4983D0`), which the port now runs as a [`RollingBoulder`]:
            // `0x497E70` walks it at variable 158 / the cadence (1228 units,
            // slowing to half as it wears), `0x44C760` tells it when the cell
            // ahead is blocked, `0x4979B0` kills what it reaches for the
            // victim's own maximum health, `0x498110` wears it on water
            // (health/10), lava (health/6) and the centre of a Portal, Temple
            // or Combat Pit (health/3), and the state shatters it at 4000
            // (variable 157).
            //
            // The spawner aimed the shot from the trap at its victim, and the
            // aim angle became the object's velocity (`+0x149`/`+0x14D`), so
            // the roll starts toward the intruder the trap caught. The port
            // keeps four directions, not the engine's eight, and rounds that
            // aim to the dominant axis.
            let target = heroes
                .iter()
                .filter(|hero| foe_hero(hero))
                .map(|hero| hero.at)
                .chain(
                    creatures
                        .iter()
                        .filter(|creature| foe_creature(creature))
                        .map(|creature| creature.at),
                )
                .next();
            let dir = match target {
                Some(target) if target != at => {
                    let dx = target.0 - at.0;
                    let dy = target.1 - at.1;
                    if dx.abs() >= dy.abs() {
                        (dx.signum(), 0)
                    } else {
                        (0, dy.signum())
                    }
                }
                // The victim was on the trap tile itself, so the shot had no
                // angle; roll east and let the cell tests turn the boulder.
                _ => (1, 0),
            };
            boulders.push(RollingBoulder {
                at,
                dir,
                step: 0,
                health: BOULDER_HEALTH,
                wear: 0,
                owner,
            });
            for hero in heroes.iter_mut().filter(|hero| foe_hero(hero)) {
                hero.hp = 0;
            }
            for creature in creatures.iter_mut().filter(|creature| foe_creature(creature)) {
                creature.take_damage(creature.hp);
            }
            logs.push("A boulder crashes down and rolls.");
        }
        TrapKind::Alarm => {
            // An alarm alerts the good side, whoever laid it. Its `Alarm`
            // shot carries the shipped 5 damage, but a hero's own alarm never
            // hurts the heroes it is warning.
            for hero in heroes.iter_mut().filter(|_| owner != GOOD_PLAYER) {
                hero.hp -= kind.damage();
                hero.enraged = 200;
            }
            logs.push("An alarm trap shrieks; the heroes fly into a rage.");
        }
        TrapKind::Freeze => {
            for hero in heroes.iter_mut().filter(|hero| foe_hero(hero)) {
                hero.hp -= kind.damage();
                // A weak intruder shatters in the ice instead of thawing.
                if hero.hp * 100 <= hero.max_hp * FREEZE_SHATTER_PERCENT {
                    hero.hp = 0;
                } else {
                    hero.frozen = hero.frozen.max(FREEZE_DURATION);
                }
            }
            for creature in creatures.iter_mut().filter(|creature| foe_creature(creature)) {
                creature.take_damage(kind.damage());
                if creature.hp * 100 <= creature.max_hp() * FREEZE_SHATTER_PERCENT {
                    creature.hp = 0;
                } else {
                    creature.frozen = creature.frozen.max(FREEZE_DURATION);
                }
            }
            logs.push("An icy blast freezes the intruders solid.");
        }
        TrapKind::Fear => {
            for hero in heroes.iter_mut().filter(|hero| foe_hero(hero)) {
                if hero.fear == 0 {
                    newly_afraid.push(script::Subject::Hero(hero.id));
                }
                hero.fear = hero.fear.max(FEAR_DURATION);
            }
            for creature in creatures.iter_mut().filter(|creature| foe_creature(creature)) {
                if creature.fear == 0 {
                    newly_afraid.push(script::Subject::Creature(creature.id));
                }
                creature.fear = creature.fear.max(FEAR_DURATION);
            }
            logs.push("A wave of dread sends the intruders fleeing.");
        }
        // These are resolved by their own branches in `run_traps`.
        TrapKind::Sentry | TrapKind::Trigger | TrapKind::GuardPost => return false,
    }
    true
}

/// The nearest claimed portal of `owner`, so a rival's portal never feeds the
/// player's arrivals.
fn nearest_owned_portal(grid: &Grid, from: (i32, i32), owner: u8) -> Option<(i32, i32)> {
    let mut best: Option<(i32, (i32, i32))> = None;
    for y in 0..grid.height() {
        for x in 0..grid.width() {
            if grid.get(x, y) != Some(Tile::ClaimedPortal) {
                continue;
            }
            // A portal with no owner belongs to the human Keeper, the way
            // generated maps and saves before ownership read.
            let portal_owner = grid.owner(x, y);
            if portal_owner != 0 && portal_owner != owner {
                continue;
            }
            let distance = (x - from.0).abs() + (y - from.1).abs();
            if best.map(|(nearest, _)| distance < nearest).unwrap_or(true) {
                best = Some((distance, (x, y)));
            }
        }
    }
    best.map(|(_, at)| at)
}

/// Whether one rival's own lists already hold a research target.
fn rival_has_target(rival: &RivalKeeper, target: ResearchTarget) -> bool {
    match target {
        ResearchTarget::Room(room) => rival.room_available(room),
        ResearchTarget::Creature(kind) => rival.roster.contains(&kind),
        ResearchTarget::Trap(kind) => rival.available_traps.contains(&kind),
        ResearchTarget::Spell(spell) => rival.available_spells.contains(&spell),
    }
}

/// The nearest portal tile `owner` holds, claimed or still raw.
///
/// A rival's map paints its portal in its own colour; the human Keeper's
/// generated level uses a claimed portal. Both are the same room to the
/// original, so either kind can feed the rival's draw.
fn rival_portal(grid: &Grid, from: (i32, i32), owner: u8) -> Option<(i32, i32)> {
    let mut best: Option<(i32, (i32, i32))> = None;
    for y in 0..grid.height() {
        for x in 0..grid.width() {
            if !matches!(grid.get(x, y), Some(Tile::Portal | Tile::ClaimedPortal)) {
                continue;
            }
            if grid.owner(x, y) != owner {
                continue;
            }
            let distance = (x - from.0).abs() + (y - from.1).abs();
            if best.map(|(nearest, _)| distance < nearest).unwrap_or(true) {
                best = Some((distance, (x, y)));
            }
        }
    }
    best.map(|(_, at)| at)
}

/// Each claimed portal room the human Keeper holds, one entry per connected
/// group of tiles, named by its first tile in scan order.
///
/// `FUN_004d10a0` runs once per portal room, so that is the unit which keeps
/// a walk record. A portal with no owner belongs to the human Keeper, the way
/// generated maps and saves before ownership read.
fn keeper_portal_rooms(grid: &Grid, owner: u8) -> Vec<(i32, i32)> {
    portal_rooms(grid, |x, y| {
        if grid.get(x, y) != Some(Tile::ClaimedPortal) {
            return false;
        }
        let portal_owner = grid.owner(x, y);
        portal_owner == 0 || portal_owner == owner
    })
}

/// Each portal room `owner` holds, claimed or still raw, one entry per
/// connected group of tiles.
fn rival_portal_rooms(grid: &Grid, owner: u8) -> Vec<(i32, i32)> {
    portal_rooms(grid, |x, y| {
        matches!(grid.get(x, y), Some(Tile::Portal | Tile::ClaimedPortal))
            && grid.owner(x, y) == owner
    })
}

/// One tile per connected group of tiles the predicate accepts: its first in
/// scan order. The original counts portal things, not slabs, so a group of
/// adjacent portal tiles is one room.
fn portal_rooms(grid: &Grid, is_portal: impl Fn(i32, i32) -> bool) -> Vec<(i32, i32)> {
    let mut seen = vec![false; (grid.width() * grid.height()) as usize];
    let index = |x: i32, y: i32| (y * grid.width() + x) as usize;
    let mut rooms = Vec::new();
    for y in 0..grid.height() {
        for x in 0..grid.width() {
            if !is_portal(x, y) || seen[index(x, y)] {
                continue;
            }
            rooms.push((x, y));
            let mut stack = vec![(x, y)];
            seen[index(x, y)] = true;
            while let Some((cx, cy)) = stack.pop() {
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let (nx, ny) = (cx + dx, cy + dy);
                    if nx < 0 || ny < 0 || nx >= grid.width() || ny >= grid.height() {
                        continue;
                    }
                    if is_portal(nx, ny) && !seen[index(nx, ny)] {
                        seen[index(nx, ny)] = true;
                        stack.push((nx, ny));
                    }
                }
            }
        }
    }
    rooms
}

/// The creature allowance of `owner`'s portals: fifteen for the first and
/// five for each further one, the shipped variables 73 and 177.
///
/// A portal room is several adjacent portal tiles, and the original counts
/// portal things, not slabs, so one connected group is one portal.
fn rival_portal_allowance(grid: &Grid, owner: u8) -> usize {
    let portals = rival_portal_rooms(grid, owner).len();
    if portals == 0 {
        0
    } else {
        15 + 5 * (portals - 1)
    }
}

/// Room tiles a computer Keeper wants for an army of `army` creatures.
///
/// The shipped `Rooms.kwd` rows carry no recovered capacity rule, and the
/// original's per-player build list is not decoded, so this is the port's own
/// plan: one Lair tile per living creature and one Hatchery tile per two, with
/// every other room at [`RIVAL_ROOM_SIZE`]. The army-sized rooms therefore keep
/// growing while the creatures they serve do, and the rest of the dungeon
/// stays at its fixed shape.
pub fn rival_room_target(room: RoomKind, army: usize) -> usize {
    match room {
        RoomKind::Lair => RIVAL_ROOM_SIZE.max(army),
        RoomKind::Hatchery => RIVAL_ROOM_SIZE.max((army + 1) / 2),
        _ => RIVAL_ROOM_SIZE,
    }
}

/// The rival whose dungeon-heart tile stands on or next to `at`.
fn rival_heart_under(grid: &Grid, rivals: &[RivalKeeper], at: (i32, i32)) -> Option<usize> {
    for (index, rival) in rivals.iter().enumerate() {
        if !rival.alive() {
            continue;
        }
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (x, y) = (at.0 + dx, at.1 + dy);
                if grid.get(x, y) == Some(Tile::Heart) && grid.owner(x, y) == rival.id {
                    return Some(index);
                }
            }
        }
    }
    None
}

/// Whether `at` stands beside a tile of the human Keeper's heart. Unclaimed
/// ground reads as the Keeper's, the way the library seats do.
fn keeper_heart_under(grid: &Grid, keeper: u8, at: (i32, i32)) -> bool {
    for dy in -1..=1 {
        for dx in -1..=1 {
            let (x, y) = (at.0 + dx, at.1 + dy);
            if grid.get(x, y) == Some(Tile::Heart) {
                let owner = grid.owner(x, y);
                if owner == keeper || owner == 0 {
                    return true;
                }
            }
        }
    }
    false
}

fn nearest_hero(heroes: &[Hero], from: (i32, i32)) -> Option<usize> {
    heroes
        .iter()
        .enumerate()
        .min_by_key(|(_, hero)| (hero.at.0 - from.0).abs() + (hero.at.1 - from.1).abs())
        .map(|(index, _)| index)
}

fn nearest_door_index(doors: &[Door], from: (i32, i32), side: u8) -> Option<usize> {
    doors
        .iter()
        .enumerate()
        .filter(|(_, door)| door.kind.blocks_everyone() || door.owner != side)
        .min_by_key(|(_, door)| (door.at.0 - from.0).abs() + (door.at.1 - from.1).abs())
        .map(|(index, _)| index)
}

fn creature_for_hero(kind: HeroKind) -> CreatureKind {
    match kind {
        HeroKind::Guard | HeroKind::Thief | HeroKind::Rogue => CreatureKind::Goblin,
        HeroKind::Dwarf | HeroKind::Giant => CreatureKind::Troll,
        HeroKind::ElvenArcher | HeroKind::Fairy | HeroKind::Firefly => CreatureKind::DarkElf,
        HeroKind::Knight => CreatureKind::BlackKnight,
        HeroKind::Monk | HeroKind::Chicken => CreatureKind::Skeleton,
        HeroKind::Wizard => CreatureKind::Warlock,
        HeroKind::BlackKnight => CreatureKind::DarkAngel,
    }
}

/// How many heroes wave `wave` sends on campaign `level`.
fn wave_size(level: u32, wave: u32, difficulty: Difficulty) -> usize {
    (((2 + wave + level / 4) as i32).saturating_add(difficulty.wave_bonus())).max(1) as usize
}

/// Names of the heroes a wave can contain, for the Sight of Evil report.
fn wave_roster(level: u32, wave: u32, total: u32) -> String {
    let pool = hero_pool(level, wave, total);
    let mut names: Vec<&str> = Vec::new();
    for kind in pool {
        if !names.contains(&kind.name()) {
            names.push(kind.name());
        }
    }
    names.join(", ")
}

/// The hero pool for a wave, in unlock order.
fn hero_pool(level: u32, wave: u32, total: u32) -> Vec<HeroKind> {
    let progress = level + wave * 2 + total.saturating_sub(wave) / 2;
    let mut pool = vec![HeroKind::Guard, HeroKind::Thief, HeroKind::Dwarf];
    // The thresholds are the port's own ramp, standing in for the map scripts
    // that decide which heroes a realm sends. A knight (400 hp, 30 damage)
    // against a goblin (150 hp, 10 damage) is a fight the Keeper cannot win,
    // and at the first thresholds level 7 opened with knights on wave one: its
    // scripted runs lost at wave three whatever the economy did. Knights and
    // monks now arrive once the campaign has taught the player to answer them.
    if progress >= 6 {
        pool.push(HeroKind::ElvenArcher);
    }
    if progress >= 16 {
        pool.push(HeroKind::Knight);
        pool.push(HeroKind::Monk);
    }
    if progress >= 24 {
        pool.push(HeroKind::Wizard);
        pool.push(HeroKind::Fairy);
    }
    if progress >= 30 {
        pool.push(HeroKind::Giant);
        pool.push(HeroKind::BlackKnight);
    }
    pool
}

fn composition(level: u32, wave: u32, count: usize, total: u32, rng: &mut Rng) -> Vec<HeroKind> {
    let pool = hero_pool(level, wave, total);
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let index = rng.range(0, pool.len() as i32 - 1) as usize;
        out.push(pool[index]);
    }
    out
}

/// Build a campaign level: a hall around the heart, an L-shaped corridor to
/// the hero gate, five diggable seams and one gem seam.
fn generate_level(level: u32, seed: u64) -> (Grid, (i32, i32), (i32, i32)) {
    let mut grid = Grid::filled(MAP_WIDTH, MAP_HEIGHT, Tile::Rock);
    let index = level as usize % CAMPAIGN_LEVELS as usize;
    let heart = [
        (19, 11),
        (8, 12),
        (20, 15),
        (7, 7),
        (20, 11),
        (12, 8),
        (30, 16),
        (5, 17),
        (33, 11),
        (19, 12),
        (10, 6),
        (29, 6),
        (16, 18),
        (34, 14),
        (6, 12),
        (23, 5),
        (31, 20),
        (7, 8),
        (15, 3),
        (22, 13),
    ][index];
    let gate = [
        (36, 12),
        (33, 6),
        (20, 2),
        (33, 19),
        (2, 12),
        (36, 4),
        (2, 4),
        (36, 20),
        (4, 2),
        (34, 20),
        (2, 20),
        (38, 18),
        (38, 2),
        (2, 2),
        (36, 15),
        (4, 15),
        (38, 2),
        (36, 20),
        (28, 21),
        (38, 22),
    ][index];

    // Starting hall.
    grid.fill_rect(heart.0 - 5, heart.1 - 3, 11, 7, Tile::Dirt);
    grid.fill_rect(heart.0 - 1, heart.1 - 1, 3, 3, Tile::Heart);

    // Gate landing.
    grid.fill_rect(gate.0 - 1, gate.1 - 1, 3, 3, Tile::Dirt);
    grid.set(gate.0, gate.1, Tile::HeroGate);

    // L-shaped corridor from the hall to the gate.
    let mut cursor = heart;
    while cursor.0 != gate.0 {
        cursor.0 += if gate.0 > cursor.0 { 1 } else { -1 };
        if grid.get(cursor.0, cursor.1) != Some(Tile::HeroGate) {
            grid.set(cursor.0, cursor.1, Tile::Dirt);
        }
    }
    while cursor.1 != gate.1 {
        cursor.1 += if gate.1 > cursor.1 { 1 } else { -1 };
        if grid.get(cursor.0, cursor.1) != Some(Tile::HeroGate) {
            grid.set(cursor.0, cursor.1, Tile::Dirt);
        }
    }

    // Seams, deterministic per level and seed, always in untouched rock and
    // never on top of the hall or the corridor.
    let mut rng = Rng(seed
        .wrapping_mul(0xD1B5_4A32_D192_ED03)
        .wrapping_add(level as u64 * 0x9E37_79B9)
        | 1);

    // A sealed 3x3 portal chamber. Players must dig to it before an imp can
    // claim the portal, exactly as the original hides its portals in rock.
    for _ in 0..400 {
        let x = rng.range(3, MAP_WIDTH - 4);
        let y = rng.range(3, MAP_HEIGHT - 4);
        if manhattan((x, y), heart) < 7 || manhattan((x, y), gate) < 7 {
            continue;
        }
        let mut clear = true;
        for dy in -1..=1 {
            for dx in -1..=1 {
                if grid.get(x + dx, y + dy) != Some(Tile::Rock) {
                    clear = false;
                }
            }
        }
        if clear {
            grid.fill_rect(x - 1, y - 1, 3, 3, Tile::Dirt);
            grid.set(x, y, Tile::Portal);
            break;
        }
    }

    let mut placed = 0;
    let mut attempts = 0;
    while placed < 5 && attempts < 200 {
        attempts += 1;
        let x = rng.range(2, MAP_WIDTH - 5);
        let y = rng.range(2, MAP_HEIGHT - 4);
        if manhattan((x, y), heart) < 7 || manhattan((x, y), gate) < 7 {
            continue;
        }
        let mut clear = true;
        for dy in -1..=2 {
            for dx in -1..=3 {
                if grid.get(x + dx, y + dy) != Some(Tile::Rock) {
                    clear = false;
                }
            }
        }
        if !clear {
            continue;
        }
        let tile = if placed == 4 { Tile::Gems } else { Tile::Gold };
        grid.fill_rect(x, y, 3, 2, tile);
        placed += 1;
    }

    (grid, heart, gate)
}

fn manhattan(a: (i32, i32), b: (i32, i32)) -> i32 {
    (a.0 - b.0).abs() + (a.1 - b.1).abs()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_world() -> World {
        let mut world = World::campaign(7);
        for y in 0..MAP_HEIGHT {
            for x in 0..MAP_WIDTH {
                let tile = world.grid.get(x, y).unwrap();
                if !matches!(tile, Tile::Heart | Tile::HeroGate) {
                    world.grid.set(x, y, Tile::Floor);
                }
            }
        }
        world
    }

    #[test]
    fn creature_events_drive_the_script_hooks() {
        let mut world = open_world();
        let node = |kind| script::ScriptNode {
            id: 1,
            next: 0,
            child: 0,
            repeats: 1,
            tag: script::CONDITION,
            kind,
            params: [0; 8],
        };
        assert!(
            !world.script_holds(&node(6)),
            "nothing has been attacked yet"
        );
        assert!(!world.script_holds(&node(4)), "nothing has died yet");
        world.script_state.creatures_attacked = 1;
        assert!(
            !world.script_holds(&node(6)),
            "an attack is raised on the creature's tree, not polled"
        );
        assert!(!world.script_holds(&node(4)));
        world.script_state.creatures_killed = 1;
        assert!(
            !world.script_holds(&node(4)),
            "a death is raised too, so the level hook stays false"
        );

        world.script_state.creatures_created = 4;
        world.script_state.creatures_dying = 1;
        world.script_state.creatures_tortured = 2;
        world.script_state.slaps = 3;
        world.script_state.creatures_picked_up = 5;
        world.script_state.creatures_dropped = 6;
        world.script_state.transition_ended = false;
        world.script_state.party_members.insert(2, vec![41, 42]);
        world.script_state.party_kills.insert(2, 1);
        world.script_state.party_captures.insert(2, 1);
        world.script_state.party_turncoats.insert(2, vec![42]);
        world.script_state.keeper_spells_cast.insert(12, 2);
        world.script_state.gui_buttons.insert((1, 2), 3);
        world.script_state.revealed.push(21);
        world.script_state.flashed_buttons.push((1, 2));
        world.script_state.alliances.push((4, 7));

        let text = world.save_text();
        let loaded = World::load_text(&text).unwrap();
        assert_eq!(loaded.script_state.creatures_attacked, 1);
        assert_eq!(loaded.script_state.creatures_killed, 1);
        assert_eq!(loaded.script_state.creatures_created, 4);
        assert_eq!(loaded.script_state.creatures_dying, 1);
        assert_eq!(loaded.script_state.creatures_tortured, 2);
        assert_eq!(loaded.script_state.slaps, 3);
        assert_eq!(loaded.script_state.creatures_picked_up, 5);
        assert_eq!(loaded.script_state.creatures_dropped, 6);
        assert!(
            !loaded.script_state.transition_ended,
            "a save holds the front end's transition"
        );
        assert_eq!(loaded.script_state.alliances, vec![(4, 7)]);
        assert!(loaded.script_state.allied(7, 4));
        assert_eq!(
            loaded.script_state.party_members.get(&2),
            Some(&vec![41, 42])
        );
        assert_eq!(loaded.script_state.party_kills(2), 1);
        assert_eq!(loaded.script_state.party_captures(2), 1);
        assert_eq!(
            loaded.script_state.party_turncoats.get(&2),
            Some(&vec![42]),
            "a converted member survives the round trip"
        );
        assert_eq!(loaded.script_state.keeper_spell_casts(12), 2);
        assert_eq!(loaded.script_state.gui_button_presses(1, 2), 3);
        assert_eq!(loaded.script_state.revealed, vec![21]);
        assert_eq!(loaded.script_state.flashed_buttons, vec![(1, 2)]);
        assert_eq!(text, loaded.save_text());
    }

    #[test]
    fn saves_keep_authored_codes_and_owners() {
        let mut world = World::campaign(1);
        // A map's Reinforced Wall and a Good Player floor tile.
        world.grid.set(3, 3, Tile::Rock);
        world.grid.set_terrain_code(3, 3, 9);
        world.grid.set_owner(3, 3, 3);
        world.grid.set(4, 3, Tile::Floor);
        world.grid.set_owner(4, 3, 1);
        let text = world.save_text();
        let loaded = World::load_text(&text).unwrap();
        assert_eq!(loaded.grid.get(3, 3), Some(Tile::Rock));
        assert_eq!(loaded.grid.terrain_code(3, 3), 9);
        assert_eq!(loaded.grid.owner(3, 3), 3);
        assert_eq!(loaded.grid.owner(4, 3), 1);
        assert_eq!(text, loaded.save_text());
    }

    #[test]
    fn slaps_dying_creatures_and_party_deaths_feed_the_script() {
        let mut world = open_world();
        let at = world.creatures[0].at;
        let created = world.script_state.creatures_created;
        world.slap(at.0, at.1).unwrap();
        assert_eq!(world.script_state.slaps, 1);

        world.summon(CreatureKind::Goblin).unwrap();
        assert_eq!(world.script_state.creatures_created, created + 1);

        world.creatures[0].hp = 0;
        world.step();
        assert!(world.script_state.creatures_dying >= 1);
        assert!(world.script_state.creatures_killed >= 1);

        let mut world = open_world();
        let id = world.next_id;
        world.next_id += 1;
        world.heroes.push(Hero {
            id,
            kind: HeroKind::Guard,
            level: 1,
            at: world.heart_at,
            hp: 0,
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
        });
        world.script_state.party_members.insert(2, vec![id]);
        world.step();
        assert_eq!(world.script_state.party_kills(2), 1);
        assert_eq!(world.script_state.party_captures(2), 0);
    }

    #[test]
    fn digging_gold_pays() {
        let mut world = World::campaign(1);
        // The seams are far enough out that the campaign's own waves would
        // batter the heart down first; the dig is what is under test.
        world.campaign = false;
        world.script = None;
        world.waves_total = 0;
        world.heroes.clear();
        let before = world.gold;
        let seam = (6, 4);
        let target = if world.grid.get(seam.0, seam.1) == Some(Tile::Gold) {
            seam
        } else {
            world.grid.find_nearest(world.heart_at, Tile::Gold).unwrap()
        };
        world.dig(target.0, target.1).unwrap();
        // The nearest seam is nine tiles from the heart. One imp works a
        // wall once per eight-tick turn, so the rock in the way and the seam
        // itself take a few thousand ticks; the port pays the mined gold on
        // the collapse only.
        let mut ticks = 0;
        while world.grid.get(target.0, target.1) == Some(Tile::Gold) && ticks < 40_000 {
            world.step();
            ticks += 1;
        }
        assert_ne!(
            world.grid.get(target.0, target.1),
            Some(Tile::Gold),
            "the seam never opened"
        );
        assert!(
            world.gold > before,
            "gold {} did not rise from {}",
            world.gold,
            before
        );
    }

    #[test]
    fn digging_rock_opens_the_map() {
        let mut world = World::campaign(1);
        let rock = (18, 2);
        assert_eq!(world.grid.get(rock.0, rock.1), Some(Tile::Rock));
        world.dig(rock.0, rock.1).unwrap();
        // The imps carve the tunnel at the shipped work rate, one worn wall
        // per eight-tick turn, so this far corner takes thousands of ticks
        // rather than a few hundred. The level's own script and waves would
        // win or lose the level before the tunnel gets there, so both are
        // dropped: what is under test is the order, not the level.
        world.campaign = false;
        world.script = None;
        world.waves_total = 0;
        world.heroes.clear();
        let mut ticks = 0;
        while world.grid.get(rock.0, rock.1) == Some(Tile::Rock) && ticks < 20_000 {
            world.step();
            ticks += 1;
        }
        assert_ne!(
            world.grid.get(rock.0, rock.1),
            Some(Tile::Rock),
            "the order never reached the corner"
        );
    }

    #[test]
    fn tagging_an_area_queues_only_the_tiles_that_can_be_dug() {
        let mut world = World::campaign(1);
        let rock = world
            .grid
            .find_nearest(world.heart_at, Tile::Rock)
            .expect("rock beside the heart");
        let (left, top) = (rock.0 - 1, rock.1 - 1);
        let (right, bottom) = (rock.0 + 1, rock.1 + 1);
        let mut expected = 0;
        for y in top..=bottom {
            for x in left..=right {
                if matches!(
                    world.grid.get(x, y),
                    Some(Tile::Rock | Tile::Gold | Tile::Gems | Tile::Portal)
                ) {
                    expected += 1;
                }
            }
        }
        assert!(expected > 0, "the rectangle holds rock");
        assert_eq!(world.dig_area(left, top, right, bottom), expected);
        assert_eq!(world.dig_orders.len(), expected);
        assert!(
            world
                .dig_orders
                .iter()
                .all(|(x, y)| *x >= left && *x <= right && *y >= top && *y <= bottom),
            "only tiles inside the tag are queued"
        );
        assert!(
            !world.dig_orders.contains(&world.heart_at),
            "the heart is never tagged"
        );
        // The order is idempotent: tagging the same area again adds nothing.
        assert_eq!(world.dig_area(left, top, right, bottom), 0);
    }

    #[test]
    fn building_costs_gold_and_needs_open_ground() {
        let mut world = open_world();
        let before = world.gold;
        world.build(20, 6, 2, 2, RoomKind::Treasury).unwrap();
        assert_eq!(world.gold, before - RoomKind::Treasury.cost() * 4);
        assert_eq!(world.grid.get(20, 6), Some(Tile::Treasury));
        assert_eq!(world.grid.get(21, 7), Some(Tile::Treasury));
        assert!(world.build(20, 6, 1, 1, RoomKind::Lair).is_err());
        assert!(world.build(20, 6, 1, 1, RoomKind::Treasury).is_err());
        // Rock cannot be built on.
        world.grid.set(0, 0, Tile::Rock);
        assert!(world.build(0, 0, 1, 1, RoomKind::Lair).is_err());
    }

    #[test]
    fn a_training_room_stops_at_level_four() {
        let mut world = open_world();
        world.gold = 10_000;
        world.build(20, 6, 2, 2, RoomKind::TrainingRoom).unwrap();
        let mut troll = Creature::new(900, CreatureKind::Troll, (20, 6));
        troll.xp = (TRAINING_ROOM_MAX_LEVEL - 1) * XP_PER_LEVEL;
        let index = world.creatures.len();
        world.creatures.push(troll);
        assert_eq!(world.creatures[index].level(), TRAINING_ROOM_MAX_LEVEL);

        let before = world.creatures[index].xp;
        for _ in 0..40 {
            world.step();
        }
        assert_eq!(
            world.creatures[index].xp, before,
            "the training room cannot teach past level four"
        );

        // One level lower the room still teaches.
        let lower = (TRAINING_ROOM_MAX_LEVEL - 2) * XP_PER_LEVEL;
        world.creatures[index].xp = lower;
        for _ in 0..40 {
            world.step();
        }
        assert!(
            world.creatures[index].xp > lower,
            "below the cap the room trains the creature"
        );
    }

    #[test]
    fn the_training_cap_follows_variable_126() {
        let mut world = open_world();
        world.gold = 10_000;
        world.build(20, 6, 2, 2, RoomKind::TrainingRoom).unwrap();
        world.configure_training_cap(2);
        assert_eq!(world.training_max_level, 2);

        let mut troll = Creature::new(903, CreatureKind::Troll, (20, 6));
        troll.xp = XP_PER_LEVEL;
        let index = world.creatures.len();
        world.creatures.push(troll);
        assert_eq!(world.creatures[index].level(), 2);
        let before = world.creatures[index].xp;
        for _ in 0..40 {
            world.step();
        }
        assert_eq!(
            world.creatures[index].xp, before,
            "the level's own cap stops the room"
        );

        // Out-of-range values leave the cap alone.
        world.configure_training_cap(0);
        world.configure_training_cap(MAX_LEVEL + 1);
        assert_eq!(world.training_max_level, 2);
    }

    #[test]
    fn a_training_room_pays_every_tick() {
        let mut world = open_world();
        world.gold = 10_000;
        world.build(20, 6, 2, 2, RoomKind::TrainingRoom).unwrap();
        let troll = Creature::new(902, CreatureKind::Troll, (20, 6));
        let index = world.creatures.len();
        world.creatures.push(troll);
        let mut gained = Vec::new();
        for _ in 0..12 {
            let before = world.creatures[index].xp;
            world.step();
            if world.creatures[index].job == Job::Train && world.creatures[index].at == (20, 6) {
                gained.push(world.creatures[index].xp - before);
            }
        }
        assert!(!gained.is_empty(), "the creature trains in the room");
        assert_eq!(CreatureKind::Troll.training_rate(), 7, "0xF06 is 30, over 4");
        assert!(
            gained.iter().all(|delta| *delta == CreatureKind::Troll.training_rate()),
            "an untimed action is paid on every update: {gained:?}"
        );
    }

    #[test]
    fn a_combat_pit_trains_past_the_training_cap() {
        let mut world = open_world();
        world.gold = 10_000;
        world.build(30, 6, 2, 2, RoomKind::CombatPit).unwrap();
        let mut troll = Creature::new(901, CreatureKind::Troll, (30, 6));
        troll.xp = (TRAINING_ROOM_MAX_LEVEL - 1) * XP_PER_LEVEL;
        let index = world.creatures.len();
        world.creatures.push(troll);
        let before = world.creatures[index].xp;
        for _ in 0..40 {
            world.step();
        }
        assert!(
            world.creatures[index].xp > before,
            "the combat pit keeps training at level four"
        );
    }

    #[test]
    fn selling_refunds_half_and_removes_the_room() {
        let mut world = open_world();
        world.build(20, 6, 2, 1, RoomKind::Treasury).unwrap();
        let before = world.gold;
        world.sell(20, 6).unwrap();
        assert_eq!(world.grid.get(20, 6), Some(Tile::Floor));
        assert_eq!(world.gold, before + RoomKind::Treasury.cost() / 2);
        assert_eq!(world.grid.get(21, 6), Some(Tile::Treasury));
        assert!(world.sell(20, 6).is_err());
    }

    #[test]
    fn claimed_tiles_pay_their_shipped_terrain_rate() {
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        world.mana = 0;
        let keeper = world.keeper_id();
        let path = world.claimed_mana_rate();
        let (x, y) = world.heart_at;

        // A treasury adds no mana: its `Terrain.kwd` row 9 ships `+0x19c` 0.
        world.gold = 100_000;
        world.build(x + 3, y + 3, 2, 1, RoomKind::Treasury).unwrap();
        assert_eq!(world.claimed_mana_rate(), path, "a treasury pays nothing");

        // A claimed vault is the only room tile the table pays for, and a
        // claimed path is worth one unit a second.
        world.grid.set(x + 1, y, Tile::ManaVault);
        world.grid.set_owner(x + 1, y, keeper);
        assert_eq!(world.claimed_mana_rate(), path + MANA_PER_VAULT_TILE);

        world.tick = TICKS_PER_SECOND as u64 - 1;
        world.step();
        assert_eq!(world.mana, path + MANA_PER_VAULT_TILE);

        // An unclaimed vault belongs to nobody and pays nobody.
        world.grid.set_owner(x + 1, y, 0);
        assert_eq!(world.claimed_mana_rate(), path);
    }

    #[test]
    fn library_produces_research_that_unlocks_summons() {
        let mut world = open_world();
        world.heroes.clear();
        world.creatures.clear();
        world.mana = 200_000;
        world.gold = 5_000;
        assert!(world.summon(CreatureKind::Mistress).is_err());
        world.build(20, 6, 4, 1, RoomKind::Library).unwrap();
        // A library banks its researcher's shipped skill, so it needs a
        // creature that can research in it.
        world.spawn_creature(CreatureKind::Warlock, (18, 6));
        for _ in 0..2_400 {
            // The level's script sends heroes in; a researcher joins the
            // fight instead of studying, so keep the test to the library.
            world.heroes.clear();
            world.step();
        }
        assert!(
            world.research >= CreatureKind::Mistress.research_tier(),
            "research {}",
            world.research
        );
        world.summon(CreatureKind::Mistress).unwrap();
    }

    #[test]
    fn only_a_researcher_banks_points_in_a_library() {
        assert_eq!(CreatureKind::Warlock.research_rate(), 1);
        assert_eq!(CreatureKind::Skeleton.research_rate(), 1);
        assert_eq!(CreatureKind::Vampire.research_rate(), 1);
        assert_eq!(CreatureKind::DarkAngel.research_rate(), 1);
        assert_eq!(CreatureKind::Goblin.research_rate(), 0);
        assert_eq!(CreatureKind::Imp.research_rate(), 0);

        let mut world = open_world();
        world.heroes.clear();
        world.creatures.clear();
        world.gold = 5_000;
        world.build(20, 6, 4, 1, RoomKind::Library).unwrap();
        world.spawn_creature(CreatureKind::Goblin, (18, 6));
        for _ in 0..600 {
            world.step();
        }
        assert_eq!(world.research, 0, "a goblin has no research skill");
        assert!(
            world
                .creatures
                .iter()
                .all(|creature| creature.job != Job::Research),
            "a creature without a research skill never takes the job"
        );
    }

    #[test]
    fn a_high_level_researcher_studies_faster() {
        let mut world = open_world();
        world.heroes.clear();
        world.creatures.clear();
        world.gold = 5_000;
        world.build(20, 6, 4, 1, RoomKind::Library).unwrap();
        world.spawn_creature(CreatureKind::Warlock, (18, 6));
        // The shipped row 17 gives a level-10 researcher 700 % of its skill.
        assert!(world.curves.set(17, 10, 700));
        assert_eq!(world.curves.research_percent(10), 700);
        let xp = world.curves.total_xp_for(10);
        let curves = world.curves;
        let warlock = world
            .creatures
            .iter_mut()
            .find(|creature| creature.kind == CreatureKind::Warlock)
            .unwrap();
        warlock.curves = curves;
        warlock.xp = xp;
        warlock.job = Job::Research;
        assert_eq!(warlock.level(), 10);

        let before = world.research;
        for _ in 0..TICKS_PER_SECOND {
            world.heroes.clear();
            world.step();
        }
        assert_eq!(
            world.research - before,
            7,
            "one skill point at 700 % is seven a second"
        );
    }

    #[test]
    fn creatures_pay_mana_once_a_second_with_the_shipped_cap() {
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        world.mana = 0;
        world.spawn_creature(CreatureKind::Imp, world.heart_at);
        world.spawn_creature(CreatureKind::Imp, world.heart_at);
        world.tick = TICKS_PER_SECOND as u64 - 1;
        world.step();
        assert_eq!(
            world.mana,
            world.claimed_mana_rate() + 2 * MANA_PER_CREATURE,
            "two imps pay 250 each on the mana clock"
        );

        // Variable 235 caps the gross at 500, so a third creature adds
        // nothing on the same clock.
        world.spawn_creature(CreatureKind::Imp, world.heart_at);
        world.mana = 0;
        world.tick = 2 * TICKS_PER_SECOND as u64 - 1;
        world.step();
        assert_eq!(
            world.mana,
            world.claimed_mana_rate() + MANA_INCOME_CAP,
            "the gross income is capped"
        );
    }

    #[test]
    fn the_mana_curve_scales_a_creatures_contribution() {
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        assert!(world.curves.set(10, 4, 25), "row 10 is a curve");
        world.mana = 0;
        world.spawn_creature(CreatureKind::Imp, world.heart_at);
        let index = world.creatures.len() - 1;
        world.creatures[index].xp = world.curves.total_xp_for(4);
        world.tick = TICKS_PER_SECOND as u64 - 1;
        world.step();
        assert_eq!(world.creatures[index].level(), 4);
        assert_eq!(
            world.mana,
            world.claimed_mana_rate() + MANA_PER_CREATURE * 25 / 100
        );

        let loaded = World::load_text(&world.save_text()).expect("a readable save");
        assert_eq!(loaded.curves.mana_percent(4), 25);
    }

    #[test]
    fn creature_stats_are_the_shipped_values() {
        assert_eq!(CreatureKind::Imp.base_hp(), 50);
        assert_eq!(CreatureKind::BileDemon.base_hp(), 600);
        assert_eq!(CreatureKind::DarkAngel.base_damage(), 84);
        assert_eq!(CreatureKind::Horny.base_damage(), 70);
        assert_eq!(CreatureKind::BlackKnight.pay(), 750);
        assert_eq!(CreatureKind::Skeleton.pay(), 0);
        assert_eq!(CreatureKind::BileDemon.hunger_step(), 5);
        assert_eq!(CreatureKind::Goblin.hunger_step(), 1);
        assert_eq!(CreatureKind::Skeleton.hunger_step(), 0);
    }

    #[test]
    fn a_kind_with_no_hunger_step_never_gets_hungry() {
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        world.spawn_creature(CreatureKind::Skeleton, world.heart_at);
        let index = world.creatures.len() - 1;
        world.creatures[index].hunger = 0;
        for _ in 0..600 {
            world.step();
        }
        assert_eq!(
            world.creatures[index].hunger, 0,
            "a zero hunger step switches the hunger clock off"
        );
        assert_ne!(world.creatures[index].job, Job::Eat);
    }

    #[test]
    fn the_shipped_curves_drive_level_stats() {
        // The shipped cells: damage row 5 and experience row 13 climb, health
        // row 1 stays flat.
        let mut curves = LevelCurves::default();
        for (offset, value) in [105, 110, 115, 120, 130, 140, 150, 180, 250]
            .into_iter()
            .enumerate()
        {
            assert!(curves.set(5, offset as i32 + 2, value));
        }
        for (offset, value) in [130, 180, 250, 350, 470, 600, 720, 850, 1000]
            .into_iter()
            .enumerate()
        {
            assert!(curves.set(13, offset as i32 + 2, value));
        }
        for (offset, value) in [125, 150, 175, 200, 225, 250, 300, 400, 600]
            .into_iter()
            .enumerate()
        {
            assert!(curves.set(1, offset as i32 + 2, value));
        }
        let mut world = open_world();
        world.curves = curves;
        world.spawn_creature(CreatureKind::Troll, world.heart_at);
        let index = world.creatures.len() - 1;
        let base_damage = CreatureKind::Troll.base_damage();
        let base_hp = CreatureKind::Troll.base_hp();
        assert_eq!(world.creatures[index].level(), 1);
        assert_eq!(world.creatures[index].damage(), base_damage);

        world.creatures[index].xp = curves.total_xp_for(3);
        assert_eq!(world.creatures[index].level(), 3);
        assert_eq!(
            world.creatures[index].damage(),
            base_damage * 110 / 100,
            "level 3 reads damage row 5's 110 %"
        );
        assert_eq!(
            world.creatures[index].max_hp(),
            base_hp * 150 / 100,
            "level 3 reads health row 1's 150 %"
        );
        assert_eq!(curves.health_percent(10), 600);
        // 3000, then 3900 and 5400: the shipped experience row.
        assert_eq!(curves.total_xp_for(4), 12_300);
        assert_eq!(curves.xp_to_next_level(2), 3900);
        assert_eq!(curves.xp_to_next_level(10), 30_000);
    }

    #[test]
    fn saves_keep_the_creature_group() {
        let mut world = open_world();
        let ids: Vec<u32> = world.creatures.iter().take(3).map(|creature| creature.id).collect();
        world.group = ids.clone();
        let loaded = World::load_text(&world.save_text()).unwrap();
        assert_eq!(loaded.group, ids);
        assert_eq!(loaded.group_count(), 3);
    }

    #[test]
    fn saves_keep_the_spell_cooldown() {
        let mut world = open_world();
        world.creatures[0].spell_cooldown = 29;
        let loaded = World::load_text(&world.save_text()).unwrap();
        assert_eq!(loaded.creatures[0].spell_cooldown, 29);
    }

    #[test]
    fn saves_keep_the_level_curves() {
        let mut world = open_world();
        assert!(world.curves.set(5, 10, 250));
        assert!(world.curves.set(1, 2, 125));
        world.spawn_creature(CreatureKind::Troll, world.heart_at);
        let damage = world.creatures.last().expect("a creature").damage();
        let max_hp = world.creatures.last().expect("a creature").max_hp();
        let loaded = World::load_text(&world.save_text()).unwrap();
        assert_eq!(loaded.curves, world.curves);
        assert_eq!(
            loaded.creatures.last().expect("a creature").damage(),
            damage
        );
        assert_eq!(
            loaded.creatures.last().expect("a creature").max_hp(),
            max_hp
        );
    }

    #[test]
    fn a_save_keeps_hero_trees() {
        let mut world = open_world();
        world.hero_trees.insert(70, 42);
        let loaded = World::load_text(&world.save_text()).unwrap();
        assert_eq!(loaded.hero_trees.get(&70), Some(&42));
    }

    #[test]
    fn a_save_keeps_a_heros_level() {
        let mut world = open_world();
        let mut hero = spell_hero(HeroKind::Wizard, (5, 5), 150, 150);
        hero.level = 4;
        world.heroes.push(hero);
        let loaded = World::load_text(&world.save_text()).unwrap();
        assert_eq!(loaded.heroes[0].level, 4, "the authored level survives");
    }

    #[test]
    fn a_format_28_save_loads_with_the_research_default() {
        let mut world = open_world();
        assert!(world.curves.set(1, 2, 125));
        assert!(world.curves.set(17, 10, 700));
        assert!(world.curves.set(18, 10, 700));
        let text = world.save_text();
        let mut legacy = String::new();
        for line in text.lines() {
            if let Some(words) = line.strip_prefix("curves") {
                let words: Vec<&str> = words.split_whitespace().collect();
                assert_eq!(words.len(), 90, "nine rows of ten levels");
                legacy.push_str("curves");
                for word in &words[..30] {
                    legacy.push(' ');
                    legacy.push_str(word);
                }
                legacy.push('\n');
            } else {
                legacy.push_str(line);
                legacy.push('\n');
            }
        }
        let legacy = legacy.replacen("freedkii-save 51", "freedkii-save 28", 1);
        let loaded = World::load_text(&legacy).unwrap();
        assert_eq!(loaded.curves.health_percent(2), 125);
        assert_eq!(loaded.curves.research_percent(10), 100, "old saves default");
        assert_eq!(
            loaded.curves.manufacturing_percent(10),
            100,
            "old saves default the manufacturing row too"
        );
        assert_eq!(
            loaded.curves.mana_percent(4),
            100,
            "old saves default the mana row"
        );
    }

    #[test]
    fn saves_keep_the_retail_map_identity() {
        let mut world = World::start_with(1, 0, Difficulty::Normal);
        world.level_code = Some("11c".to_string());
        world.map_part = 2;
        let loaded = World::load_text(&world.save_text()).unwrap();
        assert_eq!(loaded.level_code.as_deref(), Some("11c"));
        assert_eq!(loaded.map_part, 2);
    }

    #[test]
    fn a_levels_own_doors_and_traps_are_staged() {
        let base = open_world();
        let scenario = Scenario {
            doors: vec![PlacedDoor {
                at: (20, 6),
                kind: DoorKind::Steel,
                owner: 3,
            }],
            traps: vec![PlacedTrap {
                at: (21, 6),
                kind: TrapKind::Boulder,
                charges: 2,
                owner: GOOD_PLAYER,
            }],
            ..Scenario::default()
        };
        let world = World::from_scenario(
            0,
            1,
            Difficulty::Normal,
            base.grid.clone(),
            base.heart_at,
            base.gate_at,
            scenario,
        );
        assert_eq!(world.grid.get(20, 6), Some(Tile::Door));
        assert_eq!(world.doors.len(), 1);
        assert_eq!(world.doors[0].hp, DoorKind::Steel.hp());
        assert_eq!(world.traps.len(), 1);
        assert_eq!(world.traps[0].charges, 2);
        assert_eq!(world.traps[0].owner, GOOD_PLAYER);
    }

    #[test]
    fn loose_gold_lies_until_an_imp_hauls_it_in() {
        let grid = Grid::filled(7, 3, Tile::Floor);
        let scenario = Scenario {
            starting_gold: Some(0),
            creatures: vec![PlacedCreature {
                kind: CreatureKind::Imp,
                level: 1,
                at: (1, 1),
                health_percent: 100,
                gold: 0,
                trigger: 0,
            }],
            gold_piles: vec![GoldPile {
                at: (3, 1),
                amount: 500,
            }],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(0, 1, Difficulty::Normal, grid, (0, 1), (6, 1), scenario);
        assert_eq!(world.gold_piles.len(), 1);
        assert_eq!(
            World::load_text(&world.save_text()).unwrap().gold_piles,
            world.gold_piles,
            "a save keeps the piles where they lie"
        );
        for _ in 0..40 {
            world.step();
        }
        assert!(
            world.gold_piles.is_empty(),
            "the imp should have hauled the pile in"
        );
        assert_eq!(world.gold, 500, "the whole pile goes to the treasury");
    }

    #[test]
    fn an_authored_purse_joins_the_heroes_bounty() {
        let grid = Grid::filled(7, 3, Tile::Floor);
        let scenario = Scenario {
            heroes: vec![PlacedHero {
                kind: HeroKind::Guard,
                level: 1,
                at: (3, 1),
                health_percent: 100,
                boss: false,
                gold: 250,
                trigger: 0,
            }],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(0, 1, Difficulty::Normal, grid, (0, 1), (6, 1), scenario);
        let bounty = HeroKind::Guard.bounty() + 250;
        assert_eq!(
            world.heroes[0].bounty, bounty,
            "the record's gold adds to the kind's bounty"
        );
        let before = world.gold;
        world.heroes[0].hp = 0;
        world.step();
        assert_eq!(
            world.gold,
            before + bounty,
            "slaying the hero collects its authored purse"
        );
    }

    #[test]
    fn the_hand_lifts_and_banks_a_pile() {
        let mut grid = Grid::filled(7, 3, Tile::Floor);
        grid.set(3, 1, Tile::Treasury);
        grid.set(0, 0, Tile::Rock);
        let scenario = Scenario {
            starting_gold: Some(0),
            gold_piles: vec![GoldPile {
                at: (1, 1),
                amount: 500,
            }],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(0, 1, Difficulty::Normal, grid, (5, 1), (6, 1), scenario);
        assert_eq!(world.pick_up_gold((1, 1)), Some(500));
        assert!(world.gold_piles.is_empty(), "the Hand takes the pile");
        world.drop_gold((4, 1), 500).unwrap();
        assert_eq!(world.gold_piles[0].at, (4, 1));
        assert_eq!(world.gold, 0, "dropping on the floor banks nothing yet");
        assert_eq!(world.pick_up_gold((4, 1)), Some(500));
        world.drop_gold((3, 1), 500).unwrap();
        assert_eq!(world.gold, 500, "a treasury banks the pile");
        assert!(world.gold_piles.is_empty());
        assert!(world.drop_gold((0, 0), 100).is_err(), "rock refuses a pile");
    }

    #[test]
    fn create_gold_leaves_a_pile_for_the_imps() {
        let grid = Grid::filled(7, 3, Tile::Floor);
        let scenario = Scenario {
            starting_gold: Some(0),
            creatures: vec![PlacedCreature {
                kind: CreatureKind::Imp,
                level: 1,
                at: (1, 1),
                health_percent: 100,
                gold: 0,
                trigger: 0,
            }],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(0, 1, Difficulty::Normal, grid, (0, 1), (6, 1), scenario);
        world.mana = 100_000;
        let before = world.gold;
        world.cast(Spell::CreateGold).unwrap();
        assert_eq!(
            world.gold, before,
            "the manual's Create Gold leaves a pile rather than banking it"
        );
        assert_eq!(
            world.gold_piles.iter().map(|pile| pile.amount).sum::<u32>(),
            300
        );
        for _ in 0..80 {
            world.step();
        }
        assert!(world.gold_piles.is_empty(), "an imp hauls the pile in");
        assert_eq!(world.gold, before + 300);
    }

    #[test]
    fn a_crate_waits_for_an_imp_and_places_for_free() {
        let mut grid = Grid::filled(7, 3, Tile::Floor);
        // A workshop lets the trap and door be placed.
        grid.set(0, 2, Tile::Workshop);
        grid.set(1, 2, Tile::Workshop);
        let scenario = Scenario {
            starting_gold: Some(0),
            creatures: vec![PlacedCreature {
                kind: CreatureKind::Imp,
                level: 1,
                at: (1, 1),
                health_percent: 100,
                gold: 0,
                trigger: 0,
            }],
            crates: vec![
                Crate {
                    at: (3, 1),
                    contents: CrateKind::Trap(TrapKind::Spike),
                },
                Crate {
                    at: (6, 1),
                    contents: CrateKind::Door(DoorKind::Wooden),
                },
            ],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(0, 1, Difficulty::Normal, grid, (0, 1), (6, 2), scenario);
        assert_eq!(world.crates.len(), 2);
        let saved = World::load_text(&world.save_text()).unwrap();
        assert_eq!(
            saved.crates, world.crates,
            "a save keeps the crates where they lie"
        );
        assert!(saved.spares.is_empty());

        for _ in 0..200 {
            world.step();
        }
        assert!(
            world.crates.is_empty(),
            "the imps should have hauled both crates in"
        );
        assert_eq!(world.spares.len(), 2, "both crates wait in the workshop");
        assert_eq!(world.gold, 0, "hauling a crate pays nothing");

        world
            .place_trap(4, 1, TrapKind::Spike)
            .expect("the crate supplies the spike trap");
        assert_eq!(world.gold, 0, "a crate's trap costs no gold");
        assert_eq!(world.spares.len(), 1);
        world
            .place_door(5, 1, DoorKind::Wooden)
            .expect("the crate supplies the wooden door");
        assert_eq!(world.gold, 0, "a crate's door costs no gold");
        assert!(world.spares.is_empty());
        assert_eq!(world.traps.len(), 1);
        assert_eq!(world.doors.len(), 1);
        assert!(
            world.place_trap(4, 2, TrapKind::Spike).is_err(),
            "with no crate left the trap costs its gold again"
        );
    }

    #[test]
    fn the_workshop_banks_points_that_a_door_spends() {
        let mut world = open_world();
        world.heroes.clear();
        world.creatures.clear();
        world.gold = 10_000;
        world.build(20, 5, 2, 1, RoomKind::Workshop).unwrap();
        world.spawn_creature_at(CreatureKind::Troll, (20, 5), 1);
        for _ in 0..TICKS_PER_SECOND {
            world.step();
        }
        assert_eq!(
            world.manufacturing, 45,
            "a troll banks its 15 points three times a second"
        );
        let error = world.place_door(19, 8, DoorKind::Wooden).unwrap_err();
        assert!(error.contains("workshop has not made"), "{error}");
        while world.manufacturing < DoorKind::Wooden.manufacturing_points() {
            world.step();
        }
        let before = world.gold;
        world.place_door(19, 8, DoorKind::Wooden).unwrap();
        assert_eq!(world.gold, before - DoorKind::Wooden.cost());
        assert_eq!(world.doors[0].kind, DoorKind::Wooden);
        assert!(
            world.manufacturing < DoorKind::Wooden.manufacturing_points(),
            "the door spends the workshop's points"
        );
    }

    #[test]
    fn doors_open_only_for_the_side_that_owns_them() {
        let mut corridor = Grid::filled(5, 3, Tile::Rock);
        for x in 0..5 {
            corridor.set(x, 1, Tile::Floor);
        }
        corridor.set(2, 1, Tile::Door);
        let doors = vec![Door {
            at: (2, 1),
            kind: DoorKind::Wooden,
            hp: DoorKind::Wooden.hp(),
            owner: GOOD_PLAYER,
            retaliate: 0,
        }];
        assert!(path_step_for(&corridor, &doors, GOOD_PLAYER, (0, 1), (4, 1)).is_some());
        assert!(path_step_for(&corridor, &doors, 3, (0, 1), (4, 1)).is_none());
        assert!(
            path_step_for(&corridor, &doors, 3, (0, 1), (2, 1)).is_some(),
            "a walker can step up to a door it means to break"
        );
    }

    #[test]
    fn only_the_keepers_own_defences_can_be_sold() {
        let mut world = open_world();
        world.gold += 1000;
        world.build(20, 5, 1, 1, RoomKind::Workshop).unwrap();
        world.manufacturing = 1000;
        world.place_door(19, 8, DoorKind::Wooden).unwrap();
        world.doors[0].owner = GOOD_PLAYER;
        let before = world.gold;
        assert!(world.sell(19, 8).is_err(), "a hero door is not for sale");
        assert_eq!(world.gold, before);
        assert_eq!(world.doors.len(), 1, "the hero door still stands");
        let keeper = world.keeper_id();
        world.doors[0].owner = keeper;
        assert!(
            world.sell(19, 8).is_ok(),
            "the Keeper may sell its own door"
        );
        assert_eq!(world.gold, before + DoorKind::Wooden.cost() / 2);
        assert!(world.doors.is_empty());
    }

    #[test]
    fn a_damaged_door_repairs_at_its_shipped_rate() {
        let mut world = open_world();
        let max = DoorKind::Magic.hp();
        world.doors.push(Door {
            at: (1, 1),
            kind: DoorKind::Magic,
            hp: max - 100,
            owner: world.keeper_id(),
            retaliate: 0,
        });

        // The engine heals a thing on every update, so the port repairs on the
        // tenth tick: health in `Doors.kwd` counts in tenths of a hit point.
        world.tick = DOOR_REPAIR_PERIOD_TICKS - 1;
        world.step();
        assert_eq!(
            world.doors[0].hp,
            max - 100 + DoorKind::Magic.repair(),
            "a magic door regains its shipped twenty points on the tenth tick"
        );
        world.step();
        assert_eq!(
            world.doors[0].hp,
            max - 100 + DoorKind::Magic.repair(),
            "the repair is not due again on the eleventh tick"
        );

        // A repair never carries a door past its full health.
        world.doors[0].hp = max - 1;
        world.repair_doors();
        assert_eq!(world.doors[0].hp, max);
        assert_eq!(DoorKind::Barricade.repair(), 1, "the row's word at 0x21C");
    }

    #[test]
    fn a_hatcherys_generation_time_shrinks_with_its_tiles() {
        // `0x4d33d0`: `(int)(base / pow(tiles, 0.315477776)) * 4`. Nine tiles
        // is the full hatchery the exponent was chosen for, so it halves the
        // base interval, and the cast truncates toward zero. The shipped
        // constant is rounded to nine digits, which leaves `9^0.315477776` at
        // 2.0000567 rather than 2, so a base of 60 truncates to 29 steps: 116
        // ticks, not 120. The engine does the same.
        assert_eq!(hatchery_generation_ticks(9, 60), 29 * ROOM_CADENCE_TICKS);
        assert_eq!(hatchery_generation_ticks(9, 61), 30 * ROOM_CADENCE_TICKS);
        assert_eq!(hatchery_generation_ticks(1, 60), 60 * ROOM_CADENCE_TICKS);
        assert!(hatchery_generation_ticks(4, 60) > hatchery_generation_ticks(9, 60));
        assert_eq!(hatchery_generation_ticks(0, 60), 0, "a missing room lays nothing");
        assert_eq!(hatchery_generation_ticks(9, 0), 0, "an unset setting lays nothing");
    }

    #[test]
    fn a_creature_breaks_a_door_of_another_side_in_its_way() {
        let mut grid = Grid::filled(5, 3, Tile::Rock);
        for x in 0..5 {
            grid.set(x, 1, Tile::Floor);
        }
        grid.set(2, 1, Tile::Door);
        let mut doors = vec![Door {
            at: (2, 1),
            kind: DoorKind::Wooden,
            hp: DoorKind::Wooden.hp(),
            owner: GOOD_PLAYER,
            retaliate: 0,
        }];
        let mut creature = Creature::new(1, CreatureKind::Troll, (0, 1));
        for _ in 0..400 {
            creature.cooldown = 0;
            creature.move_cooldown = 0;
            break_blocking_door(&mut creature, &mut grid, &mut doors, 3, (4, 1));
            if grid.get(2, 1) == Some(Tile::Floor) {
                break;
            }
        }
        assert_eq!(grid.get(2, 1), Some(Tile::Floor), "the door gave way");
        assert!(doors[0].hp <= 0);
        assert!(
            path_step_for(&grid, &doors, 3, creature.at, (4, 1)).is_some(),
            "the way is now open"
        );
    }

    #[test]
    fn a_magic_door_burns_whoever_hits_it() {
        let mut grid = Grid::filled(5, 3, Tile::Rock);
        for x in 0..5 {
            grid.set(x, 1, Tile::Floor);
        }
        grid.set(2, 1, Tile::Door);
        let mut doors = vec![Door {
            at: (2, 1),
            kind: DoorKind::Magic,
            hp: DoorKind::Magic.hp(),
            owner: GOOD_PLAYER,
            retaliate: 0,
        }];
        let mut creature = Creature::new(1, CreatureKind::Troll, (1, 1));
        let before = creature.hp;
        break_blocking_door(&mut creature, &mut grid, &mut doors, 3, (4, 1));
        assert_eq!(creature.hp, before - MAGIC_DOOR_DAMAGE);
        assert_eq!(doors[0].retaliate, MAGIC_DOOR_RECHARGE);
        // Still hot: a second blow before the recharge draws no fire.
        creature.cooldown = 0;
        break_blocking_door(&mut creature, &mut grid, &mut doors, 3, (4, 1));
        assert_eq!(creature.hp, before - MAGIC_DOOR_DAMAGE);
    }

    #[test]
    fn a_magic_door_burns_the_hero_breaking_it() {
        let mut world = open_world();
        world.creatures.clear();
        for y in 10..=13 {
            for x in 17..=21 {
                let inside_heart = (18..=20).contains(&x) && (11..=12).contains(&y);
                if !inside_heart {
                    world.grid.set(x, y, Tile::Rock);
                }
            }
        }
        world.grid.set(19, 10, Tile::Door);
        let keeper = world.keeper_id();
        world.doors.push(Door {
            at: (19, 10),
            kind: DoorKind::Magic,
            hp: DoorKind::Magic.hp(),
            owner: keeper,
            retaliate: 0,
        });
        world.heroes.push(Hero {
            id: 77,
            kind: HeroKind::Knight,
            level: 1,
            at: (19, 8),
            hp: 500,
            max_hp: 500,
            boss: false,
            damage: 40,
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
        });
        // The hero walks two tiles to the door at the Knight's shipped 24
        // ticks a tile, then needs its move cooldown to run out before it
        // swings. Sixty ticks is one blow and one retaliation, still inside
        // the door's eight-second recharge.
        // A placed hero holds its post until the realm calls a wave, so call
        // one; this test is about the door, not the march.
        world.waves_spawned = 1;
        for _ in 0..60 {
            world.step();
        }
        assert_eq!(world.heroes[0].hp, 500 - MAGIC_DOOR_DAMAGE);
        assert!(
            world.doors[0].retaliate > 0,
            "the door is recharging after its fireball"
        );
    }

    #[test]
    fn a_thief_carries_off_a_gold_pile() {
        let mut world = open_world();
        // Two neighbouring floor tiles for the thief and his prize.
        let mut spot = None;
        'search: for y in 1..MAP_HEIGHT - 1 {
            for x in 1..MAP_WIDTH - 1 {
                if matches!(world.grid.get(x, y), Some(Tile::Floor))
                    && matches!(world.grid.get(x + 1, y), Some(Tile::Floor))
                {
                    spot = Some(((x, y), (x + 1, y)));
                    break 'search;
                }
            }
        }
        let (thief_at, pile_at) = spot.expect("the open world has two floor tiles");
        world.gold_piles.push(GoldPile {
            at: pile_at,
            amount: 250,
        });
        world.gold = 500;
        let id = world.next_id;
        world.next_id += 1;
        world.heroes.push(Hero {
            id,
            kind: HeroKind::Thief,
            level: 1,
            at: thief_at,
            hp: 100,
            max_hp: 100,
            boss: false,
            damage: 23,
            bounty: 15,
            cooldown: 0,
            move_cooldown: 0,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        world.step();
        assert!(world.gold_piles.is_empty(), "the thief took the pile");
        assert_eq!(world.gold, 500, "the Keeper's bank is not a loose pile");
        assert!(
            world
                .log
                .iter()
                .any(|line| line.contains("A thief makes off with 250 gold")),
            "the log names the theft: {:?}",
            world.log
        );
    }

    #[test]
    fn the_shipped_door_rows_match_the_documented_stats() {
        assert_eq!(DoorKind::Wooden.cost(), 500);
        assert_eq!(DoorKind::Steel.cost(), 1500);
        assert_eq!(DoorKind::Braced.cost(), 1000);
        assert_eq!(DoorKind::Magic.cost(), 6000);
        assert_eq!(DoorKind::Secret.cost(), 3000);
        assert_eq!(DoorKind::Barricade.cost(), 400);
        assert_eq!(DoorKind::HeroBarricade.kwd_index(), 7);
        assert_eq!(DoorKind::HeroPortcullis.kwd_index(), 8);
        for door in DoorKind::ALL_ROWS {
            assert_eq!(
                DoorKind::parse(door.token()),
                Some(door),
                "{door:?} round-trips through its token"
            );
        }
        let mut world = open_world();
        assert!(
            world.place_door(19, 8, DoorKind::HeroPortcullis).is_err(),
            "the workshop cannot make the heroes' portcullis"
        );
    }

    #[test]
    fn a_barricade_stops_its_owner_too() {
        let mut grid = Grid::filled(5, 3, Tile::Rock);
        for x in 0..5 {
            grid.set(x, 1, Tile::Floor);
        }
        grid.set(2, 1, Tile::Door);
        let wooden = [Door {
            at: (2, 1),
            kind: DoorKind::Wooden,
            hp: DoorKind::Wooden.hp(),
            owner: 3,
            retaliate: 0,
        }];
        assert!(path_step_for(&grid, &wooden, 3, (0, 1), (4, 1)).is_some());
        let barricade = [Door {
            at: (2, 1),
            kind: DoorKind::Barricade,
            hp: DoorKind::Barricade.hp(),
            owner: 3,
            retaliate: 0,
        }];
        assert!(
            path_step_for(&grid, &barricade, 3, (0, 1), (4, 1)).is_none(),
            "the owner must break its own barricade"
        );
        assert!(path_step_for(&grid, &barricade, GOOD_PLAYER, (0, 1), (4, 1)).is_none());
    }

    #[test]
    fn a_hero_owned_trap_hurts_keeper_creatures() {
        let mut world = open_world();
        world.heroes.clear();
        world.creatures.clear();
        world.spawn_creature(CreatureKind::Troll, (20, 6));
        // Keep the creature still so the trap, not its own wanderlust,
        // decides the result.
        world.creatures[0].move_cooldown = 99;
        let at = world.creatures[0].at;
        let before = world.creatures[0].hp;
        world.traps.push(Trap {
            at,
            kind: TrapKind::Spike,
            charges: 1,
            owner: GOOD_PLAYER,
            cooldown: 0,
        });
        world.step();
        assert!(world.traps.is_empty(), "the trap spent its only charge");
        assert!(world.creatures.iter().all(|creature| creature.hp < before));
    }

    #[test]
    fn an_area_trap_spares_its_owners_creatures() {
        // A freeze trap catches everything in its 3x3 blast, but only the
        // other side: the Keeper's trap must not freeze the Keeper's own
        // creature standing beside the hero that set it off.
        let mut world = open_world();
        world.heroes.clear();
        world.creatures.clear();
        let keeper = world.keeper_id();
        world.spawn_creature(CreatureKind::Troll, (20, 12));
        world.spawn_creature(CreatureKind::Troll, (20, 10));
        world.creatures[0].owner = keeper;
        world.creatures[1].owner = if keeper == 1 { 2 } else { 1 };
        for creature in &mut world.creatures {
            creature.move_cooldown = 999;
            creature.cooldown = 999;
        }
        let own_before = world.creatures[0].hp;
        let rival_before = world.creatures[1].hp;
        world.heroes.push(Hero {
            id: 91,
            kind: HeroKind::Knight,
            level: 1,
            at: (20, 11),
            hp: 500,
            max_hp: 500,
            boss: false,
            damage: 40,
            bounty: 0,
            cooldown: 999,
            move_cooldown: 999,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        world.traps.push(Trap {
            at: (20, 11),
            kind: TrapKind::Freeze,
            charges: 1,
            owner: keeper,
            cooldown: 0,
        });
        world.step();
        assert_eq!(world.heroes[0].hp, 500 - 12, "the hero takes the blast");
        assert!(world.heroes[0].frozen > 0);
        assert_eq!(
            world.creatures[0].hp, own_before,
            "the owner's creature is spared"
        );
        assert_eq!(world.creatures[0].frozen, 0);
        assert_eq!(
            world.creatures[1].hp,
            rival_before - 12,
            "a rival's creature is not the owner's"
        );
    }

    #[test]
    fn the_manual_trap_prices_are_what_the_workshop_charges() {
        assert_eq!(TrapKind::Spike.cost(), 750);
        assert_eq!(TrapKind::Lightning.cost(), 3000);
        assert_eq!(TrapKind::Gas.cost(), 600);
        assert_eq!(TrapKind::Fireburst.cost(), 6000);
        assert_eq!(TrapKind::Boulder.cost(), 1500);
        assert_eq!(TrapKind::Alarm.cost(), 500);
        assert_eq!(TrapKind::Sentry.cost(), 1000);
        assert_eq!(TrapKind::Freeze.cost(), 1500);
        assert_eq!(TrapKind::Fear.cost(), 750);
        assert_eq!(TrapKind::Trigger.cost(), 300);
        assert_eq!(TrapKind::GuardPost.cost(), 300);
    }

    #[test]
    fn the_traps_fire_the_shots_their_records_name() {
        // `Traps.kwd +0x20D` names each trap's `Shots.kwd` row; the damage is
        // that row's `+0x98`. Every name matches: Spike, Lightning Trap Shot,
        // Gas Trap Cloud, Fireburst, Boulder, Alarm, Cannon Ball (the sentry),
        // Freeze Trap Shot, Fear and Trigger Trap.
        let rows = [
            (TrapKind::Spike, Some(27), 50),
            (TrapKind::Lightning, Some(59), 25),
            (TrapKind::Gas, Some(58), 50),
            (TrapKind::Fireburst, Some(14), 50),
            (TrapKind::Boulder, Some(26), 0),
            (TrapKind::Alarm, Some(13), 5),
            (TrapKind::Sentry, Some(44), SENTRY_DAMAGE),
            (TrapKind::Freeze, Some(45), 12),
            (TrapKind::Fear, Some(25), 0),
            (TrapKind::Trigger, Some(39), 0),
            (TrapKind::GuardPost, None, 0),
        ];
        for (kind, shot, damage) in rows {
            assert_eq!(kind.shot(), shot, "{} shot", kind.name());
            assert_eq!(kind.damage(), damage, "{} damage", kind.name());
        }
        assert_eq!(SENTRY_DAMAGE, 50);
    }

    #[test]
    fn a_spike_trap_takes_the_shipped_fifty() {
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        world.heroes.push(Hero {
            id: 90,
            kind: HeroKind::Knight,
            level: 1,
            at: (20, 11),
            hp: 500,
            max_hp: 500,
            boss: false,
            damage: 40,
            bounty: 0,
            cooldown: 999,
            move_cooldown: 999,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        let keeper = world.keeper_id();
        world.traps.push(Trap {
            at: (20, 11),
            kind: TrapKind::Spike,
            charges: 1,
            owner: keeper,
            cooldown: 0,
        });
        world.step();
        assert_eq!(world.heroes[0].hp, 500 - 50);
    }

    #[test]
    fn a_guard_post_sends_the_defenders_after_what_it_spots() {
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        // Eight tiles apart, so the hero is outside the creature's usual six
        // and the two only meet through the post's sighting between them.
        world.spawn_creature(CreatureKind::Troll, (5, 15));
        world.heroes.push(Hero {
            id: 84,
            kind: HeroKind::Knight,
            level: 1,
            at: (5, 7),
            hp: 500,
            max_hp: 500,
            boss: false,
            damage: 40,
            bounty: 0,
            cooldown: 999,
            move_cooldown: 999,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        let before = world.creatures[0].at;
        world.step();
        assert_eq!(world.creatures[0].at, before, "the hero is out of reach");

        let keeper = world.keeper_id();
        world.traps.push(Trap {
            at: (5, 11),
            kind: TrapKind::GuardPost,
            charges: 1,
            owner: keeper,
            cooldown: 0,
        });
        world.step();
        assert_ne!(world.creatures[0].at, before, "the alarm sends it in");
        assert_eq!(world.creatures[0].job, Job::Fight);
        assert_eq!(world.traps[0].charges, 1, "a guard post is never spent");
        assert_eq!(world.traps[0].cooldown, GUARD_POST_ALERT_TIME);

        let loaded = World::load_text(&world.save_text()).unwrap();
        assert_eq!(loaded.traps[0].kind, TrapKind::GuardPost);
    }

    #[test]
    fn trap_sensing_skips_the_dead() {
        // A shattering freeze leaves the body in the list until cleanup, and a
        // spell can drop a target to zero earlier in the same tick. A trap's
        // trigger and its area sensing must not count either corpse.
        let mut world = open_world();
        world.heroes.clear();
        world.creatures.clear();
        let keeper = world.keeper_id();
        world.spawn_creature(CreatureKind::Troll, (5, 11));
        world.creatures[0].owner = if keeper == 1 { 2 } else { 1 };
        world.creatures[0].hp = 0;
        assert_eq!(
            intruder_at((5, 11), keeper, keeper, &world.heroes, &world.creatures),
            None
        );
        let mut afraid = Vec::new();
        let mut boulders = Vec::new();
        let mut logs = Vec::new();
        let fired = fire_trap_effect(
            TrapKind::Spike,
            (5, 11),
            keeper,
            keeper,
            &mut world.heroes,
            &mut world.creatures,
            &mut afraid,
            &mut boulders,
            &mut logs,
        );
        assert!(!fired, "a corpse does not spend a charge");
        assert!(logs.is_empty());
    }

    #[test]
    fn create_imp_costs_its_shipped_mana_and_places_an_imp() {
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        world.heroes.clear();
        world.mana = 10_000;
        let at = (6, 6);
        world
            .cast_at(Spell::CreateImp, at)
            .expect("open floor takes the imp");
        assert_eq!(world.mana, 8_500, "KeeperSpells.kwd row 4 prices it 1500");
        assert!(
            world
                .creatures
                .iter()
                .any(|creature| creature.at == at && creature.kind == CreatureKind::Imp),
            "the imp stands where the spell was cast"
        );
        // The spell needs a free tile: a hero's tile is refused before mana is
        // spent.
        world.heroes.push(Hero {
            id: 900,
            kind: HeroKind::Guard,
            level: 1,
            at: (9, 9),
            hp: 100,
            max_hp: 100,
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
        });
        let spent = world.mana;
        assert!(world.cast_at(Spell::CreateImp, (9, 9)).is_err());
        assert_eq!(world.mana, spent, "a refused cast spends nothing");
    }

    #[test]
    fn possession_costs_its_shipped_mana_and_takes_the_creature() {
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        world.heroes.clear();
        world.mana = 5_000;
        let id = world.spawn_creature(CreatureKind::Goblin, (6, 6));
        world
            .cast_at(Spell::Possession, (6, 6))
            .expect("the goblin is yours to take");
        assert_eq!(world.mana, 4_500, "KeeperSpells.kwd row 2 prices it 500");
        assert_eq!(world.possessed_creature(), Some(id));
        // A tile with no creature of yours is refused, and the possession it
        // already has stays.
        assert!(world.cast_at(Spell::Possession, (9, 9)).is_err());
        assert_eq!(world.mana, 4_500);
        assert_eq!(world.possessed_creature(), Some(id));
    }

    #[test]
    fn a_creature_ignores_a_dead_hero() {
        // A body can stand on the field until cleanup. A defender must walk to
        // a real intruder instead of swinging at the corpse.
        let mut world = open_world();
        world.heroes.clear();
        world.creatures.clear();
        let keeper = world.keeper_id();
        world.spawn_creature(CreatureKind::Troll, (20, 11));
        world.creatures[0].owner = keeper;
        world.creatures[0].cooldown = 0;
        world.creatures[0].move_cooldown = 999;
        world.heroes.push(Hero {
            id: 92,
            kind: HeroKind::Knight,
            level: 1,
            at: (21, 11),
            hp: 0,
            max_hp: 500,
            boss: false,
            damage: 40,
            bounty: 0,
            cooldown: 999,
            move_cooldown: 999,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        world.step();
        assert_eq!(world.creatures[0].cooldown, 0, "no swing at the body");
    }

    #[test]
    fn a_rival_spell_skips_a_dead_hero() {
        let mut world = open_world();
        world.heroes.clear();
        world.creatures.clear();
        world.heroes.push(Hero {
            id: 93,
            kind: HeroKind::Knight,
            level: 1,
            at: (5, 5),
            hp: 0,
            max_hp: 500,
            boss: false,
            damage: 40,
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
        });
        assert_eq!(
            world.rival_spell_target(7, (5, 5)),
            None,
            "a body is not a spell target"
        );
    }

    #[test]
    fn keeper_spells_skip_a_dead_hero() {
        let mut world = open_world();
        world.heroes.clear();
        world.heroes.push(Hero {
            id: 94,
            kind: HeroKind::Knight,
            level: 1,
            at: (5, 5),
            hp: 0,
            max_hp: 500,
            boss: false,
            damage: 40,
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
        });
        assert_eq!(world.hero_at((5, 5)), None);
        assert_eq!(world.nearest_hero_index(), None);
    }

    #[test]
    fn a_guard_post_ignores_its_owners_creatures() {
        let mut world = open_world();
        world.heroes.clear();
        world.creatures.clear();
        let keeper = world.keeper_id();
        let rival = if keeper == 1 { 2 } else { 1 };
        // A rival's post and a rival's creature: the post must not call that
        // creature an intruder.
        world.spawn_creature(CreatureKind::Troll, (6, 11));
        world.creatures[0].owner = rival;
        world.creatures[0].move_cooldown = 999;
        world.traps.push(Trap {
            at: (5, 11),
            kind: TrapKind::GuardPost,
            charges: 1,
            owner: rival,
            cooldown: 0,
        });
        world.step();
        assert_eq!(world.traps[0].cooldown, 0, "own creature is no intruder");

        // A Keeper creature in the same sphere is one.
        world.spawn_creature(CreatureKind::Troll, (7, 11));
        world.creatures[1].owner = keeper;
        world.creatures[1].move_cooldown = 999;
        world.step();
        assert_eq!(world.traps[0].cooldown, GUARD_POST_ALERT_TIME);
    }

    #[test]
    fn a_sentry_fires_at_the_nearest_intruder_in_range() {
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        world.heroes.push(Hero {
            id: 78,
            kind: HeroKind::Knight,
            level: 1,
            at: (20, 8),
            hp: 500,
            max_hp: 500,
            boss: false,
            damage: 40,
            bounty: 0,
            cooldown: 999,
            move_cooldown: 999,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        let keeper = world.keeper_id();
        world.traps.push(Trap {
            at: (20, 11),
            kind: TrapKind::Sentry,
            charges: 2,
            owner: keeper,
            cooldown: 0,
        });
        world.step();
        assert_eq!(world.heroes[0].hp, 500 - SENTRY_DAMAGE);
        assert_eq!(world.traps[0].charges, 1);
        world.step();
        assert_eq!(world.heroes[0].hp, 500 - SENTRY_DAMAGE, "still recharging");
        for _ in 0..SENTRY_COOLDOWN {
            world.step();
        }
        assert_eq!(world.heroes[0].hp, 500 - 2 * SENTRY_DAMAGE);
        assert!(world.traps.is_empty(), "the last bolt spent the sentry");
    }

    #[test]
    fn combat_grants_no_experience() {
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        world.spawn_creature(CreatureKind::Troll, (20, 11));
        let id = world.creatures[0].id;
        world.heroes.push(Hero {
            id: 82,
            kind: HeroKind::Knight,
            level: 1,
            at: (20, 11),
            hp: 500,
            max_hp: 500,
            boss: false,
            damage: 40,
            bounty: 0,
            cooldown: 999,
            move_cooldown: 999,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        world.creature_attack(id).unwrap();
        assert_eq!(world.creatures[0].xp, 0, "a hit pays nothing");
        world.heroes[0].hp = 1;
        world.creatures[0].cooldown = 0;
        world.creature_attack(id).unwrap();
        assert_eq!(world.creatures[0].kills, 1, "the kill is still counted");
        assert_eq!(
            world.creatures[0].xp, 0,
            "a work room is the original's only positive experience source"
        );
    }

    #[test]
    fn a_freeze_trap_paralyses_its_blast_and_shatters_the_weak() {
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        world.heroes.push(Hero {
            id: 80,
            kind: HeroKind::Knight,
            level: 1,
            at: (20, 11),
            hp: 500,
            max_hp: 500,
            boss: false,
            damage: 40,
            bounty: 0,
            cooldown: 999,
            move_cooldown: 999,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        let keeper = world.keeper_id();
        world.traps.push(Trap {
            at: (20, 10),
            kind: TrapKind::Freeze,
            charges: 2,
            owner: keeper,
            cooldown: 0,
        });
        world.step();
        assert_eq!(world.heroes[0].frozen, FREEZE_DURATION);
        assert_eq!(world.traps[0].charges, 1);

        let mut weak = open_world();
        weak.creatures.clear();
        weak.heroes.clear();
        weak.heroes.push(Hero {
            id: 81,
            kind: HeroKind::Guard,
            level: 1,
            at: (20, 11),
            hp: 10,
            max_hp: 100,
            boss: false,
            damage: 5,
            bounty: 0,
            cooldown: 999,
            move_cooldown: 999,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        let keeper = weak.keeper_id();
        weak.traps.push(Trap {
            at: (20, 11),
            kind: TrapKind::Freeze,
            charges: 1,
            owner: keeper,
            cooldown: 0,
        });
        weak.step();
        assert!(
            weak.heroes.is_empty() || weak.heroes[0].hp <= 0,
            "a weak intruder shatters in the ice"
        );
    }

    #[test]
    fn a_good_freeze_trap_paralyses_your_creatures() {
        let mut world = open_world();
        world.heroes.clear();
        world.creatures.clear();
        let mut goblin = Creature::new(90, CreatureKind::Goblin, (20, 11));
        goblin.move_cooldown = 999;
        world.creatures.push(goblin);
        world.traps.push(Trap {
            at: (20, 11),
            kind: TrapKind::Freeze,
            charges: 1,
            owner: GOOD_PLAYER,
            cooldown: 0,
        });
        world.step();
        assert_eq!(world.creatures[0].frozen, FREEZE_DURATION);
    }

    #[test]
    fn a_frozen_creature_takes_a_quarter_more_damage() {
        let mut troll = Creature::new(1, CreatureKind::Troll, (2, 2));
        let before = troll.hp;
        troll.take_damage(40);
        assert_eq!(troll.hp, before - 40, "a thawed creature takes the amount");

        troll.frozen = 1;
        let before = troll.hp;
        troll.take_damage(40);
        assert_eq!(troll.hp, before - 50, "the icy blast leaves it brittle");
    }

    #[test]
    fn a_creature_that_is_down_takes_no_more_damage() {
        let mut troll = Creature::new(1, CreatureKind::Troll, (2, 2));
        troll.hp = 0;
        assert_eq!(troll.take_damage(40), 0);
        assert_eq!(troll.hp, 0);
    }

    #[test]
    fn a_level_up_keeps_the_health_fraction() {
        let mut troll = Creature::new(1, CreatureKind::Troll, (2, 2));
        // The shipped health row gives level 2 125 % of the definition's.
        assert!(troll.curves.set(1, 2, 125));
        troll.hp = troll.max_hp() / 2;
        let before = troll.max_hp();
        let ratio = ((troll.hp as i64) << 12) / before as i64;
        assert_eq!(troll.add_xp(XP_PER_LEVEL), 1);
        assert_eq!(troll.level(), 2);
        assert_eq!(troll.max_hp(), before * 125 / 100);
        assert_eq!(troll.hp, ((ratio * troll.max_hp() as i64) >> 12) as i32);
    }

    #[test]
    fn one_experience_grant_is_worth_one_level() {
        let mut troll = Creature::new(1, CreatureKind::Troll, (2, 2));
        assert_eq!(troll.add_xp(XP_PER_LEVEL * 5), 1);
        assert_eq!(troll.level(), 2, "0x4501b0 levels once per grant");
        assert_eq!(troll.xp, XP_PER_LEVEL, "and zeroes the counter after it");
    }

    #[test]
    fn a_creature_stops_at_level_ten() {
        let mut troll = Creature::new(1, CreatureKind::Troll, (2, 2));
        troll.xp = u32::MAX;
        assert_eq!(troll.level(), 10, "0x483630 refuses to pass level 10");
    }

    #[test]
    fn overkill_floors_a_creature_at_zero() {
        let mut troll = Creature::new(1, CreatureKind::Troll, (2, 2));
        troll.hp = 5;
        assert_eq!(
            troll.take_damage(400),
            0,
            "FUN_004a98b0 clamps the result rather than carrying it over"
        );
        assert_eq!(troll.hp, 0);
    }

    #[test]
    fn the_thunderbolt_uses_the_targeted_power() {
        let mut world = open_world();
        world.mana = 100_000;
        world.research = 100;
        world.set_available_spells(&[Spell::Thunderbolt, Spell::Heal]);
        world.creatures.clear();
        world.heroes.clear();
        world.heroes.push(Hero {
            id: 40,
            kind: HeroKind::Guard,
            level: 1,
            at: world.heart_at,
            hp: 1000,
            max_hp: 1000,
            boss: false,
            damage: 5,
            bounty: 10,
            cooldown: 0,
            move_cooldown: 0,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        world.cast_at(Spell::Thunderbolt, world.heart_at).unwrap();
        assert_eq!(
            world.heroes[0].hp, 800,
            "a targeted cast reads the spell's +0x114 pair, not +0xD0"
        );
        world.cast(Spell::Thunderbolt).unwrap();
        assert_eq!(
            world.heroes[0].hp, 650,
            "a bare cast reads the untargeted +0xD0 pair and deals 150"
        );
    }

    #[test]
    fn a_single_map_game_has_its_own_objective_and_no_descent() {
        let mut world = World::start_with(7, 0, Difficulty::Normal).as_skirmish("Alcatraz");
        assert!(world.is_skirmish());
        assert!(!world.campaign);
        assert_eq!(world.level_name(), "Alcatraz");
        assert_eq!(world.title(), "Map Alcatraz");
        assert!(!world.objective().contains("Portal Gem"));
        assert!(world.next_level().is_err());

        // The campaign wins when its wave clock runs out or its gem is
        // claimed. A map's clock is stopped and its gem is not a goal, so
        // neither rule can end a map game.
        for _ in 0..40 {
            world.step();
        }
        assert_eq!(world.outcome, None);

        let text = world.save_text();
        assert!(text.contains("map_name Alcatraz"));
        let loaded = World::load_text(&text).expect("reload");
        assert_eq!(loaded.map_name.as_deref(), Some("Alcatraz"));
        assert!(!loaded.campaign);
        assert_eq!(loaded.level_name(), "Alcatraz");
    }

    #[test]
    fn a_heal_needs_a_wounded_creature() {
        let mut world = open_world();
        world.mana = 100_000;
        world.research = 100;
        world.set_available_spells(&[Spell::Heal]);
        world.creatures.clear();
        let mut troll = Creature::new(1, CreatureKind::Troll, (20, 11));
        troll.hp = 10;
        world.creatures.push(troll);
        // A rival's wounded creature is not the player's to mend.
        let mut rival = Creature::new(2, CreatureKind::Goblin, (22, 11));
        rival.owner = 2;
        rival.hp = 10;
        world.creatures.push(rival);

        // The spell names one creature: the one standing on the tile.
        world.cast_at(Spell::Heal, (20, 11)).unwrap();
        assert_eq!(world.creatures[0].hp, world.creatures[0].max_hp());
        assert_eq!(world.creatures[1].hp, 10, "a rival stays wounded");

        let mana = world.mana;
        let error = world.cast_at(Spell::Heal, (20, 11)).unwrap_err();
        assert!(error.contains("full health"), "{error}");
        assert_eq!(world.mana, mana, "a refused cast spends nothing");

        // A bare Heal names no creature, and the rival's tile holds nothing
        // of the player's to mend.
        let error = world.cast(Spell::Heal).unwrap_err();
        assert!(error.contains("mends one creature"), "{error}");
        let error = world.cast_at(Spell::Heal, (22, 11)).unwrap_err();
        assert!(error.contains("no creature of yours"), "{error}");
        let error = world.cast_at(Spell::Heal, (25, 11)).unwrap_err();
        assert!(error.contains("no creature of yours"), "{error}");
        assert_eq!(world.mana, mana, "refused casts spend nothing");
    }

    #[test]
    fn a_targeted_strike_hits_the_hero_standing_there() {
        let mut world = open_world();
        world.mana = 100_000;
        world.research = 100;
        world.set_available_spells(&[Spell::Thunderbolt]);
        world.heroes.clear();
        let hero = |id, at| Hero {
            id,
            kind: HeroKind::Knight,
            level: 1,
            at,
            hp: 500,
            max_hp: 500,
            boss: false,
            damage: 40,
            bounty: 0,
            cooldown: 999,
            move_cooldown: 0,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        };
        world.heroes.push(hero(1, (20, 11)));
        world.heroes.push(hero(2, (30, 11)));

        world.cast_at(Spell::Thunderbolt, (30, 11)).unwrap();
        assert_eq!(
            world.heroes[0].hp, 500,
            "the hero beside the heart is untouched"
        );
        assert_eq!(world.heroes[1].hp, 300, "200 lands on the named hero");

        let error = world.cast_at(Spell::Thunderbolt, (25, 12)).unwrap_err();
        assert!(error.contains("no hero stands on"), "{error}");
    }

    #[test]
    fn create_gold_lands_where_it_is_cast() {
        let mut world = open_world();
        world.mana = 100_000;
        world.research = 100;
        world.set_available_spells(&[Spell::CreateGold]);
        world.gold_piles.clear();

        world.cast_at(Spell::CreateGold, (17, 12)).unwrap();
        assert_eq!(world.gold_piles.len(), 1);
        assert_eq!(world.gold_piles[0].at, (17, 12));
        assert_eq!(world.gold_piles[0].amount, 300);
    }

    #[test]
    fn a_fear_trap_sends_intruders_running() {
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        world.heroes.push(Hero {
            id: 82,
            kind: HeroKind::Knight,
            level: 1,
            at: (20, 11),
            hp: 500,
            max_hp: 500,
            boss: false,
            damage: 40,
            bounty: 0,
            cooldown: 999,
            move_cooldown: 0,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        let keeper = world.keeper_id();
        world.traps.push(Trap {
            at: (20, 11),
            kind: TrapKind::Fear,
            charges: 1,
            owner: keeper,
            cooldown: 0,
        });
        world.step();
        assert_eq!(world.heroes[0].fear, FEAR_DURATION);
        assert_eq!(
            world.script_state.creatures_afraid, 1,
            "the trap makes a thing afraid once"
        );
        let before = world.heroes[0].at;
        world.step();
        assert_ne!(world.heroes[0].at, before, "the hero runs for the gate");
        assert!(world.heroes[0].fear < FEAR_DURATION);
    }

    #[test]
    fn a_trigger_trap_fires_the_trap_beside_it_at_its_target() {
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        world.heroes.push(Hero {
            id: 83,
            kind: HeroKind::Guard,
            level: 1,
            at: (20, 11),
            hp: 100,
            max_hp: 100,
            boss: false,
            damage: 5,
            bounty: 0,
            cooldown: 999,
            move_cooldown: 999,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        let keeper = world.keeper_id();
        world.traps.push(Trap {
            at: (20, 11),
            kind: TrapKind::Trigger,
            charges: 4,
            owner: keeper,
            cooldown: 0,
        });
        world.traps.push(Trap {
            at: (20, 10),
            kind: TrapKind::Spike,
            charges: 4,
            owner: keeper,
            cooldown: 0,
        });
        world.step();
        assert_eq!(
            world.heroes[0].hp, 50,
            "the spike fires its shipped 50 at the trigger's target"
        );
        assert_eq!(world.traps.len(), 2);
        assert_eq!(world.traps[0].charges, 3);
        assert_eq!(world.traps[1].charges, 3);
    }

    #[test]
    fn saves_keep_who_owns_each_door_and_trap() {
        let mut world = open_world();
        world.gold += 5000;
        world.build(20, 5, 1, 1, RoomKind::Workshop).unwrap();
        world.manufacturing = 1000;
        world.place_trap(20, 6, TrapKind::Spike).unwrap();
        world.place_door(19, 8, DoorKind::Steel).unwrap();
        world.traps[0].owner = GOOD_PLAYER;
        world.traps[0].cooldown = 5;
        world.doors[0].owner = 7;
        world.doors[0].retaliate = 7;
        world.creatures[0].fear = 5;
        world.heroes.push(Hero {
            id: 70,
            kind: HeroKind::Guard,
            level: 1,
            at: (20, 8),
            hp: 100,
            max_hp: 100,
            boss: false,
            damage: 5,
            bounty: 10,
            cooldown: 0,
            move_cooldown: 0,
            enraged: 0,
            poison: 0,
            frozen: 11,
            fear: 12,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        let loaded = World::load_text(&world.save_text()).unwrap();
        assert_eq!(loaded.traps[0].owner, GOOD_PLAYER);
        assert_eq!(loaded.traps[0].cooldown, 5);
        assert_eq!(loaded.doors[0].owner, 7);
        assert_eq!(loaded.doors[0].retaliate, 7);
        assert_eq!(loaded.creatures[0].fear, 5);
        assert_eq!(loaded.heroes[0].frozen, 11);
        assert_eq!(loaded.heroes[0].fear, 12);
    }

    #[test]
    fn old_saves_treat_their_doors_as_the_keepers() {
        let world = open_world();
        let mut text = world
            .save_text()
            .replacen("freedkii-save 58", "freedkii-save 17", 1);
        let end = text.rfind("end\n").expect("a save ends");
        text.insert_str(end, "door 19 8 wooden 120\ntrap 20 6 spike 4\n");
        let loaded = World::load_text(&text).unwrap();
        assert_eq!(loaded.doors[0].owner, 3);
        assert_eq!(loaded.traps[0].owner, 3);
    }

    #[test]
    fn traps_damage_heroes() {
        let mut world = open_world();
        world.gold += 5000;
        world.build(20, 5, 1, 1, RoomKind::Workshop).unwrap();
        world.place_trap(20, 6, TrapKind::Spike).unwrap();
        world.heroes.push(Hero {
            id: 99,
            kind: HeroKind::Guard,
            level: 1,
            at: (20, 6),
            hp: 100,
            max_hp: 100,
            boss: false,
            damage: 5,
            bounty: 10,
            cooldown: 0,
            move_cooldown: 0,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        world.step();
        assert!(world.heroes[0].hp < 100);
    }

    #[test]
    fn a_boulder_trap_crushes_what_stands_on_it() {
        // The spawned `Boulder` object's impact destroys the thing on the tile
        // (`0x4A5B91`..`0x4A5BA7`), so a boulder trap is a kill, not a fixed
        // damage roll - a 400-health knight dies like a 100-health dwarf.
        let mut world = open_world();
        world.gold += 5000;
        world.build(20, 5, 1, 1, RoomKind::Workshop).unwrap();
        world.place_trap(20, 6, TrapKind::Boulder).unwrap();
        world.creatures.clear();
        world.heroes.clear();
        for (id, at, hp) in [(99u32, (20, 6), 400i32), (100, (20, 7), 400)] {
            world.heroes.push(Hero {
                id,
                kind: HeroKind::Knight,
                level: 1,
                at,
                hp,
                max_hp: hp,
                boss: false,
                damage: 5,
                bounty: 10,
                cooldown: 0,
                move_cooldown: 999,
                enraged: 0,
                poison: 0,
                frozen: 0,
                fear: 0,
                panic: 0,
                slow: 0,
                sleep: 0,
            });
        }
        world.step();
        let crushed = world.heroes.iter().find(|hero| hero.id == 99);
        assert!(
            crushed.map_or(true, |hero| hero.hp == 0),
            "the thing on the tile is crushed outright"
        );
        let bystander = world.heroes.iter().find(|hero| hero.id == 100).unwrap();
        assert_eq!(bystander.hp, 400, "the crush is the trap's own tile");
        assert_eq!(world.rolling_boulders.len(), 1, "the spawn starts a roll");
        // The victim was on the trap tile, so the shot had no angle and the
        // boulder falls back to rolling east.
        assert_eq!(world.rolling_boulders[0].dir, (1, 0));
    }

    /// A hero that stands still, so a boulder test is not racing its walk.
    fn statue(id: u32, at: (i32, i32), hp: i32) -> Hero {
        Hero {
            id,
            kind: HeroKind::Knight,
            level: 1,
            at,
            hp,
            max_hp: hp,
            boss: false,
            damage: 5,
            bounty: 0,
            cooldown: 999,
            move_cooldown: 999,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        }
    }

    #[test]
    fn a_rolling_boulder_crushes_for_the_victims_own_health() {
        // `0x4979B0` damages the thing it reaches by `def+0x91`, the victim's
        // own maximum health, and wears the boulder by the same amount. At
        // 1228 units a tick the boulder needs four ticks to cross a tile.
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        world.heroes.push(statue(99, (21, 6), 400));
        world.rolling_boulders.push(RollingBoulder {
            at: (20, 6),
            dir: (1, 0),
            step: 0,
            health: BOULDER_HEALTH,
            wear: 0,
            owner: world.keeper_id(),
        });
        for _ in 0..4 {
            world.step();
        }
        let victim = world.heroes.iter().find(|hero| hero.id == 99);
        assert!(
            victim.map_or(true, |hero| hero.hp == 0),
            "the thing the boulder reaches is crushed"
        );
        let boulder = &world.rolling_boulders[0];
        assert_eq!(boulder.at, (21, 6));
        assert_eq!(boulder.wear, 400, "wear is the victim's maximum health");
    }

    #[test]
    fn a_rolling_boulder_wears_away_in_lava() {
        // `0x498110` adds health/6 on lava every tick; 4000/6 = 666, so the
        // seventh tick takes the wear past 4000 and the boulder breaks.
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        for x in 20..24 {
            world.grid.set(x, 6, Tile::Lava);
        }
        world.rolling_boulders.push(RollingBoulder {
            at: (20, 6),
            dir: (1, 0),
            step: 0,
            health: BOULDER_HEALTH,
            wear: 0,
            owner: world.keeper_id(),
        });
        for _ in 0..6 {
            world.step();
        }
        assert_eq!(world.rolling_boulders.len(), 1, "still rolling after six");
        assert_eq!(world.rolling_boulders[0].wear, 3996);
        world.step();
        assert!(world.rolling_boulders.is_empty(), "the seventh tick breaks it");
    }

    #[test]
    fn a_rolling_boulder_turns_when_rock_blocks_it() {
        // `0x44C760` reports the rock cell ahead blocked; with both
        // perpendicular cells open `0x497E70` reverses, and the turn costs
        // health/10 of wear.
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        world.grid.set(21, 6, Tile::Rock);
        world.rolling_boulders.push(RollingBoulder {
            at: (20, 6),
            dir: (1, 0),
            step: 0,
            health: BOULDER_HEALTH,
            wear: 0,
            owner: world.keeper_id(),
        });
        for _ in 0..4 {
            world.step();
        }
        let boulder = &world.rolling_boulders[0];
        assert_eq!(
            boulder.at,
            (20, 6),
            "the boulder does not enter the rock"
        );
        assert_eq!(boulder.dir, (-1, 0), "both sides open, so it reverses");
        assert_eq!(boulder.wear, BOULDER_HEALTH / 10);
    }

    #[test]
    fn doors_block_heroes_and_can_be_broken() {
        // A door is a wall for heroes and open ground for creatures.
        let mut corridor = Grid::filled(5, 3, Tile::Rock);
        for x in 0..5 {
            corridor.set(x, 1, Tile::Floor);
        }
        corridor.set(2, 1, Tile::Door);
        assert!(path_step(&corridor, (0, 1), (4, 1), true).is_some());
        assert!(path_step(&corridor, (0, 1), (4, 1), false).is_none());

        // A sealed heart with a single doored entrance: the hero must break in.
        let mut world = open_world();
        world.gold += 1000;
        world.creatures.clear();
        world.build(22, 4, 1, 1, RoomKind::Workshop).unwrap();
        world.manufacturing = 1000;
        for y in 10..=13 {
            for x in 17..=21 {
                let inside_heart = (18..=20).contains(&x) && (11..=12).contains(&y);
                if !inside_heart {
                    world.grid.set(x, y, Tile::Rock);
                }
            }
        }
        world.grid.set(19, 10, Tile::Floor);
        world.place_door(19, 10, DoorKind::Wooden).unwrap();
        assert!(path_step(&world.grid, (19, 8), world.heart_at, false).is_none());

        world.heroes.push(Hero {
            id: 98,
            kind: HeroKind::Knight,
            level: 1,
            at: (19, 8),
            hp: 500,
            max_hp: 500,
            boss: false,
            damage: 40,
            bounty: 35,
            cooldown: 0,
            move_cooldown: 0,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        // The hero will only march on the door once a wave is called.
        world.waves_spawned = 1;
        for _ in 0..400 {
            if world.grid.get(19, 10) != Some(Tile::Door) {
                break;
            }
            world.step();
        }
        assert_eq!(world.grid.get(19, 10), Some(Tile::Floor));
    }

    #[test]
    fn summons_are_paced_but_not_blocked_forever() {
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        world.mana = 1_000_000;
        world.summon(CreatureKind::Imp).expect("the first imp answers");
        let err = world
            .summon(CreatureKind::Imp)
            .expect_err("the next has to wait for the portal");
        assert!(err.contains("on its way"), "{err}");

        for _ in 0..SUMMON_INTERVAL {
            world.step();
        }
        world
            .summon(CreatureKind::Imp)
            .expect("once the walk is over the next one answers");
    }

    #[test]
    fn starving_creatures_lose_health() {
        let mut world = open_world();
        world.creatures.truncate(2);
        for _ in 0..10 {
            world.spawn_creature(CreatureKind::Troll, world.heart_at);
        }
        let before = world.creatures[2].hp;
        for _ in 0..200 {
            world.step();
        }
        assert!(world.creatures[2].hp < before);
    }

    #[test]
    fn prisoners_become_skeletons() {
        let mut world = open_world();
        world.gold = 5_000;
        world.build(20, 6, 2, 2, RoomKind::Prison).unwrap();
        world.prisoners.push(Prisoner {
            kind: HeroKind::Knight,
            at: (20, 6),
            progress: 0,
        });
        let mut raised = false;
        for _ in 0..800 {
            world.step();
            if world
                .creatures
                .iter()
                .any(|c| c.kind == CreatureKind::Skeleton)
            {
                raised = true;
                break;
            }
        }
        assert!(raised, "a prisoner should rise as a skeleton");
        assert!(world.prisoners.is_empty());
    }

    #[test]
    fn a_hero_with_no_road_breaks_the_wall() {
        // A Keeper who seals the gate would otherwise be invincible: the wave
        // still arrives, but no path to the heart exists and no door is near,
        // so a hero needs something else to do. It swings at the rock toward
        // the heart.
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        world.heroes.clear();
        world.imp_minimum = 0;
        world.free_imp_interval = u64::MAX;
        world.campaign = false;
        world.waves_total = 1;
        // A wave has been called, so the placed heroes are released.
        world.waves_spawned = 1;
        world.heart_at = (10, 5);
        for y in 0..10 {
            for x in 0..20 {
                if (x, y) != (3, 5) && (x, y) != world.heart_at {
                    world.grid.set(x, y, Tile::Rock);
                }
            }
        }
        world.grid.set(3, 5, Tile::Floor);
        let id = world.next_id;
        world.next_id += 1;
        world.heroes.push(Hero {
            id,
            kind: HeroKind::Knight,
            level: 1,
            at: (3, 5),
            hp: 100,
            max_hp: 100,
            boss: false,
            damage: 20,
            bounty: 10,
            cooldown: 0,
            move_cooldown: 0,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        // A reinforced row sheds its facing and leaves rock behind, so the
        // tile is not simply opened: what matters is that the hero works its
        // way out of the pocket instead of standing there for ever.
        for _ in 0..2_000 {
            world.step();
            if world.heroes[0].at != (3, 5) {
                break;
            }
        }
        assert_ne!(
            world.heroes[0].at,
            (3, 5),
            "the hero tunnels out instead of holding its post"
        );

        // And it gets all the way: the tunnel is worked at the imps' rate, so
        // a sealed realm is invaded inside a wave rather than an afternoon.
        let mut ticks = 0;
        while world.heart_hp == 3_900 && ticks < 6_000 {
            world.step();
            ticks += 1;
        }
        assert!(
            world.heart_hp < 3_900,
            "the hero reaches the heart; it stood {ticks} ticks in the rock"
        );
    }

    #[test]
    fn a_hero_with_an_unreachable_door_still_breaks_the_wall() {
        // Level 10's heroes could see a door they could not walk to and stood
        // at the water's edge for 17 000 ticks: the door leg of the walk had
        // no fall-through, so the tunnel never started. A door behind rock is
        // the same case in miniature.
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        world.heroes.clear();
        world.imp_minimum = 0;
        world.free_imp_interval = u64::MAX;
        world.campaign = false;
        world.waves_total = 1;
        world.waves_spawned = 1;
        world.heart_at = (10, 5);
        for y in 0..10 {
            for x in 0..20 {
                if (x, y) != (3, 5) && (x, y) != world.heart_at {
                    world.grid.set(x, y, Tile::Rock);
                }
            }
        }
        world.grid.set(3, 5, Tile::Floor);
        // A door of the Keeper's, walled off from the hero's pocket.
        world.doors.push(Door {
            at: (18, 8),
            kind: DoorKind::Wooden,
            owner: 1,
            hp: 100,
            retaliate: 0,
        });
        world.grid.set(18, 8, Tile::Door);
        let id = world.next_id;
        world.next_id += 1;
        world.heroes.push(Hero {
            id,
            kind: HeroKind::Knight,
            level: 1,
            at: (3, 5),
            hp: 100,
            max_hp: 100,
            boss: false,
            damage: 20,
            bounty: 10,
            cooldown: 0,
            move_cooldown: 0,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        let mut ticks = 0;
        while world.heart_hp == 3_900 && ticks < 8_000 {
            world.step();
            ticks += 1;
        }
        assert!(
            world.heart_hp < 3_900,
            "the hero tunnels past the unreachable door; it stood {ticks} ticks"
        );
    }

    #[test]
    fn ignore_the_gate_and_lose() {
        let mut world = World::campaign(5);
        // No creatures at all: a player who never fights back cannot kill the
        // boss wave, so the gate is only a delay before the heart falls. The
        // first wave waits out `FIRST_WAVE_GRACE`, so the run is longer than
        // the ten waves alone would need.
        world.creatures.clear();
        world.imp_minimum = 0;
        world.free_imp_interval = u64::MAX;
        for _ in 0..9_000 {
            world.step();
            if world.outcome.is_some() {
                break;
            }
        }
        assert_eq!(world.outcome, Some(Outcome::Defeat));
    }

    #[test]
    fn identical_games_stay_identical() {
        let mut a = World::campaign(3);
        let mut b = World::campaign(3);
        for _ in 0..300 {
            a.step();
            b.step();
        }
        assert_eq!(a.state_hash(), b.state_hash());
    }

    #[test]
    fn creatures_use_rooms_to_meet_their_needs() {
        let mut world = World::campaign(4);
        let heart = world.heart_at;
        let mut spots = Vec::new();
        for radius in 1i32..=4 {
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    if dx.abs() + dy.abs() != radius {
                        continue;
                    }
                    let at = (heart.0 + dx, heart.1 + dy);
                    if matches!(world.grid.get(at.0, at.1), Some(tile) if tile.is_walkable())
                        && world.grid.get(at.0, at.1) != Some(Tile::Heart)
                    {
                        spots.push(at);
                    }
                }
            }
        }
        assert!(spots.len() >= 2, "room sites near the heart");
        world.grid.set(spots[0].0, spots[0].1, Tile::Hatchery);
        world.grid.set(spots[1].0, spots[1].1, Tile::Lair);

        let hungry = world
            .creatures
            .iter()
            .position(|creature| creature.kind != CreatureKind::Imp)
            .expect("a starting warlock");
        world.creatures[hungry].hunger = HUNGER_LIMIT;
        for _ in 0..300 {
            world.step();
            if world.creatures[hungry].hunger < HUNGER_LIMIT {
                break;
            }
        }
        let fed = &world.creatures[hungry];
        assert!(fed.hunger < HUNGER_LIMIT, "still hungry: {}", fed.hunger);
        assert_eq!(world.grid.get(fed.at.0, fed.at.1), Some(Tile::Hatchery));

        let tired = world
            .creatures
            .iter()
            .position(|creature| creature.kind != CreatureKind::Imp)
            .expect("a starting warlock");
        world.creatures[tired].fatigue = FATIGUE_LIMIT;
        for _ in 0..300 {
            world.step();
            if world.creatures[tired].fatigue < FATIGUE_LIMIT {
                break;
            }
        }
        let rested = &world.creatures[tired];
        assert!(
            rested.fatigue < FATIGUE_LIMIT,
            "still tired: {}",
            rested.fatigue
        );
        assert_eq!(world.grid.get(rested.at.0, rested.at.1), Some(Tile::Lair));
    }

    #[test]
    fn hatcheries_lay_chickens_on_the_shipped_schedule() {
        let mut world = World::campaign(4);
        let keeper = world.keeper_id();
        let heart = world.heart_at;
        // Raise a six-tile hatchery on walkable ground near the heart and
        // deed it to the Keeper, the way built rooms are owned.
        let mut tiles = 0u32;
        'raise: for radius in 1i32..=5 {
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    if dx.abs() + dy.abs() != radius {
                        continue;
                    }
                    let at = (heart.0 + dx, heart.1 + dy);
                    if matches!(world.grid.get(at.0, at.1), Some(tile) if tile.is_walkable())
                        && world.grid.get(at.0, at.1) != Some(Tile::Heart)
                    {
                        world.grid.set(at.0, at.1, Tile::Hatchery);
                        world.grid.set_owner(at.0, at.1, keeper);
                        tiles += 1;
                        if tiles == 6 {
                            break 'raise;
                        }
                    }
                }
            }
        }
        assert_eq!(tiles, 6, "room for a six-tile hatchery");
        let wait = hatchery_generation_ticks(tiles, world.hatchery_base);
        assert!(wait > 2, "the shipped base paces laying over ticks");
        for _ in 0..wait - 1 {
            world.step();
        }
        assert!(
            world.chickens.iter().all(|bird| bird.owner != keeper),
            "nothing lays before its clock is due"
        );
        world.step();
        let mine: Vec<_> = world
            .chickens
            .iter()
            .filter(|bird| bird.owner == keeper)
            .collect();
        assert_eq!(mine.len(), 1, "the due clock lays one bird");
        for bird in &mine {
            assert_eq!(
                world.grid.get(bird.at.0, bird.at.1),
                Some(Tile::Hatchery),
                "birds land on the hatchery"
            );
        }
        assert_eq!(world.hatchery_last.get(&keeper), Some(&world.tick));
        // The flock keeps coming until the room's own two-per-tile cap
        // holds it. Hunger is zeroed so no eater disturbs the count.
        for creature in world.creatures.iter_mut() {
            creature.hunger = 0;
        }
        for _ in 0..wait * 12 {
            world.step();
            for creature in world.creatures.iter_mut() {
                creature.hunger = creature.hunger.min(56);
            }
        }
        let flock = world
            .chickens
            .iter()
            .filter(|bird| bird.owner == keeper)
            .count();
        assert_eq!(flock, 12, "the cap holds the flock: {flock}");
    }

    #[test]
    fn a_large_hatchery_stops_at_the_shipped_twelve() {
        // Nine tiles would feed eighteen by the room's two-per-tile blurb,
        // but the shipped per-side gate (`0x4d3726`, variable 86 = 12)
        // holds the flock at twelve.
        let mut world = World::campaign(4);
        let keeper = world.keeper_id();
        world.chicken_cap = CHICKEN_CAP_PER_SIDE;
        for creature in world.creatures.iter_mut() {
            creature.hunger = 0;
        }
        let heart = world.heart_at;
        let mut tiles = 0u32;
        'raise: for radius in 1i32..=7 {
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    if dx.abs() + dy.abs() != radius {
                        continue;
                    }
                    let at = (heart.0 + dx, heart.1 + dy);
                    if matches!(world.grid.get(at.0, at.1), Some(tile) if tile.is_walkable())
                        && world.grid.get(at.0, at.1) != Some(Tile::Heart)
                    {
                        world.grid.set(at.0, at.1, Tile::Hatchery);
                        world.grid.set_owner(at.0, at.1, keeper);
                        tiles += 1;
                        if tiles == 9 {
                            break 'raise;
                        }
                    }
                }
            }
        }
        assert_eq!(tiles, 9, "room for a nine-tile hatchery");
        let wait = hatchery_generation_ticks(9, world.hatchery_base);
        for _ in 0..wait * 20 {
            world.step();
            for creature in world.creatures.iter_mut() {
                creature.hunger = creature.hunger.min(56);
            }
        }
        let flock = world
            .chickens
            .iter()
            .filter(|bird| bird.owner == keeper)
            .count();
        assert_eq!(flock, 12, "the shipped twelve holds: {flock}");
    }

    #[test]
    fn chicken_landing_tiles_are_deterministic() {
        // The uniform pick runs on the seeded clock, so two identical
        // dungeons lay on identical tiles.
        fn laid_tiles() -> Vec<(i32, i32)> {
            let mut world = World::campaign(4);
            let keeper = world.keeper_id();
            let heart = world.heart_at;
            let mut tiles = 0u32;
            'raise: for radius in 1i32..=5 {
                for dy in -radius..=radius {
                    for dx in -radius..=radius {
                        if dx.abs() + dy.abs() != radius {
                            continue;
                        }
                        let at = (heart.0 + dx, heart.1 + dy);
                        if matches!(world.grid.get(at.0, at.1), Some(tile) if tile.is_walkable())
                            && world.grid.get(at.0, at.1) != Some(Tile::Heart)
                        {
                            world.grid.set(at.0, at.1, Tile::Hatchery);
                            world.grid.set_owner(at.0, at.1, keeper);
                            tiles += 1;
                            if tiles == 4 {
                                break 'raise;
                            }
                        }
                    }
                }
            }
            assert_eq!(tiles, 4, "room for a four-tile hatchery");
            for _ in 0..20_000 {
                world.step();
                if world.chickens.len() >= 3 {
                    break;
                }
            }
            assert!(world.chickens.len() >= 3, "the clock lays");
            world.chickens.iter().map(|bird| bird.at).collect()
        }
        assert_eq!(laid_tiles(), laid_tiles());
    }

    #[test]
    fn a_meal_needs_a_bird_on_the_tile() {
        let mut world = World::campaign(4);
        let keeper = world.keeper_id();
        // One deeded hatchery tile with the clock wound past caring: no
        // bird arrives on its own while the test runs.
        let heart = world.heart_at;
        let tile = (1i32..=5)
            .flat_map(|radius| {
                (-radius..=radius).flat_map(move |dy| {
                    (-radius..=radius)
                        .filter(move |dx| dx.abs() + dy.abs() == radius)
                        .map(move |dx| (heart.0 + dx, heart.1 + dy))
                })
            })
            .find(|at| {
                matches!(world.grid.get(at.0, at.1), Some(tile) if tile.is_walkable())
                    && world.grid.get(at.0, at.1) != Some(Tile::Heart)
            })
            .expect("a tile for one hatchery");
        world.grid.set(tile.0, tile.1, Tile::Hatchery);
        world.grid.set_owner(tile.0, tile.1, keeper);
        world.hatchery_base = u32::MAX;
        let eater = world
            .creatures
            .iter()
            .position(|creature| creature.kind != CreatureKind::Imp)
            .expect("a starting warlock");
        world.creatures[eater].at = tile;
        world.creatures[eater].hunger = HUNGER_LIMIT;
        world.creatures[eater].job = Job::Eat;
        let kind = world.creatures[eater].kind;
        let hp = world.creatures[eater].hp;
        world.step();
        // The table is set but nothing is served: hunger does not fall,
        // hit points do not rise, and the bird count stays empty.
        assert!(
            world.creatures[eater].hunger >= HUNGER_LIMIT,
            "hunger without a bird: {}",
            world.creatures[eater].hunger
        );
        assert_eq!(world.creatures[eater].hp, hp);
        assert!(world.chickens.is_empty());
        assert_eq!(world.creatures[eater].job, Job::Eat);
        // Hand the kitchen one bird: the eater takes a whole-chicken bite.
        let before = world.creatures[eater].hunger;
        let id = world.next_id;
        world.next_id += 1;
        world.chickens.push(Chicken {
            id,
            owner: keeper,
            at: tile,
        });
        world.step();
        let step = kind.hunger_step().max(1);
        let bite = (100 + step - 1) / step;
        // The hunger clock may add its own point on the same tick the
        // bird goes down, so both landings count as one bite eaten.
        let after = world.creatures[eater].hunger;
        assert!(
            after == before - bite || after == before + 1 - bite,
            "one bird, one bite: {before} -> {after}, bite {bite}"
        );
        let max = world.creatures[eater].max_hp();
        assert_eq!(
            world.creatures[eater].hp,
            (hp + kind.health_per_chicken()).min(max)
        );
        assert!(world.chickens.is_empty(), "the bird is eaten");
    }

    #[test]
    fn hunger_without_chickens_still_starves() {
        let mut world = World::campaign(4);
        let keeper = world.keeper_id();
        let heart = world.heart_at;
        let tile = (1i32..=5)
            .flat_map(|radius| {
                (-radius..=radius).flat_map(move |dy| {
                    (-radius..=radius)
                        .filter(move |dx| dx.abs() + dy.abs() == radius)
                        .map(move |dx| (heart.0 + dx, heart.1 + dy))
                })
            })
            .find(|at| {
                matches!(world.grid.get(at.0, at.1), Some(tile) if tile.is_walkable())
                    && world.grid.get(at.0, at.1) != Some(Tile::Heart)
            })
            .expect("a tile for one hatchery");
        world.grid.set(tile.0, tile.1, Tile::Hatchery);
        world.grid.set_owner(tile.0, tile.1, keeper);
        world.hatchery_base = u32::MAX;
        let hungry = world
            .creatures
            .iter()
            .position(|creature| creature.kind != CreatureKind::Imp)
            .expect("a starting warlock");
        world.creatures[hungry].at = tile;
        world.creatures[hungry].hunger = 100;
        world.creatures[hungry].job = Job::Eat;
        let max = world.creatures[hungry].max_hp();
        world.creatures[hungry].hp = max;
        // Forty ticks hold several starvation clocks; none of them finds
        // a bird, so hunger pins at 100 while hit points fall.
        for _ in 0..40 {
            world.step();
        }
        assert_eq!(world.creatures[hungry].hunger, 100);
        assert!(
            world.creatures[hungry].hp < max,
            "starvation bites with no birds"
        );
        assert_eq!(world.creatures[hungry].job, Job::Eat);
        assert!(world.chickens.is_empty());
    }

    #[test]
        fn saves_keep_chickens_and_their_clocks() {
        let mut world = World::campaign(4);
        let keeper = world.keeper_id();
        let heart = world.heart_at;
        let mut tiles = 0u32;
        'raise: for radius in 1i32..=5 {
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    if dx.abs() + dy.abs() != radius {
                        continue;
                    }
                    let at = (heart.0 + dx, heart.1 + dy);
                    if matches!(world.grid.get(at.0, at.1), Some(tile) if tile.is_walkable())
                        && world.grid.get(at.0, at.1) != Some(Tile::Heart)
                    {
                        world.grid.set(at.0, at.1, Tile::Hatchery);
                        world.grid.set_owner(at.0, at.1, keeper);
                        tiles += 1;
                        if tiles == 2 {
                            break 'raise;
                        }
                    }
                }
            }
        }
        assert_eq!(tiles, 2, "room for a two-tile hatchery");
        for _ in 0..5_000 {
            world.step();
            if !world.chickens.is_empty() {
                break;
            }
        }
        assert!(!world.chickens.is_empty(), "the clock lays");
        let saved = world.save_text();
        assert!(saved.starts_with("freedkii-save 58\n"));
        let loaded = World::load_text(&saved).expect("a readable save");
        assert_eq!(loaded.chickens, world.chickens);
        assert_eq!(loaded.hatchery_last, world.hatchery_last);
        assert_eq!(loaded.hatchery_base, world.hatchery_base);
        assert_eq!(loaded.chicken_cap, world.chicken_cap);
        assert_eq!(loaded.state_hash(), world.state_hash());
    }

    #[test]
    fn a_possessed_creature_can_move_and_be_slapped() {
        let mut world = World::campaign(6);
        let (id, at) = world
            .creatures
            .iter()
            .find(|creature| creature.kind != CreatureKind::Imp)
            .map(|creature| (creature.id, creature.at))
            .expect("a starting warlock");

        let mut moved = false;
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            if world.move_creature(id, dx, dy).is_ok() {
                moved = true;
                break;
            }
        }
        assert!(moved, "no walkable tile next to {at:?}");
        let index = world
            .creatures
            .iter()
            .position(|creature| creature.id == id)
            .unwrap();
        let new_at = world.creatures[index].at;
        assert_ne!(new_at, at);

        let hp = world.creatures[index].hp;
        world.slap(new_at.0, new_at.1).unwrap();
        assert_eq!(world.creatures[index].hp, hp - 1);
    }

    #[test]
    fn a_group_order_refuses_an_empty_group_and_solid_rock() {
        let mut world = World::campaign(6);
        let error = world.order_group_move((1, 1)).unwrap_err();
        assert!(error.contains("no creatures"), "{error}");

        let id = world
            .creatures
            .iter()
            .find(|creature| creature.kind != CreatureKind::Imp)
            .map(|creature| creature.id)
            .expect("a starting warlock");
        world.add_to_group(id).unwrap();
        let rock = (0..world.grid.height())
            .flat_map(|y| (0..world.grid.width()).map(move |x| (x, y)))
            .find(|(x, y)| world.grid.get(*x, *y) == Some(Tile::Rock))
            .expect("the map has rock");
        let error = world.order_group_move(rock).unwrap_err();
        assert!(error.contains("walkable"), "{error}");
    }

    #[test]
    fn an_ordered_group_walks_to_its_tile_and_then_follows_again() {
        let mut world = World::campaign(6);
        let (id, from) = world
            .creatures
            .iter()
            .find(|creature| creature.kind != CreatureKind::Imp)
            .map(|creature| (creature.id, creature.at))
            .expect("a starting warlock");
        world.add_to_group(id).unwrap();

        let target = (0..world.grid.height())
            .flat_map(|y| (0..world.grid.width()).map(move |x| (x, y)))
            .filter(|at| world.grid.get(at.0, at.1).is_some_and(Tile::is_walkable))
            .filter(|at| {
                let distance = (at.0 - from.0).abs() + (at.1 - from.1).abs();
                (2..=4).contains(&distance)
            })
            .find(|at| {
                path_step_for(&world.grid, &world.doors, world.keeper_id(), from, *at).is_some()
            })
            .expect("a reachable tile a few steps away");

        assert_eq!(world.order_group_move(target).unwrap(), 1);
        let index = world
            .creatures
            .iter()
            .position(|creature| creature.id == id)
            .unwrap();
        assert_eq!(world.creatures[index].objective, Some(target));
        for _ in 0..600 {
            world.step();
            if world.creatures[index].objective.is_none() {
                break;
            }
        }
        assert_eq!(
            world.creatures[index].objective, None,
            "the order completes on arrival"
        );
        assert_eq!(world.creatures[index].at, target);
    }

    #[test]
    fn a_possessed_attack_order_turns_the_group_on_the_target() {
        // The click handler's attack path (`0x5083e0`) stores the thing tag
        // (`player+0x4c3`) with the `0x50b3c0` tick (`+0x4c5`); the port keeps
        // that target until it falls, and the leader's group closes on it.
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        world.spawn_creature(CreatureKind::Troll, (20, 11));
        world.spawn_creature(CreatureKind::Troll, (20, 12));
        let leader = world.creatures[0].id;
        let follower = world.creatures[1].id;
        world.note_possession(leader);
        world.add_to_group(follower).unwrap();
        world.heroes.push(Hero {
            id: 80,
            kind: HeroKind::Knight,
            level: 1,
            at: (21, 12),
            hp: 30,
            max_hp: 30,
            boss: false,
            damage: 0,
            bounty: 0,
            cooldown: 100_000,
            move_cooldown: 100_000,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });

        world
            .order_possessed_attack(PossessedTarget::Hero(80))
            .unwrap();
        assert_eq!(
            world.possessed_target(),
            Some(PossessedTarget::Hero(80))
        );
        // Naming a target puts the followers on a fighting footing.
        assert!(
            world
                .creatures
                .iter()
                .find(|creature| creature.id == follower)
                .is_some_and(|creature| creature.job == Job::Fight)
        );
        // The follower stands beside the named hero, so the strike lands
        // inside the order's thirteen-tick window.
        let start = world.heroes[0].hp;
        let mut struck = false;
        for _ in 0..40 {
            world.step();
            match world.heroes.iter().find(|hero| hero.id == 80) {
                Some(hero) => {
                    if hero.hp < start {
                        struck = true;
                        break;
                    }
                }
                // Killed outright: the cleanup pass takes the fallen out of
                // the level, which is a strike too.
                None => {
                    struck = true;
                    break;
                }
            }
        }
        assert!(struck, "the group struck its named target");
        // The order dies with the target: the tick then drops it.
        for _ in 0..50 {
            world.step();
            if world.possessed_target().is_none() {
                break;
            }
        }
        assert_eq!(world.possessed_target(), None);
    }

    #[test]
    fn a_possessed_attack_order_lapses_thirteen_ticks_past_the_click() {
        // The per-player update (`FUN_00480e40`) clears `PossessedTargetTag`
        // once `PossessedTargetAttackTime + DAT_006dd618 * 3 < FUN_0050b3c0()`;
        // the cadence word is 4 in every shipped level, so the window is
        // thirteen counter ticks. A target the group cannot reach in time
        // survives, and the order dies on its own.
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        world.spawn_creature(CreatureKind::Troll, (20, 11));
        world.spawn_creature(CreatureKind::Troll, (20, 12));
        let leader = world.creatures[0].id;
        let follower = world.creatures[1].id;
        world.note_possession(leader);
        world.add_to_group(follower).unwrap();
        world.heroes.push(Hero {
            id: 80,
            kind: HeroKind::Knight,
            level: 1,
            at: (30, 18),
            hp: 60,
            max_hp: 60,
            boss: false,
            damage: 0,
            bounty: 0,
            cooldown: 100_000,
            move_cooldown: 100_000,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        world
            .order_possessed_attack(PossessedTarget::Hero(80))
            .unwrap();
        for _ in 0..5 {
            world.step();
        }
        assert_eq!(
            world.possessed_target(),
            Some(PossessedTarget::Hero(80)),
            "the order stands inside its window"
        );
        for _ in 0..20 {
            world.step();
        }
        assert_eq!(
            world.possessed_target(),
            None,
            "the order lapses thirteen ticks past the click"
        );
        assert!(
            world.heroes.iter().any(|hero| hero.id == 80 && hero.hp == 60),
            "the unreachable hero survives the lapsed order"
        );
    }

    #[test]
    fn an_attack_order_overrides_a_move_order_and_dies_with_possession() {
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        world.spawn_creature(CreatureKind::Troll, (20, 11));
        world.spawn_creature(CreatureKind::Troll, (20, 12));
        let leader = world.creatures[0].id;
        let follower = world.creatures[1].id;
        world.note_possession(leader);
        world.add_to_group(follower).unwrap();
        let mut rival = Creature::new(900, CreatureKind::Troll, (21, 12));
        rival.owner = 5;
        rival.hp = 20;
        world.creatures.push(rival);

        // A dead target cannot be named, nor can one of the Keeper's own.
        assert!(
            world
                .order_possessed_attack(PossessedTarget::Creature(123_456))
                .is_err()
        );
        assert!(
            world
                .order_possessed_attack(PossessedTarget::Creature(follower))
                .unwrap_err()
                .contains("serves you")
        );

        let far = (0..world.grid.height())
            .flat_map(|y| (0..world.grid.width()).map(move |x| (x, y)))
            .filter(|at| world.grid.get(at.0, at.1).is_some_and(Tile::is_walkable))
            .find(|at| (at.0 - 20).abs() + (at.1 - 12).abs() >= 8)
            .expect("a far walkable tile");
        world.order_group_move(far).unwrap();
        let index = world
            .creatures
            .iter()
            .position(|creature| creature.id == follower)
            .unwrap();
        assert_eq!(world.creatures[index].objective, Some(far));

        world
            .order_possessed_attack(PossessedTarget::Creature(900))
            .unwrap();
        let index = world
            .creatures
            .iter()
            .position(|creature| creature.id == follower)
            .unwrap();
        assert_eq!(
            world.creatures[index].objective, None,
            "the attack order cancels the march"
        );
        let start = world
            .creatures
            .iter()
            .find(|creature| creature.id == 900)
            .map(|creature| creature.hp)
            .unwrap();
        for _ in 0..400 {
            world.step();
            let alive = world
                .creatures
                .iter()
                .any(|creature| creature.id == 900 && creature.hp > 0);
            if !alive {
                break;
            }
        }
        let end = world
            .creatures
            .iter()
            .find(|creature| creature.id == 900)
            .map(|creature| creature.hp)
            .unwrap_or(0);
        assert!(end < start, "the group struck the rival");
        world.step();
        assert_eq!(
            world.possessed_target(), None,
            "the order dies with the target"
        );

        // Leaving possession disbands everything the order built.
        let mut fresh = Creature::new(901, CreatureKind::Troll, (21, 12));
        fresh.owner = 5;
        world.creatures.push(fresh);
        world
            .order_possessed_attack(PossessedTarget::Creature(901))
            .unwrap();
        world.release_possession();
        assert_eq!(world.possessed_creature(), None);
        assert_eq!(world.group_count(), 0);
        assert_eq!(world.possessed_target(), None);
    }

    #[test]
    fn a_realm_opens_only_the_rooms_it_offers() {
        let mut world = open_world();
        world.set_available_rooms(&[RoomKind::Lair, RoomKind::Hatchery]);
        assert!(world.room_available(RoomKind::Lair));
        assert!(!world.room_available(RoomKind::Treasury));
        world.gold = 5_000;
        let error = world.build(20, 6, 1, 1, RoomKind::Treasury).unwrap_err();
        assert!(error.contains("not available"), "{error}");
        world.build(20, 6, 1, 1, RoomKind::Lair).unwrap();

        // The original's Make trigger opens a room later in the level.
        assert!(world.make_room_available(RoomKind::Treasury));
        assert!(!world.make_room_available(RoomKind::Treasury));
        world.build(22, 6, 1, 1, RoomKind::Treasury).unwrap();
    }

    #[test]
    fn a_realm_offers_only_its_own_traps_doors_and_spells() {
        let mut world = open_world();
        world.set_available_traps(&[TrapKind::Spike]);
        world.set_available_doors(&[DoorKind::Wooden]);
        world.set_available_spells(&[Spell::Heal]);
        assert!(world.trap_available(TrapKind::Spike));
        assert!(!world.trap_available(TrapKind::Lightning));
        assert!(world.door_available(DoorKind::Wooden));
        assert!(!world.door_available(DoorKind::Steel));
        assert!(world.spell_available(Spell::Heal));
        assert!(!world.spell_available(Spell::Inferno));

        let error = world.cast(Spell::Inferno).unwrap_err();
        assert!(error.contains("not offered"), "{error}");
        let at = world
            .grid
            .find_nearest(world.heart_at, Tile::Floor)
            .expect("the open world has floor");
        let error = world
            .place_trap(at.0, at.1, TrapKind::Lightning)
            .unwrap_err();
        assert!(error.contains("not offered"), "{error}");
        let error = world.place_door(at.0, at.1, DoorKind::Steel).unwrap_err();
        assert!(error.contains("not offered"), "{error}");

        // The save carries the three lists the same way it carries the rooms.
        let loaded = World::load_text(&world.save_text()).unwrap();
        assert_eq!(loaded.available_traps, vec![TrapKind::Spike]);
        assert_eq!(loaded.available_doors, vec![DoorKind::Wooden]);
        assert_eq!(loaded.available_spells, vec![Spell::Heal]);
    }

    #[test]
    fn a_library_researches_the_realms_order_in_turn() {
        let mut world = open_world();
        world.set_available_spells(&[]);
        world.set_available_traps(&[]);
        world.set_research_order(vec![
            ResearchStep {
                target: ResearchTarget::Spell(Spell::Heal),
                points: 24,
            },
            ResearchStep {
                target: ResearchTarget::Trap(TrapKind::Spike),
                points: 12,
            },
        ]);
        assert_eq!(
            world.research_target().map(|step| step.target),
            Some(ResearchTarget::Spell(Spell::Heal))
        );
        assert_eq!(
            world.research_queue_position(ResearchTarget::Spell(Spell::Heal)),
            Some(1)
        );
        assert_eq!(
            world.research_queue_position(ResearchTarget::Trap(TrapKind::Spike)),
            Some(2)
        );

        // A step only grants its object once the shipped requirement is met.
        world.add_research_points(23);
        assert!(!world.spell_available(Spell::Heal));
        assert_eq!(world.research_percent(), 95);
        world.add_research_points(1);
        assert!(world.spell_available(Spell::Heal));
        assert_eq!(
            world.research_target().map(|step| step.target),
            Some(ResearchTarget::Trap(TrapKind::Spike))
        );

        // The original discards the overflow and starts the next step at zero.
        world.add_research_points(11);
        assert!(!world.trap_available(TrapKind::Spike));
        world.add_research_points(1);
        assert!(world.trap_available(TrapKind::Spike));
        assert!(world.research_target().is_none());
        assert_eq!(
            world.research_queue_position(ResearchTarget::Trap(TrapKind::Spike)),
            None,
            "a granted step is no longer queued"
        );

        // The order and its progress travel in the save.
        let loaded = World::load_text(&world.save_text()).unwrap();
        assert!(loaded.spell_available(Spell::Heal));
        assert!(loaded.trap_available(TrapKind::Spike));
        assert_eq!(loaded.research_order.len(), 2);
        assert_eq!(loaded.research_step, 2);
    }

    #[test]
    fn save_and_load_round_trip() {
        let mut world = World::campaign(9);
        world.gold = 5_000;
        world.set_available_rooms(&[RoomKind::Treasury, RoomKind::Lair]);
        world.build(16, 8, 3, 2, RoomKind::Treasury).unwrap();
        world.summon(CreatureKind::Goblin).unwrap();
        for _ in 0..500 {
            world.step();
        }
        let text = world.save_text();
        let loaded = World::load_text(&text).unwrap();
        assert_eq!(
            loaded.available_rooms,
            vec![RoomKind::Treasury, RoomKind::Lair]
        );
        assert_eq!(world.state_hash(), loaded.state_hash());
        assert_eq!(text, loaded.save_text());
    }

    #[test]
    fn an_original_sized_map_survives_save_and_load() {
        // The retail levels are up to 121x66, so the save has to carry the
        // dimensions rather than assume 40x24.
        let grid = Grid::filled(9, 7, Tile::Floor);
        let mut grid = grid;
        grid.set(0, 0, Tile::Rock);
        grid.set(8, 6, Tile::Gold);
        let mut world = World::from_layout(3, 11, Difficulty::Hard, grid, (4, 3), (8, 6));
        world.gold = 5_000;
        world.build(4, 3, 2, 2, RoomKind::Lair).unwrap();
        for _ in 0..120 {
            world.step();
        }
        let text = world.save_text();
        let loaded = World::load_text(&text).unwrap();
        assert_eq!(loaded.grid.width(), 9);
        assert_eq!(loaded.grid.height(), 7);
        assert_eq!(world.state_hash(), loaded.state_hash());
        assert_eq!(text, loaded.save_text());
    }

    #[test]
    fn a_dungeon_short_of_imps_is_supplied_with_workers() {
        let mut world = World::start_with(9, 0, Difficulty::Normal);
        world.creatures.retain(|c| c.kind != CreatureKind::Imp);
        world.configure_imps(4, 12);
        let imps = |world: &World| {
            world
                .creatures
                .iter()
                .filter(|c| c.kind == CreatureKind::Imp)
                .count()
        };
        for _ in 0..11 {
            world.step();
        }
        assert_eq!(imps(&world), 0);
        world.step();
        assert_eq!(
            imps(&world),
            1,
            "the first free imp arrives after five seconds"
        );
        for _ in 0..36 {
            world.step();
        }
        assert_eq!(imps(&world), 4, "the rule stops at the shipped minimum");
        for _ in 0..24 {
            world.step();
        }
        assert_eq!(imps(&world), 4, "a full dungeon gets no more free imps");
    }

    #[test]
    fn difficulty_makes_heroes_tougher() {
        let mut easy = World::start_with(23, 0, Difficulty::Easy);
        easy.waves_total = 1;
        easy.tick = FIRST_WAVE_GRACE.div_ceil(easy.wave_interval()) * easy.wave_interval();
        easy.spawn_wave();
        let mut hard = World::start_with(23, 0, Difficulty::Hard);
        hard.waves_total = 1;
        hard.tick = FIRST_WAVE_GRACE.div_ceil(hard.wave_interval()) * hard.wave_interval();
        hard.spawn_wave();

        let easy_hp: i32 = easy.heroes.iter().map(|hero| hero.hp).sum();
        let hard_hp: i32 = hard.heroes.iter().map(|hero| hero.hp).sum();
        let easy_damage: i32 = easy.heroes.iter().map(|hero| hero.damage).sum();
        let hard_damage: i32 = hard.heroes.iter().map(|hero| hero.damage).sum();
        assert!(hard_hp > easy_hp, "{hard_hp} vs {easy_hp}");
        assert!(hard_damage > easy_damage, "{hard_damage} vs {easy_damage}");
        assert!(hard.heroes.len() >= easy.heroes.len());
        assert!(easy.gold > hard.gold);
        assert!(easy.mana > hard.mana);
    }

    #[test]
    fn surviving_army_carries_to_the_next_level() {
        let mut world = World::start(7, 0);
        world.waves_total = 0;
        world.step();
        assert_eq!(world.outcome, Some(Outcome::Victory));

        let veteran = world
            .creatures
            .iter_mut()
            .find(|creature| creature.kind == CreatureKind::Warlock)
            .expect("a starting warlock");
        veteran.xp = 123;
        veteran.hp = veteran.max_hp() / 2;
        let kind = veteran.kind;
        world.score = 777;

        let next = world.next_level().unwrap();
        assert_eq!(next.level, 1);
        assert_eq!(next.score, 777);
        assert_eq!(next.difficulty, world.difficulty);
        let carried = next
            .creatures
            .iter()
            .find(|creature| creature.kind == kind && creature.xp == 123)
            .expect("the veteran should follow you");
        assert!(carried.hp > 0 && carried.hp <= carried.max_hp());
    }

    #[test]
    fn a_claimed_portal_brings_creatures() {
        let mut world = World::start(5, 0);
        // The generated level starts with an army, which would stretch the
        // first wait past the interesting ticks; start bare so the drives
        // below land exactly on the shipped schedule, and silence the free
        // imp that would otherwise arrive before the walk.
        world.creatures.clear();
        world.configure_imps(0, 100_000);
        let portal = (world.heart_at.0 + 3, world.heart_at.1);
        world.grid.set(portal.0, portal.1, Tile::Portal);
        // A bare room's deadline is `(0 + 25) * 4 = 100` engine turns, or 300
        // port ticks, and the deadline tick itself fires: `cmp`/`sbb ecx,ecx`/
        // `inc ecx` at `0x4d10f2` makes the `je 0x4d1114` mean "still early".
        // A raw portal is no room of the Keeper's, so it keeps no `+0x49`
        // record and walks nothing.
        world.tick = 298;
        world.step();
        assert_eq!(world.portal_arrivals, 0, "unclaimed portals stay silent");
        assert!(
            world.portal_walks.is_empty(),
            "an unclaimed portal is no room and keeps no walk record"
        );

        world.grid.set(portal.0, portal.1, Tile::ClaimedPortal);
        world.tick = 299;
        world.step();
        assert_eq!(world.portal_arrivals, 1, "the bare walk fires at 300");
        assert_eq!(
            world.portal_walks.get(&portal),
            Some(&PortalWalk {
                stamp: 300,
                admitted: 1,
            })
        );
        assert!(world
            .creatures
            .iter()
            .any(|creature| manhattan(creature.at, portal) <= 2));

        // `FUN_004d1de0` bails out while the player's portal flag is clear, so
        // action 37's close silences the portal; reopening it resumes the
        // attraction. One admission stretches the wait to `(1 + 25) * 4 =
        // 104` engine turns, 312 port ticks, so past the 300 stamp the
        // deadline is 612: the closed gate restamps on its own tick and the
        // room's count holds.
        world.tick = 610;
        world.step();
        assert_eq!(world.portal_arrivals, 1, "tick 611 is short of 612");
        assert_eq!(world.portal_walks.get(&portal).map(|walk| walk.stamp), Some(300));

        world.script_state.portal_status = false;
        world.tick = 611;
        world.step();
        assert_eq!(world.portal_arrivals, 1, "a closed portal draws nothing");
        assert_eq!(
            world.portal_walks.get(&portal),
            Some(&PortalWalk {
                stamp: 612,
                admitted: 1,
            })
        );

        world.script_state.portal_status = true;
        world.tick = 922;
        world.step();
        assert_eq!(world.portal_arrivals, 1, "tick 923 is short of 924");
        world.tick = 923;
        world.step();
        assert_eq!(world.portal_arrivals, 2, "the reopened portal draws again");
    }

    /// Every portal room keeps its own `+0x49` stamp and `+0x4d` admissions,
    /// so a second portal starts its own bare schedule when it is built.
    #[test]
    fn each_portal_room_walks_on_its_own_stamp() {
        let mut world = World::start(5, 0);
        world.creatures.clear();
        world.configure_imps(0, 100_000);
        let first = (world.heart_at.0 + 3, world.heart_at.1);
        let second = (world.heart_at.0 - 3, world.heart_at.1);
        world.grid.set(first.0, first.1, Tile::ClaimedPortal);
        world.tick = 299;
        world.step();
        assert_eq!(world.portal_arrivals, 1);
        assert_eq!(
            world.portal_walks.get(&first),
            Some(&PortalWalk {
                stamp: 300,
                admitted: 1,
            })
        );

        // The second room appears with both words cleared, so its first
        // deadline is the bare 300 ticks after the clock, not the first
        // room's 612.
        world.grid.set(second.0, second.1, Tile::ClaimedPortal);
        world.tick = 399;
        world.step();
        assert_eq!(world.portal_arrivals, 2, "the new room walks at once");
        assert_eq!(
            world.portal_walks.get(&second),
            Some(&PortalWalk {
                stamp: 400,
                admitted: 1,
            })
        );

        world.tick = 611;
        world.step();
        assert_eq!(world.portal_arrivals, 3, "the first room's 612 arrives");
        assert_eq!(world.portal_walks.get(&first).map(|walk| walk.stamp), Some(612));
        assert_eq!(world.portal_walks.get(&second).map(|walk| walk.admitted), Some(1));

        world.tick = 711;
        world.step();
        assert_eq!(world.portal_arrivals, 4, "the second room's 712 arrives");
        assert_eq!(world.portal_walks.get(&second).map(|walk| walk.stamp), Some(712));
        assert_eq!(world.portal_walks.get(&first).map(|walk| walk.admitted), Some(2));
    }

    /// A room's walk scheduler fires at `stamp + (admitted^2 + 25) * 4`
    /// engine turns, three port ticks each: bare at 300, then `(1 + 25) * 4`
    /// turns, 312 ticks, once its first admission counts. The deadline tick
    /// fires.
    #[test]
    fn portal_walks_follow_the_shipped_schedule() {
        let mut world = World::start(5, 0);
        world.creatures.clear();
        world.configure_imps(0, 100_000);
        let portal = (world.heart_at.0 + 3, world.heart_at.1);
        world.grid.set(portal.0, portal.1, Tile::ClaimedPortal);
        world.tick = 298;
        world.step();
        assert_eq!(world.portal_arrivals, 0, "tick 299 is short of the deadline");
        assert_eq!(
            world.portal_walks.get(&portal),
            Some(&PortalWalk {
                stamp: 0,
                admitted: 0,
            })
        );
        world.tick = 299;
        world.step();
        assert_eq!(world.portal_arrivals, 1, "the bare walk fires at 300");
        assert_eq!(
            world.portal_walks.get(&portal),
            Some(&PortalWalk {
                stamp: 300,
                admitted: 1,
            })
        );

        world.tick = 610;
        world.step();
        assert_eq!(world.portal_arrivals, 1, "tick 611 is short of 612");
        assert_eq!(world.portal_walks.get(&portal).map(|walk| walk.stamp), Some(300));
        world.tick = 611;
        world.step();
        assert_eq!(world.portal_arrivals, 2, "the stretched walk lands at 612");
        assert_eq!(
            world.portal_walks.get(&portal),
            Some(&PortalWalk {
                stamp: 612,
                admitted: 2,
            })
        );
    }

    /// Each portal room keeps its own `+0x49` stamp and `+0x4d` admissions,
    /// so two rivals' portals walk on their own schedules whatever the Keeper
    /// or each other does. A placed creature is not an admission: only a
    /// creature the room drew bumps its count.
    #[test]
    fn rivals_walk_their_own_schedule() {
        let mut grid = Grid::filled(14, 12, Tile::Floor);
        grid.set(1, 4, Tile::Heart);
        grid.set_owner(1, 4, 3);
        for (x, y, owner) in [(8, 3, 4u8), (9, 3, 4), (8, 9, 5), (9, 9, 5)] {
            grid.set(x, y, Tile::Portal);
            grid.set_owner(x, y, owner);
        }
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            rivals: vec![
                PlacedKeeper {
                    id: 4,
                    name: "Morgana".to_string(),
                    personality: 4,
                    gold: 0,
                    mana: 0,
                    heart_at: (5, 3),
                    creatures: Vec::new(),
                    roster: vec![CreatureKind::Goblin, CreatureKind::Goblin],
                },
                PlacedKeeper {
                    id: 5,
                    name: "Gormagon".to_string(),
                    personality: 5,
                    gold: 0,
                    mana: 0,
                    heart_at: (5, 9),
                    creatures: vec![PlacedCreature {
                        kind: CreatureKind::Troll,
                        level: 1,
                        at: (5, 9),
                        health_percent: 100,
                        gold: 0,
                        trigger: 0,
                    }],
                    roster: Vec::new(),
                },
            ],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(6, 1, Difficulty::Normal, grid, (1, 4), (0, 0), scenario);
        world.configure_imps(0, 100_000);
        world.tick = 300;
        world.step();
        let morgana = world.rivals.iter().find(|rival| rival.id == 4).expect("Morgana");
        assert_eq!(
            morgana.portal_walks.get(&(8, 3)),
            Some(&PortalWalk {
                stamp: 301,
                admitted: 1,
            }),
            "the bare rival walks past `(0 + 25) * 4 * 3` ticks"
        );
        let gormagon = world.rivals.iter().find(|rival| rival.id == 5).expect("Gormagon");
        assert_eq!(
            gormagon.portal_walks.get(&(8, 9)),
            Some(&PortalWalk {
                stamp: 301,
                admitted: 0,
            }),
            "its placed Troll is no admission, and its empty roster draws nothing"
        );
        assert_eq!(
            world
                .creatures
                .iter()
                .filter(|creature| creature.owner == 4 && creature.kind == CreatureKind::Goblin)
                .count(),
            1
        );

        // Gormagon's room stays bare, so its next deadline is 601; Morgana's
        // one admission stretches hers to `301 + (1 + 25) * 4 * 3 = 613`.
        world.tick = 600;
        world.step();
        let gormagon = world.rivals.iter().find(|rival| rival.id == 5).expect("Gormagon");
        assert_eq!(
            gormagon.portal_walks.get(&(8, 9)).map(|walk| walk.stamp),
            Some(601)
        );
        let morgana = world.rivals.iter().find(|rival| rival.id == 4).expect("Morgana");
        assert_eq!(
            morgana.portal_walks.get(&(8, 3)).map(|walk| walk.stamp),
            Some(301)
        );

        world.tick = 612;
        world.step();
        let morgana = world.rivals.iter().find(|rival| rival.id == 4).expect("Morgana");
        assert_eq!(
            morgana.portal_walks.get(&(8, 3)),
            Some(&PortalWalk {
                stamp: 613,
                admitted: 2,
            })
        );
        let gormagon = world.rivals.iter().find(|rival| rival.id == 5).expect("Gormagon");
        assert_eq!(
            gormagon.portal_walks.get(&(8, 9)).map(|walk| walk.admitted),
            Some(0)
        );
    }

    /// A room owned by a killed player does not walk: `0x4d10a0` skips it
    /// when the owner's `+0x132` (`KilledByPlayerId` in the player dump at
    /// `0x4b3d31`) is nonzero.
    #[test]
    fn a_killed_rivals_portal_does_not_walk() {
        let mut grid = Grid::filled(14, 12, Tile::Floor);
        grid.set(1, 4, Tile::Heart);
        grid.set_owner(1, 4, 3);
        for (x, y) in [(8, 3), (9, 3)] {
            grid.set(x, y, Tile::Portal);
            grid.set_owner(x, y, 4);
        }
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            rivals: vec![PlacedKeeper {
                id: 4,
                name: "Morgana".to_string(),
                personality: 4,
                gold: 0,
                mana: 0,
                heart_at: (5, 3),
                creatures: Vec::new(),
                roster: vec![CreatureKind::Goblin],
            }],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(6, 1, Difficulty::Normal, grid, (1, 4), (0, 0), scenario);
        world.configure_imps(0, 100_000);
        world.rivals[0].heart_hp = 0;
        world.tick = 300;
        world.step();
        let morgana = world.rivals.iter().find(|rival| rival.id == 4).expect("Morgana");
        assert!(
            morgana.portal_walks.is_empty(),
            "a killed player's room is skipped before it is stamped"
        );
        assert_eq!(
            world
                .creatures
                .iter()
                .filter(|creature| creature.owner == 4)
                .count(),
            0,
            "the killed rival's portal draws nothing"
        );
    }

    /// One portal supports fifteen creatures and every additional portal adds
    /// five: variables 73 and 177, the two bytes of `0x6dd93c`.
    #[test]
    fn portal_capacity_scales_with_each_portal() {
        let mut world = World::start(5, 0);
        let (x, y) = (world.heart_at.0 + 3, world.heart_at.1);
        world.grid.set(x, y, Tile::ClaimedPortal);
        assert_eq!(world.portal_allowance(), 15);
        world.grid.set(x + 2, y, Tile::ClaimedPortal);
        assert_eq!(world.portal_allowance(), 20);
        world.grid.set(x + 4, y, Tile::ClaimedPortal);
        assert_eq!(world.portal_allowance(), 25);
    }

    /// The draw stops at the allowance and resumes once the army drops, with
    /// no lifetime limit on arrivals.
    #[test]
    fn the_portal_fills_to_its_allowance_and_stops() {
        let mut world = World::start(5, 0);
        let portal = (world.heart_at.0 + 3, world.heart_at.1);
        world.grid.set(portal.0, portal.1, Tile::ClaimedPortal);
        while world
            .creatures
            .iter()
            .filter(|creature| !creature.is_rival(world.keeper_id()))
            .count()
            < world.portal_allowance()
        {
            world.spawn_creature(CreatureKind::Goblin, portal);
        }
        // The room is due at tick 1000 and restamps there even though the
        // allowance turns its draw away; it admits nothing, so its next bare
        // deadline is 1300.
        world.tick = 999;
        world.step();
        assert_eq!(world.portal_arrivals, 0, "a full portal draws nothing");
        assert_eq!(
            world.portal_walks.get(&portal),
            Some(&PortalWalk {
                stamp: 1000,
                admitted: 0,
            })
        );

        world.creatures.clear();
        world.tick = 1298;
        world.step();
        assert_eq!(world.portal_arrivals, 0, "tick 1299 is short of 1300");
        world.tick = 1299;
        world.step();
        assert_eq!(world.portal_arrivals, 1, "space in the army draws again");
    }

    /// A level's `CREATURE_POOL` rows are the portal's roster, consumed in
    /// table order until it runs out.
    #[test]
    fn a_levels_portal_roster_is_consumed_in_order() {
        let mut world = World::start(5, 0);
        world.creatures.clear();
        world.configure_imps(0, 100_000);
        let portal = (world.heart_at.0 + 3, world.heart_at.1);
        world.grid.set(portal.0, portal.1, Tile::ClaimedPortal);
        world.set_portal_roster(vec![CreatureKind::Troll, CreatureKind::Skeleton]);

        world.tick = 300;
        world.step();
        assert_eq!(world.portal_arrivals, 1);
        assert!(world
            .creatures
            .iter()
            .any(|creature| creature.kind == CreatureKind::Troll));

        world.tick = 613;
        world.step();
        assert_eq!(world.portal_arrivals, 2);
        assert!(world
            .creatures
            .iter()
            .any(|creature| creature.kind == CreatureKind::Skeleton));

        world.tick = 1_000;
        world.step();
        assert_eq!(world.portal_arrivals, 2, "an empty roster draws no more");
    }

    /// The roster survives a save; a world without one keeps `None`.
    #[test]
    fn a_save_keeps_the_portal_roster() {
        let mut world = World::start(5, 0);
        world.set_portal_roster(vec![CreatureKind::Mistress, CreatureKind::Vampire]);
        let text = world.save_text();
        let loaded = World::load_text(&text).expect("save loads");
        assert_eq!(
            loaded.portal_roster,
            Some(vec![CreatureKind::Mistress, CreatureKind::Vampire])
        );

        let plain = World::start(5, 0);
        let loaded = World::load_text(&plain.save_text()).expect("save loads");
        assert_eq!(loaded.portal_roster, None);
    }

    /// Loose Gems placed by action 2 survive a save and load.
    #[test]
    fn a_save_keeps_loose_portal_gems() {
        let mut world = World::start(5, 0);
        world.portal_gems.push(PortalGem {
            at: (12, 9),
            owner: 2,
        });
        let text = world.save_text();
        let loaded = World::load_text(&text).expect("save loads");
        assert_eq!(loaded.portal_gems, world.portal_gems);
        assert_eq!(loaded.state_hash(), world.state_hash());
    }

    /// A rival's shipped `CREATURE_POOL` rows feed its portal, independent of
    /// the human Keeper's roster and allowance.
    #[test]
    fn a_rival_draws_its_shipped_roster_through_its_own_portal() {
        let mut grid = Grid::filled(12, 9, Tile::Floor);
        grid.set(1, 4, Tile::Heart);
        grid.set_owner(1, 4, 3);
        for (x, y) in [(8, 4), (9, 4), (8, 5), (9, 5)] {
            grid.set(x, y, Tile::Portal);
            grid.set_owner(x, y, 4);
        }
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            rivals: vec![PlacedKeeper {
                id: 4,
                name: "Gormagon".to_string(),
                personality: 5,
                gold: 2_000,
                mana: 100,
                heart_at: (5, 4),
                creatures: Vec::new(),
                roster: vec![CreatureKind::Goblin],
            }],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(6, 1, Difficulty::Normal, grid, (1, 4), (0, 0), scenario);
        world.configure_imps(0, 100_000);
        world.tick = 300;
        world.step();
        assert_eq!(
            world
                .creatures
                .iter()
                .filter(|creature| creature.owner == 4)
                .count(),
            1,
            "the rival's first pool row emerges on its own shipped walk"
        );
        assert_eq!(world.portal_arrivals, 0, "it is not the human's arrival");
        assert_eq!(world.rivals[0].roster_next, 1);
    }

    /// The plan's room targets follow the army: a Lair tile per creature and
    /// a Hatchery tile per two, with the other rooms at their fixed size.
    #[test]
    fn a_rivals_room_targets_follow_its_army() {
        assert_eq!(rival_room_target(RoomKind::Lair, 4), RIVAL_ROOM_SIZE);
        assert_eq!(rival_room_target(RoomKind::Lair, 12), 12);
        assert_eq!(rival_room_target(RoomKind::Hatchery, 8), RIVAL_ROOM_SIZE);
        assert_eq!(rival_room_target(RoomKind::Hatchery, 20), 10);
        assert_eq!(rival_room_target(RoomKind::Treasury, 20), RIVAL_ROOM_SIZE);
    }

    /// A rival holding more creatures than the fixed room size grows its Lair
    /// to one tile per creature.
    #[test]
    fn a_rivals_lair_grows_with_its_army() {
        let mut grid = Grid::filled(30, 25, Tile::Floor);
        grid.set(15, 12, Tile::Heart);
        grid.set_owner(15, 12, 4);
        let creatures = (0..12)
            .map(|i| PlacedCreature {
                kind: CreatureKind::Goblin,
                level: 1,
                at: (13 + (i % 3) as i32, 12 + (i / 3) as i32),
                health_percent: 100,
                gold: 0,
                trigger: 0,
            })
            .collect();
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            rivals: vec![PlacedKeeper {
                id: 4,
                name: "Gormagon".to_string(),
                personality: 5,
                gold: 100_000,
                mana: 0,
                heart_at: (15, 12),
                creatures,
                roster: Vec::new(),
            }],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(6, 1, Difficulty::Normal, grid, (1, 1), (0, 0), scenario);
        world.set_available_rooms(&[RoomKind::Lair]);
        world.set_rival_availability(4, &[RoomKind::Lair], &[], &[], &[], Vec::new());
        for _ in 0..12 {
            world.tick += RIVAL_BUILD_INTERVAL;
            world.run_rival_builders();
        }
        assert!(
            world.rival_room_tiles(4, RoomKind::Lair).len() >= 12,
            "twelve creatures want twelve Lair tiles"
        );
    }

    /// A rival with a workshop hangs a door on a corridor chokepoint and then
    /// lays a trap near its heart, paying both shipped prices from its purse.
    #[test]
    fn a_rival_defends_a_chokepoint_and_its_heart() {
        let mut grid = Grid::filled(24, 16, Tile::Floor);
        grid.set(2, 8, Tile::Heart);
        grid.set_owner(2, 8, 3);
        grid.set(14, 8, Tile::Heart);
        grid.set_owner(14, 8, 4);
        grid.set(14, 10, Tile::Workshop);
        grid.set_owner(14, 10, 4);
        // A corridor with walls above and below, three tiles from the heart.
        grid.set(17, 7, Tile::Rock);
        grid.set(17, 9, Tile::Rock);
        for x in 12..=20 {
            for y in 6..=11 {
                if grid.get(x, y) == Some(Tile::Floor) {
                    grid.set_owner(x, y, 4);
                }
            }
        }
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            rivals: vec![PlacedKeeper {
                id: 4,
                name: "Gormagon".to_string(),
                personality: 5,
                gold: 100_000,
                mana: 0,
                heart_at: (14, 8),
                creatures: Vec::new(),
                roster: Vec::new(),
            }],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(6, 1, Difficulty::Normal, grid, (2, 8), (0, 0), scenario);
        world.set_available_doors(&[DoorKind::Wooden]);
        world.set_available_traps(&[TrapKind::Spike]);
        world.set_rival_availability(
            4,
            &[],
            &[],
            &[TrapKind::Spike],
            &[DoorKind::Wooden],
            Vec::new(),
        );
        world.tick = RIVAL_BUILD_INTERVAL;
        // At normal difficulty one decision places at most one defence, so
        // the door comes first.
        world.run_rival_defences();
        world.run_rival_defences();

        let door = world
            .doors
            .iter()
            .find(|door| door.owner == 4)
            .expect("a door on the corridor");
        assert_eq!(door.at, (17, 8));
        assert_eq!(door.kind, DoorKind::Wooden);
        assert!(
            world.traps.iter().any(|trap| trap.owner == 4),
            "a trap guards the approach to the heart"
        );
        assert_eq!(
            world.rivals[0].gold,
            100_000 - DoorKind::Wooden.cost() - TrapKind::Spike.cost(),
            "both defences are paid from the rival's own purse"
        );
    }

    /// A rival at the same map position and purse plans differently on each
    /// difficulty: hard strikes first and buys two defences, easy heals and
    /// only hangs doors.
    fn difficulty_rival_world(difficulty: Difficulty) -> World {
        let mut grid = Grid::filled(24, 16, Tile::Floor);
        grid.set(2, 8, Tile::Heart);
        grid.set_owner(2, 8, 3);
        grid.set(14, 8, Tile::Heart);
        grid.set_owner(14, 8, 4);
        grid.set(14, 10, Tile::Workshop);
        grid.set_owner(14, 10, 4);
        grid.set(17, 7, Tile::Rock);
        grid.set(17, 9, Tile::Rock);
        for x in 12..=20 {
            for y in 6..=11 {
                if grid.get(x, y) == Some(Tile::Floor) {
                    grid.set_owner(x, y, 4);
                }
            }
        }
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            rivals: vec![PlacedKeeper {
                id: 4,
                name: "Gormagon".to_string(),
                personality: 5,
                gold: 100_000,
                mana: 0,
                heart_at: (14, 8),
                creatures: Vec::new(),
                roster: Vec::new(),
            }],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(6, 1, difficulty, grid, (2, 8), (0, 0), scenario);
        world.set_available_doors(&[DoorKind::Wooden]);
        world.set_available_traps(&[TrapKind::Spike]);
        world.set_rival_availability(
            4,
            &[],
            &[Spell::Thunderbolt, Spell::Heal, Spell::CreateGold],
            &[TrapKind::Spike],
            &[DoorKind::Wooden],
            Vec::new(),
        );
        world.tick = RIVAL_BUILD_INTERVAL;
        world
    }

    #[test]
    fn rival_plans_follow_the_difficulty() {
        let mut hard = difficulty_rival_world(Difficulty::Hard);
        hard.spawn_owned_creature(CreatureKind::Goblin, (15, 8), 5);
        let wounded = hard.spawn_owned_creature(CreatureKind::Goblin, (13, 8), 4);
        hard.creatures
            .iter_mut()
            .find(|creature| creature.id == wounded)
            .unwrap()
            .hp = 1;

        let mut easy = difficulty_rival_world(Difficulty::Easy);
        easy.spawn_owned_creature(CreatureKind::Goblin, (15, 8), 5);
        let wounded = easy.spawn_owned_creature(CreatureKind::Goblin, (13, 8), 4);
        easy.creatures
            .iter_mut()
            .find(|creature| creature.id == wounded)
            .unwrap()
            .hp = 1;

        assert_eq!(
            hard.rival_spell_choice(4, (14, 8), 500_000),
            Some(Spell::Thunderbolt),
            "a hard rival strikes the enemy in sight before healing"
        );
        assert_eq!(
            easy.rival_spell_choice(4, (14, 8), 500_000),
            Some(Spell::Heal),
            "an easy rival mends its own before answering"
        );

        hard.run_rival_defences();
        assert!(hard.doors.iter().any(|door| door.owner == 4));
        assert!(hard.traps.iter().any(|trap| trap.owner == 4));

        easy.run_rival_defences();
        assert!(easy.doors.iter().any(|door| door.owner == 4));
        assert!(
            !easy.traps.iter().any(|trap| trap.owner == 4),
            "an easy rival only hangs doors"
        );
    }

    /// A rival answers an enemy inside its sight with a spell paid from its own
    /// mana, at the shipped `KeeperSpells.kwd` price.
    #[test]
    fn a_rival_casts_a_spell_from_its_own_mana() {
        let mut grid = Grid::filled(14, 10, Tile::Floor);
        grid.set(2, 5, Tile::Heart);
        grid.set_owner(2, 5, 3);
        grid.set(10, 5, Tile::Heart);
        grid.set_owner(10, 5, 4);
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            rivals: vec![PlacedKeeper {
                id: 4,
                name: "Gormagon".to_string(),
                personality: 5,
                gold: 5_000,
                mana: Spell::Thunderbolt.cost(),
                heart_at: (10, 5),
                creatures: vec![PlacedCreature {
                    kind: CreatureKind::Goblin,
                    level: 1,
                    at: (10, 6),
                    health_percent: 100,
                    gold: 0,
                    trigger: 0,
                }],
                roster: Vec::new(),
            }],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(6, 1, Difficulty::Normal, grid, (2, 5), (0, 0), scenario);
        // A Black Knight has enough hit points to show the exact 200.
        let intruder = world.spawn_creature(CreatureKind::BlackKnight, (9, 5));
        let before = world
            .creatures
            .iter()
            .find(|creature| creature.id == intruder)
            .unwrap()
            .hp;
        world.tick = RIVAL_SPELL_INTERVAL;
        world.run_rival_spells();
        assert_eq!(world.rivals[0].mana, 0, "the rival pays the shipped cost");
        let after = world
            .creatures
            .iter()
            .find(|creature| creature.id == intruder)
            .unwrap()
            .hp;
        assert_eq!(after, before - 200, "Thunderbolt strikes the intruder");
    }

    /// A rival's Heal mends its own wounded creature rather than the human's.
    #[test]
    fn a_rival_heals_its_own_wounded_creature() {
        let mut grid = Grid::filled(12, 9, Tile::Floor);
        grid.set(2, 4, Tile::Heart);
        grid.set_owner(2, 4, 3);
        grid.set(8, 4, Tile::Heart);
        grid.set_owner(8, 4, 4);
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            rivals: vec![PlacedKeeper {
                id: 4,
                name: "Gormagon".to_string(),
                personality: 5,
                gold: 5_000,
                mana: Spell::Heal.cost(),
                heart_at: (8, 4),
                creatures: vec![PlacedCreature {
                    kind: CreatureKind::Goblin,
                    level: 1,
                    at: (8, 5),
                    health_percent: 10,
                    gold: 0,
                    trigger: 0,
                }],
                roster: Vec::new(),
            }],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(6, 1, Difficulty::Normal, grid, (2, 4), (0, 0), scenario);
        let hurt = world
            .creatures
            .iter()
            .find(|creature| creature.owner == 4)
            .unwrap()
            .hp;
        world.tick = RIVAL_SPELL_INTERVAL;
        world.run_rival_spells();
        assert_eq!(world.rivals[0].mana, 0, "Heal costs its shipped 5000");
        let after = world
            .creatures
            .iter()
            .find(|creature| creature.owner == 4)
            .unwrap()
            .clone();
        assert!(after.hp > hurt, "the rival's own creature is mended");
        assert_eq!(after.hp, after.max_hp(), "a full Heal fills the bar");
    }

    /// A rival's Casino pays the port's stand-in yield and its own treasury
    /// pays its army; an empty treasury costs morale until the creature
    /// leaves.
    #[test]
    fn a_rival_earns_port_casino_gold_and_pays_its_own_wages() {
        let mut grid = Grid::filled(12, 9, Tile::Floor);
        grid.set(1, 4, Tile::Heart);
        grid.set_owner(1, 4, 3);
        grid.set(6, 4, Tile::Casino);
        grid.set_owner(6, 4, 4);
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            rivals: vec![PlacedKeeper {
                id: 4,
                name: "Gormagon".to_string(),
                personality: 5,
                gold: 10,
                mana: 100,
                heart_at: (5, 4),
                creatures: vec![PlacedCreature {
                    kind: CreatureKind::Goblin,
                    level: 1,
                    at: (5, 4),
                    health_percent: 100,
                    gold: 0,
                    trigger: 0,
                }],
                roster: Vec::new(),
            }],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(6, 1, Difficulty::Normal, grid, (1, 4), (0, 0), scenario);
        world.tick = 39;
        world.step();
        assert_eq!(world.rivals[0].gold, 11, "the Casino stand-in pays at tick 40");

        // Empty the purse and bill four paydays: the Goblin's morale falls
        // from 100 to zero and it abandons the rival.
        world.rivals[0].gold = 0;
        for _ in 0..4 {
            world.tick = 0;
            world.rival_payday();
        }
        assert!(
            !world
                .creatures
                .iter()
                .any(|creature| creature.owner == 4),
            "an unpaid army leaves"
        );
    }

    /// A rival short of workers receives the same free imp as the human
    /// Keeper, owned by that rival.
    #[test]
    fn a_rival_is_topped_up_with_its_own_worker() {
        let mut grid = Grid::filled(10, 7, Tile::Floor);
        grid.set(1, 3, Tile::Heart);
        grid.set_owner(1, 3, 3);
        grid.set(6, 3, Tile::Heart);
        grid.set_owner(6, 3, 4);
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            rivals: vec![PlacedKeeper {
                id: 4,
                name: "Gormagon".to_string(),
                personality: 5,
                gold: 100,
                mana: 100,
                heart_at: (6, 3),
                creatures: Vec::new(),
                roster: Vec::new(),
            }],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(6, 1, Difficulty::Normal, grid, (1, 3), (0, 0), scenario);
        world.configure_imps(1, 12);
        world.tick = 11;
        world.step();
        assert!(
            world
                .creatures
                .iter()
                .any(|creature| creature.kind == CreatureKind::Imp && creature.owner == 4),
            "the rival's first worker arrives"
        );
    }

    /// A rival's imps mine the seams around their own heart and bank the
    /// gold in the rival's treasury, not the human's.
    #[test]
    fn a_rivals_imp_mines_for_its_own_treasury() {
        let mut grid = Grid::filled(10, 7, Tile::Floor);
        grid.set(1, 3, Tile::Heart);
        grid.set_owner(1, 3, 3);
        grid.set(2, 3, Tile::Heart);
        grid.set_owner(2, 3, 4);
        grid.set(5, 4, Tile::Gold);
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            rivals: vec![PlacedKeeper {
                id: 4,
                name: "Gormagon".to_string(),
                personality: 5,
                gold: 0,
                mana: 100,
                heart_at: (2, 3),
                creatures: vec![PlacedCreature {
                    kind: CreatureKind::Imp,
                    level: 1,
                    at: (4, 4),
                    health_percent: 100,
                    gold: 0,
                    trigger: 0,
                }],
                roster: Vec::new(),
            }],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(6, 1, Difficulty::Normal, grid, (1, 3), (0, 0), scenario);
        world.configure_imps(0, 100_000);
        let human_gold = world.gold;
        for _ in 0..3 {
            world.step();
        }
        assert_eq!(world.rivals[0].gold, GOLD_PER_TILE);
        assert_eq!(world.gold, human_gold, "the human treasury is untouched");
        assert_eq!(world.grid.get(5, 4), Some(Tile::Floor));
        assert_eq!(world.grid.owner(5, 4), 4, "the seam is the rival's ground");
    }

    /// A creature that gives up walks to the portal, leaves through it and
    /// holds the draw for the ten-pass block.
    #[test]
    fn a_departure_walks_to_the_portal_and_blocks_the_draw() {
        let mut world = World::start(5, 0);
        let portal = (world.heart_at.0 + 3, world.heart_at.1);
        world.grid.set(portal.0, portal.1, Tile::ClaimedPortal);
        world.spawn_creature(CreatureKind::Troll, portal);
        let index = world
            .creatures
            .iter()
            .position(|creature| creature.kind == CreatureKind::Troll)
            .expect("the Troll spawned");
        world.creatures[index].job = Job::Leaving;
        world.set_portal_roster(vec![CreatureKind::Skeleton]);

        world.step();
        assert!(
            !world
                .creatures
                .iter()
                .any(|creature| creature.kind == CreatureKind::Troll),
            "the Troll left through the portal"
        );
        assert_eq!(world.portal_block, PORTAL_DEPARTURE_BLOCK);

        // The block still holds the next scheduled draw: park the clock just
        // before the army's own deadline so the ten blocked passes would
        // otherwise cross it.
        let army = world
            .creatures
            .iter()
            .filter(|creature| !creature.is_rival(world.keeper_id()))
            .count() as u64;
        let wait = (army * army + world.portal_walk_base as u64)
            * world.portal_walk_interval as u64
            * TICKS_PER_ENGINE_TURN as u64;
        world.tick = wait - 1;
        world.step();
        assert_eq!(world.portal_arrivals, 0, "a departure holds the draw");
        for _ in 0..PORTAL_DEPARTURE_BLOCK - 1 {
            world.step();
        }
        assert_eq!(world.portal_block, 0, "the block ages out");

        world.step();
        assert_eq!(world.portal_arrivals, 1, "the block expires");
        assert!(world
            .creatures
            .iter()
            .any(|creature| creature.kind == CreatureKind::Skeleton));
    }

    /// A rival Keeper's authored army is hostile, guards its own heart and
    /// falls with it.
    #[test]
    fn a_rival_keeper_holds_its_own_heart() {
        let mut grid = Grid::filled(11, 7, Tile::Floor);
        grid.set(1, 3, Tile::Heart);
        grid.set_owner(1, 3, 3);
        grid.set(9, 3, Tile::Heart);
        grid.set_owner(9, 3, 4);
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            rivals: vec![PlacedKeeper {
                id: 4,
                name: "Gormagon".to_string(),
                personality: 5,
                gold: 2_000,
                mana: 100,
                heart_at: (9, 3),
                creatures: vec![PlacedCreature {
                    kind: CreatureKind::Goblin,
                    level: 1,
                    at: (7, 3),
                    health_percent: 100,
                    gold: 0,
                    trigger: 0,
                }],
                roster: Vec::new(),
            }],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(6, 1, Difficulty::Normal, grid, (1, 3), (0, 0), scenario);
        world.configure_imps(0, 100_000);
        assert_eq!(world.rivals.len(), 1);
        assert_eq!(world.rivals[0].name, "Gormagon");
        assert!(world
            .creatures
            .iter()
            .any(|creature| creature.owner == 4));

        // An imp standing beside the rival's heart strikes it, and the
        // rival's goblin answers the intruder in the same tick.
        let imp = world.spawn_creature(CreatureKind::Imp, (8, 3));
        let full = world
            .creatures
            .iter()
            .find(|creature| creature.id == imp)
            .expect("the imp")
            .hp;
        let before = world.rivals[0].heart_hp;
        assert_eq!(world.rivals[0].killed_by, None, "no word while it stands");
        world.step();
        assert!(
            world.rivals[0].heart_hp < before,
            "the heart takes the blow"
        );
        assert_eq!(
            world.rivals[0].killed_by, None,
            "a hurt heart is not a felled one"
        );
        let after = world
            .creatures
            .iter()
            .find(|creature| creature.id == imp)
            .expect("the imp")
            .hp;
        assert!(after < full, "the guard fights the intruder");
    }

    /// Two rival Keepers are enemies by default; a scripted alliance stands
    /// their creatures down. Realm 11 uses players 4–7 this way.
    #[test]
    fn rival_keepers_fight_each_other_unless_allied() {
        let mut grid = Grid::filled(13, 5, Tile::Floor);
        grid.set(1, 2, Tile::Heart);
        grid.set_owner(1, 2, 3);
        grid.set(2, 2, Tile::Heart);
        grid.set_owner(2, 2, 4);
        grid.set(10, 2, Tile::Heart);
        grid.set_owner(10, 2, 5);
        let keeper = |id, name: &str, heart_at, goblin_at| PlacedKeeper {
            id,
            name: name.to_string(),
            personality: 4,
            gold: 0,
            mana: 0,
            heart_at,
            creatures: vec![PlacedCreature {
                kind: CreatureKind::Goblin,
                level: 1,
                at: goblin_at,
                health_percent: 100,
                gold: 0,
                trigger: 0,
            }],
            roster: Vec::new(),
        };
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            rivals: vec![
                keeper(4, "Fabian", (2, 2), (5, 2)),
                keeper(5, "Faust", (10, 2), (6, 2)),
            ],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(6, 1, Difficulty::Normal, grid, (1, 2), (0, 0), scenario);
        world.configure_imps(0, 100_000);
        let hp = |world: &World, owner: u8| {
            world
                .creatures
                .iter()
                .find(|creature| creature.owner == owner)
                .expect("the rival's goblin")
                .hp
        };
        let (fabian, faust) = (hp(&world, 4), hp(&world, 5));
        world.step();
        assert!(
            hp(&world, 4) < fabian && hp(&world, 5) < faust,
            "unallied Keepers trade blows"
        );

        world.script_state.alliances.push((4, 5));
        for creature in &mut world.creatures {
            creature.hp = creature.max_hp();
        }
        let (fabian, faust) = (hp(&world, 4), hp(&world, 5));
        world.step();
        assert_eq!(hp(&world, 4), fabian, "allies do not strike each other");
        assert_eq!(hp(&world, 5), faust, "allies do not strike each other");
    }

    /// Wild creatures belong to no Keeper: they draw no wages, are not the
    /// player's to command and fight both sides.
    #[test]
    fn wild_creatures_answer_to_no_keeper() {
        let mut grid = Grid::filled(9, 5, Tile::Floor);
        grid.set(1, 2, Tile::Heart);
        grid.set_owner(1, 2, 3);
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            neutrals: vec![PlacedCreature {
                kind: CreatureKind::Skeleton,
                level: 1,
                at: (6, 2),
                health_percent: 100,
                gold: 0,
                trigger: 0,
            }],
            ..Scenario::default()
        };
        let mut world = World::from_scenario(
            4,
            1,
            Difficulty::Normal,
            grid,
            (1, 2),
            (0, 0),
            scenario,
        );
        world.configure_imps(0, 100_000);
        world
            .creatures
            .retain(|creature| creature.owner == NEUTRAL_PLAYER);
        let wild = world.creatures[0].id;
        assert!(world.creatures[0].is_rival(world.keeper_id()));
        assert_eq!(world.wages_due(), 0, "wild creatures draw no wages");

        // A Keeper creature beside it trades blows with it.
        let troll = world.spawn_creature(CreatureKind::Troll, (5, 2));
        let hp = |world: &World, id| {
            world
                .creatures
                .iter()
                .find(|creature| creature.id == id)
                .map_or(-1, |creature| creature.hp)
        };
        let (wild_before, troll_before) = (hp(&world, wild), hp(&world, troll));
        world.step();
        assert!(
            hp(&world, wild) < wild_before,
            "the Keeper's creature fights the wild one"
        );
        assert!(
            hp(&world, troll) < troll_before,
            "the wild creature fights back"
        );
    }

    /// A rival's creatures go after another rival's heart the way the Keeper's
    /// do, so a war between computer Keepers can end a realm. The mirror of
    /// `razing_the_last_rival_heart_wins_the_realm` for two AI sides.
    #[test]
    fn rival_keepers_can_raze_each_others_hearts() {
        let mut grid = Grid::filled(13, 5, Tile::Floor);
        grid.set(1, 2, Tile::Heart);
        grid.set_owner(1, 2, 3);
        grid.set(5, 2, Tile::Heart);
        grid.set_owner(5, 2, 4);
        grid.set(11, 2, Tile::Heart);
        grid.set_owner(11, 2, 5);
        let keeper = |id, name: &str, heart_at, goblin_at| PlacedKeeper {
            id,
            name: name.to_string(),
            personality: 4,
            gold: 0,
            mana: 0,
            heart_at,
            creatures: vec![PlacedCreature {
                kind: CreatureKind::Goblin,
                level: 1,
                at: goblin_at,
                health_percent: 100,
                gold: 0,
                trigger: 0,
            }],
            roster: Vec::new(),
        };
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            rivals: vec![
                keeper(4, "Fabian", (5, 2), (8, 2)),
                // Faust's goblin stands beside Fabian's heart.
                keeper(5, "Faust", (11, 2), (4, 2)),
            ],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(6, 1, Difficulty::Normal, grid, (1, 2), (0, 0), scenario);
        world.configure_imps(0, 100_000);
        assert!(world.rivals[0].alive(), "both hearts stand");
        world.rivals[0].heart_hp = 1;
        world.step();
        assert!(!world.rivals[0].alive(), "the rival's heart is rubble");
        assert_eq!(
            world.rivals[0].killed_by,
            Some(5),
            "Faust's goblin struck the last blow, so Fabian records player 5"
        );
        assert_eq!(world.rivals[0].heart_hp, 0);
        assert!(
            world
                .log
                .iter()
                .any(|line| line == "Fabian's dungeon heart is destroyed."),
            "the fall is logged: {:?}",
            world.log
        );
        assert_eq!(
            world.outcome, None,
            "one rival's fall is not the Keeper's victory"
        );
    }

    #[test]
    fn razing_the_last_rival_heart_wins_the_realm() {
        let mut grid = Grid::filled(9, 7, Tile::Floor);
        grid.set(1, 3, Tile::Heart);
        grid.set_owner(1, 3, 3);
        grid.set(7, 3, Tile::Heart);
        grid.set_owner(7, 3, 4);
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            rivals: vec![PlacedKeeper {
                id: 4,
                name: "Belial".to_string(),
                personality: 4,
                gold: 0,
                mana: 0,
                heart_at: (7, 3),
                creatures: vec![PlacedCreature {
                    kind: CreatureKind::Goblin,
                    level: 1,
                    at: (5, 3),
                    health_percent: 100,
                    gold: 0,
                    trigger: 0,
                }],
                roster: Vec::new(),
            }],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(6, 1, Difficulty::Normal, grid, (1, 3), (0, 0), scenario)
                .as_skirmish("Rivals");
        world.configure_imps(0, 100_000);
        world.rivals[0].heart_hp = 1;
        world.spawn_creature(CreatureKind::Imp, (6, 3));
        world.step();
        assert!(!world.rivals[0].alive(), "the heart is rubble");
        assert_eq!(world.outcome, Some(Outcome::Victory));
        assert_eq!(
            world.rivals[0].killed_by,
            Some(3),
            "the Keeper's imp struck the last blow, so the felled Keeper records \
             the Keeper (player 3 here) as its killer"
        );
        assert!(
            world.creatures.iter().all(|creature| creature.owner != 4),
            "a fallen Keeper's army dies with its heart"
        );
        let reloaded = World::load_text(&world.save_text()).expect("a readable save");
        assert_eq!(
            reloaded.rivals[0].killed_by,
            Some(3),
            "the killer word survives a save"
        );
    }

    /// The mirror of `a_rival_keeper_holds_its_own_heart`: a rival's creature
    /// standing beside the Keeper's heart strikes it, and the side that fells
    /// it is the word the defeat carries. The original's damage entry
    /// `0x4a98b0` is owner-agnostic and its heart cleanup stamps
    /// `KilledByPlayerId` on whichever player owned the heart.
    #[test]
    fn a_rivals_creature_razes_the_keepers_heart() {
        let mut grid = Grid::filled(11, 7, Tile::Floor);
        grid.set(1, 3, Tile::Heart);
        grid.set_owner(1, 3, 3);
        grid.set(9, 3, Tile::Heart);
        grid.set_owner(9, 3, 4);
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            rivals: vec![PlacedKeeper {
                id: 4,
                name: "Gormagon".to_string(),
                personality: 5,
                gold: 2_000,
                mana: 100,
                heart_at: (9, 3),
                creatures: vec![PlacedCreature {
                    kind: CreatureKind::Goblin,
                    level: 1,
                    at: (2, 3),
                    health_percent: 100,
                    gold: 0,
                    trigger: 0,
                }],
                roster: Vec::new(),
            }],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(6, 1, Difficulty::Normal, grid, (1, 3), (0, 0), scenario);
        world.configure_imps(0, 100_000);
        assert_eq!(world.heart_killed_by, None, "no word while it stands");

        let before = world.heart_hp;
        world.step();
        assert!(world.heart_hp < before, "the goblin strikes the heart");
        assert_eq!(
            world.heart_killed_by, None,
            "a hurt heart is not a felled one"
        );

        // Let the goblin swing again on the next tick with the heart on its
        // last point, so its blow is the one that fells it.
        for creature in world.creatures.iter_mut().filter(|c| c.owner == 4) {
            creature.cooldown = 0;
        }
        world.heart_hp = 1;
        world.step();
        assert_eq!(world.heart_hp, 0, "the heart is rubble");
        assert_eq!(world.outcome, Some(Outcome::Defeat));
        assert_eq!(
            world.heart_killed_by,
            Some(4),
            "the rival's blow was the last, so the Keeper records player 4"
        );
        assert!(
            world
                .log
                .iter()
                .any(|line| line == "Gormagon's creatures break your dungeon heart. Defeat."),
            "the defeat names the side that took the realm: {:?}",
            world.log
        );
    }

    /// Trigger kind 47 is per player: each `Players.kld` chain asks whether
    /// its own player's heart has fallen, so a rival's chain fires when the
    /// rival is razed and stays quiet when the Keeper's heart breaks.
    #[test]
    fn a_player_chain_asks_about_its_own_killed_player() {
        let mut grid = Grid::filled(15, 7, Tile::Floor);
        grid.set(1, 3, Tile::Heart);
        grid.set_owner(1, 3, 3);
        grid.set(7, 3, Tile::Heart);
        grid.set_owner(7, 3, 4);
        grid.set(13, 3, Tile::Heart);
        grid.set_owner(13, 3, 5);
        let keeper = |id, name: &str, heart_at, goblin_at| PlacedKeeper {
            id,
            name: name.to_string(),
            personality: 4,
            gold: 0,
            mana: 0,
            heart_at,
            creatures: vec![PlacedCreature {
                kind: CreatureKind::Goblin,
                level: 1,
                at: goblin_at,
                health_percent: 100,
                gold: 0,
                trigger: 0,
            }],
            roster: Vec::new(),
        };
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            rivals: vec![
                keeper(4, "Fabian", (7, 3), (8, 3)),
                // Faust's goblin stands beside the Keeper's heart.
                keeper(5, "Faust", (13, 3), (2, 3)),
            ],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(6, 1, Difficulty::Normal, grid, (1, 3), (0, 0), scenario);
        world.configure_imps(0, 100_000);

        // Player 3's chain asks "was I killed?", player 4's asks the same of
        // level 18's shape: killed by player 3, the Keeper here.
        let node = |id: u16, tag: u32, kind: u8, child: u16, params: [u8; 8]| {
            script::ScriptNode {
                id,
                next: 0,
                child,
                repeats: 1,
                tag,
                kind,
                params,
            }
        };
        let mut script = script::Script::new();
        script.add(node(10, script::CONDITION, 47, 11, [0; 8]));
        script.add(node(11, script::ACTION, 7, 0, [1, 0x0a, 0, 0, 1, 0, 0, 0]));
        script.add(node(20, script::CONDITION, 47, 21, [3, 0, 0, 0, 0, 0, 0, 0]));
        script.add(node(21, script::ACTION, 7, 0, [2, 0x0a, 0, 0, 1, 0, 0, 0]));
        script.player_triggers = vec![(3, 10), (4, 20)];
        script.finish();
        world.install_script(script);

        // The human's imp fells Fabian's heart; the Keeper's still stands.
        let imp = world.spawn_creature(CreatureKind::Imp, (6, 3));
        world.rivals[0].heart_hp = 1;
        world.step();
        assert!(!world.rivals[0].alive(), "Fabian's heart is rubble");
        assert_eq!(world.rivals[0].killed_by, Some(3));
        // The chains are walked before combat, so the tick after the death is
        // the first one that sees the word.
        world.step();
        assert_eq!(
            world.script_state.flag(2),
            1,
            "Fabian's chain sees its own player killed by the Keeper"
        );
        assert_eq!(
            world.script_state.flag(1),
            0,
            "the Keeper's chain must not fire while its heart stands"
        );
        assert!(world.creatures.iter().any(|creature| creature.id == imp));

        // Each player's word is its own: Fabian's says player 3, so a chain
        // asking for Faust (5) does not match it, and the Keeper has no word
        // at all until its own heart falls.
        let word = |by: u8| node(20, script::CONDITION, 47, 0, [by, 0, 0, 0, 0, 0, 0, 0]);
        let as_player = |id| Some(script::Subject::Player(id));
        assert!(world.script_holds_at(&word(3), None, as_player(4)));
        assert!(!world.script_holds_at(&word(5), None, as_player(4)));
        assert!(!world.script_holds_at(&word(0), None, as_player(3)));
        world.heart_killed_by = Some(5);
        assert!(world.script_holds_at(&word(0), None, as_player(3)));
        assert!(!world.script_holds_at(&word(3), None, as_player(3)));
    }

    #[test]
    fn a_rivals_rooms_do_not_pay_the_player() {
        let grid = Grid::filled(5, 5, Tile::Floor);
        let mut world = World::from_scenario(
            0,
            1,
            Difficulty::Normal,
            grid,
            (2, 2),
            (0, 0),
            Scenario::default(),
        );
        world.grid.set(1, 1, Tile::Treasury);
        world.grid.set_owner(1, 1, 4);
        assert_eq!(world.room_count(RoomKind::Treasury), 0);
        world.grid.set_owner(1, 1, 0);
        assert_eq!(world.room_count(RoomKind::Treasury), 1);
    }

    #[test]
    fn rivals_raise_rooms_from_their_own_treasury() {
        let mut world = open_world();
        world.set_available_rooms(&[RoomKind::Treasury]);
        world.rivals.push(RivalKeeper {
            id: 5,
            name: "Morgana".to_string(),
            personality: 4,
            gold: 5_000,
            mana: 0,
            heart_at: (20, 12),
            heart_hp: 400,
            heart_max: 900,
            killed_by: None,
            roster: Vec::new(),
            roster_next: 0,
            portal_walks: BTreeMap::new(),
            available_rooms: vec![RoomKind::Treasury],
            available_spells: Vec::new(),
            available_traps: Vec::new(),
            available_doors: Vec::new(),
            research_order: Vec::new(),
            research_step: 0,
            research_progress: 0,
        });
        let before = world.rivals[0].gold;
        for _ in 0..RIVAL_BUILD_INTERVAL {
            world.step();
        }
        let tiles = world.rival_room_tiles(5, RoomKind::Treasury);
        assert_eq!(tiles.len(), 1, "one tile per decision");
        assert_eq!(
            before - world.rivals[0].gold,
            RoomKind::Treasury.cost(),
            "the shipped per-tile cost comes out of its own gold"
        );
        assert!(
            world
                .log
                .iter()
                .any(|line| line.contains("raises a treasury")),
            "the raise is logged: {:?}",
            world.log
        );
        for _ in 0..RIVAL_BUILD_INTERVAL {
            world.step();
        }
        let tiles = world.rival_room_tiles(5, RoomKind::Treasury);
        assert_eq!(tiles.len(), 2, "the next decision expands the same room");
        let beside = tiles.iter().any(|at| {
            [(at.0 + 1, at.1), (at.0 - 1, at.1), (at.0, at.1 + 1), (at.0, at.1 - 1)]
                .iter()
                .any(|next| tiles.contains(next))
        });
        assert!(beside, "expansion stays beside the room it grows");
    }

    #[test]
    fn a_rival_casts_only_from_its_own_spell_book() {
        let mut world = open_world();
        // The human Keeper's book holds Thunderbolt, not Heal.
        world.set_available_spells(&[Spell::Thunderbolt]);
        world.rivals.push(RivalKeeper {
            id: 5,
            name: "Morgana".to_string(),
            personality: 4,
            gold: 0,
            mana: 100_000,
            heart_at: (20, 12),
            heart_hp: 400,
            heart_max: 900,
            killed_by: None,
            roster: Vec::new(),
            roster_next: 0,
            portal_walks: BTreeMap::new(),
            available_rooms: Vec::new(),
            available_spells: vec![Spell::Heal],
            available_traps: Vec::new(),
            available_doors: Vec::new(),
            research_order: Vec::new(),
            research_step: 0,
            research_progress: 0,
        });
        world.creatures.clear();
        // A badly hurt creature of its own gives the rival a reason to heal.
        let hurt = world.spawn_owned_creature(CreatureKind::Goblin, (20, 12), 5);
        if let Some(creature) = world.creatures.iter_mut().find(|unit| unit.id == hurt) {
            creature.hp = 1;
        }
        assert_eq!(
            world.rival_spell_choice(5, (20, 12), 100_000),
            Some(Spell::Heal),
            "the rival's own book holds Heal"
        );
        // Taking it away leaves the rival with nothing, even though the human
        // Keeper still has Thunderbolt in that realm.
        world.rivals[0].available_spells.clear();
        assert_eq!(
            world.rival_spell_choice(5, (20, 12), 100_000),
            None,
            "the human Keeper's spell book is not the rival's"
        );
    }

    #[test]
    fn a_rival_library_researches_its_own_spells() {
        let mut world = open_world();
        world.configure_imps(0, 100_000);
        world.creatures.clear();
        world.set_available_spells(&[]);
        let rate = CreatureKind::Warlock.research_rate();
        assert!(rate > 0, "a warlock has a shipped research skill");
        world.rivals.push(RivalKeeper {
            id: 5,
            name: "Morgana".to_string(),
            personality: 4,
            gold: 0,
            mana: 0,
            heart_at: (20, 12),
            heart_hp: 400,
            heart_max: 900,
            killed_by: None,
            roster: Vec::new(),
            roster_next: 0,
            portal_walks: BTreeMap::new(),
            available_rooms: vec![RoomKind::Library],
            available_spells: Vec::new(),
            available_traps: Vec::new(),
            available_doors: Vec::new(),
            research_order: vec![ResearchStep {
                target: ResearchTarget::Spell(Spell::Thunderbolt),
                points: rate,
            }],
            research_step: 0,
            research_progress: 0,
        });
        // One library tile seats one researcher, so the second warlock adds
        // nothing; one second at the shipped rate meets the step.
        world.grid.set(20, 10, Tile::Library);
        world.grid.set_owner(20, 10, 5);
        world.spawn_owned_creature(CreatureKind::Warlock, (20, 10), 5);
        world.spawn_owned_creature(CreatureKind::Warlock, (21, 10), 5);
        for _ in 0..TICKS_PER_SECOND {
            world.step();
        }
        assert!(
            world.rivals[0].spell_available(Spell::Thunderbolt),
            "the library unlocks the step's own spell: jobs {:?}, progress {}, log {:?}",
            world
                .creatures
                .iter()
                .map(|creature| (creature.at, creature.owner, creature.job))
                .collect::<Vec<_>>(),
            world.rivals[0].research_progress,
            world.log
        );
        assert_eq!(world.rivals[0].research_step, 1);
        assert_eq!(
            world.rivals[0].research_progress, 0,
            "the original discards the overflow"
        );
    }

    #[test]
    fn a_rival_researcher_walks_to_its_own_library_seat() {
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        world.rivals.push(RivalKeeper {
            id: 5,
            name: "Morgana".to_string(),
            personality: 4,
            gold: 0,
            mana: 0,
            heart_at: (20, 12),
            heart_hp: 400,
            heart_max: 900,
            killed_by: None,
            roster: Vec::new(),
            roster_next: 0,
            portal_walks: BTreeMap::new(),
            available_rooms: vec![RoomKind::Library],
            available_spells: Vec::new(),
            available_traps: Vec::new(),
            available_doors: Vec::new(),
            research_order: Vec::new(),
            research_step: 0,
            research_progress: 0,
        });
        world.grid.set(20, 6, Tile::Library);
        world.grid.set_owner(20, 6, 5);
        let id = world.spawn_owned_creature(CreatureKind::Warlock, (18, 6), 5);
        let mut seated = false;
        for _ in 0..600 {
            world.step();
            let creature = world.creatures.iter().find(|unit| unit.id == id).unwrap();
            if creature.at == (20, 6) && creature.job == Job::Research {
                seated = true;
                break;
            }
        }
        assert!(seated, "the rival's researcher walks into its own seat");
    }

    #[test]
    fn a_hungry_rival_creature_eats_at_its_own_hatchery() {
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        world.rivals.push(RivalKeeper {
            id: 5,
            name: "Morgana".to_string(),
            personality: 4,
            gold: 0,
            mana: 0,
            heart_at: (20, 12),
            heart_hp: 400,
            heart_max: 900,
            killed_by: None,
            roster: Vec::new(),
            roster_next: 0,
            portal_walks: BTreeMap::new(),
            available_rooms: Vec::new(),
            available_spells: Vec::new(),
            available_traps: Vec::new(),
            available_doors: Vec::new(),
            research_order: Vec::new(),
            research_step: 0,
            research_progress: 0,
        });
        // The human Keeper's hatchery is nearer, but a rival eats only from
        // its own dungeon.
        world.grid.set(17, 6, Tile::Hatchery);
        world.grid.set_owner(17, 6, 1);
        world.grid.set(19, 6, Tile::Hatchery);
        world.grid.set_owner(19, 6, 5);
        let id = world.spawn_owned_creature(CreatureKind::Goblin, (16, 6), 5);
        if let Some(creature) = world.creatures.iter_mut().find(|unit| unit.id == id) {
            creature.hunger = HUNGER_LIMIT;
        }
        let mut fed = false;
        for _ in 0..600 {
            world.step();
            let creature = world.creatures.iter().find(|unit| unit.id == id).unwrap();
            if creature.hunger < HUNGER_LIMIT {
                assert_eq!(creature.at, (19, 6), "it ate in its owner's hatchery");
                fed = true;
                break;
            }
        }
        assert!(fed, "the hungry rival walks to its own hatchery and eats");
    }

    #[test]
    fn a_tired_rival_creature_sleeps_in_its_own_lair() {
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        world.rivals.push(RivalKeeper {
            id: 5,
            name: "Morgana".to_string(),
            personality: 4,
            gold: 0,
            mana: 0,
            heart_at: (20, 12),
            heart_hp: 400,
            heart_max: 900,
            killed_by: None,
            roster: Vec::new(),
            roster_next: 0,
            portal_walks: BTreeMap::new(),
            available_rooms: Vec::new(),
            available_spells: Vec::new(),
            available_traps: Vec::new(),
            available_doors: Vec::new(),
            research_order: Vec::new(),
            research_step: 0,
            research_progress: 0,
        });
        world.grid.set(18, 6, Tile::Lair);
        world.grid.set_owner(18, 6, 5);
        let id = world.spawn_owned_creature(CreatureKind::Goblin, (16, 6), 5);
        if let Some(creature) = world.creatures.iter_mut().find(|unit| unit.id == id) {
            creature.hunger = 0;
            creature.fatigue = FATIGUE_LIMIT;
        }
        let mut rested = false;
        for _ in 0..600 {
            world.step();
            let creature = world.creatures.iter().find(|unit| unit.id == id).unwrap();
            if creature.fatigue < FATIGUE_LIMIT {
                assert_eq!(creature.at, (18, 6), "it slept in its owner's lair");
                rested = true;
                break;
            }
        }
        assert!(rested, "the tired rival walks to its own lair and sleeps");
    }

    #[test]
    fn an_idle_rival_creature_trains_in_its_own_room() {
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        world.rivals.push(RivalKeeper {
            id: 5,
            name: "Morgana".to_string(),
            personality: 4,
            gold: 0,
            mana: 0,
            heart_at: (20, 12),
            heart_hp: 400,
            heart_max: 900,
            killed_by: None,
            roster: Vec::new(),
            roster_next: 0,
            portal_walks: BTreeMap::new(),
            available_rooms: Vec::new(),
            available_spells: Vec::new(),
            available_traps: Vec::new(),
            available_doors: Vec::new(),
            research_order: Vec::new(),
            research_step: 0,
            research_progress: 0,
        });
        world.grid.set(18, 6, Tile::TrainingRoom);
        world.grid.set_owner(18, 6, 5);
        let id = world.spawn_owned_creature(CreatureKind::Goblin, (18, 6), 5);
        let before = world
            .creatures
            .iter()
            .find(|unit| unit.id == id)
            .map(|creature| creature.xp)
            .unwrap_or(0);
        for _ in 0..30 {
            world.step();
        }
        let creature = world.creatures.iter().find(|unit| unit.id == id).unwrap();
        assert_eq!(creature.job, Job::Train, "it takes the training job");
        assert!(creature.xp > before, "the rival's room pays experience");
    }

    #[test]
    fn a_rival_without_a_library_researches_nothing() {
        let mut world = open_world();
        world.configure_imps(0, 100_000);
        world.creatures.clear();
        world.rivals.push(RivalKeeper {
            id: 5,
            name: "Morgana".to_string(),
            personality: 4,
            gold: 0,
            mana: 0,
            heart_at: (20, 12),
            heart_hp: 400,
            heart_max: 900,
            killed_by: None,
            roster: Vec::new(),
            roster_next: 0,
            portal_walks: BTreeMap::new(),
            available_rooms: Vec::new(),
            available_spells: Vec::new(),
            available_traps: Vec::new(),
            available_doors: Vec::new(),
            research_order: vec![ResearchStep {
                target: ResearchTarget::Spell(Spell::Thunderbolt),
                points: 1,
            }],
            research_step: 0,
            research_progress: 0,
        });
        world.spawn_owned_creature(CreatureKind::Warlock, (20, 10), 5);
        for _ in 0..TICKS_PER_SECOND * 2 {
            world.step();
        }
        assert_eq!(
            world.rivals[0].research_progress, 0,
            "no library tile, no research"
        );
        assert!(!world.rivals[0].spell_available(Spell::Thunderbolt));
    }

    /// A flat world with the given object ids placed, for the special tests.
    fn world_with_specials(objects: &[(i32, i32, u8)]) -> World {
        let grid = Grid::filled(20, 10, Tile::Floor);
        let scenario = Scenario {
            specials: objects
                .iter()
                .map(|(x, y, object_id)| PlacedSpecial {
                    at: (*x, *y),
                    object_id: *object_id,
                })
                .collect(),
            ..Scenario::default()
        };
        World::from_scenario(0, 5, Difficulty::Normal, grid, (2, 2), (0, 0), scenario)
    }

    #[test]
    fn creatures_repair_33_health_every_fifth_second_anywhere() {
        // `0x476600` heals `min(missing, 33)` and stamps its gate with the
        // cadence 4, which `0x47682b` then decrements; no room is consulted,
        // so a world with no lair at all still repairs.
        let mut world = world_with_specials(&[]);
        assert_eq!(world.room_count(RoomKind::Lair), 0);
        let id = world.next_id;
        world.next_id += 1;
        let mut goblin = Creature::new(id, CreatureKind::Goblin, (5, 5));
        goblin.curves = world.curves;
        world.creatures.push(goblin);
        // A 40-point gap leaves room for one full 33-point repair.
        let max = world.creatures[0].max_hp();
        world.creatures[0].hp = max - 40;

        let mut repairs = Vec::new();
        for _ in 0..6 * TICKS_PER_SECOND {
            let before = world.creatures[0].hp;
            world.step();
            let after = world.creatures[0].hp;
            if after != before {
                repairs.push(after - before);
            }
        }
        assert_eq!(
            repairs,
            vec![CREATURE_REPAIR_HEALTH],
            "one repair in six seconds, of the shipped 33"
        );

        // The heal is capped by the missing health, never by the variable.
        world.creatures[0].hp = world.creatures[0].max_hp() - 10;
        let mut healed = 0;
        for _ in 0..6 * TICKS_PER_SECOND {
            let before = world.creatures[0].hp;
            world.step();
            if world.creatures[0].hp != before {
                healed = world.creatures[0].hp - before;
            }
        }
        assert_eq!(healed, 10, "a 10-health gap closes completely");
    }

    #[test]
    fn digging_wears_a_wall_down_before_it_opens() {
        let mut world = world_with_specials(&[]);
        world.grid.set(6, 5, Tile::Rock);
        let id = world.next_id;
        world.next_id += 1;
        let mut imp = Creature::new(id, CreatureKind::Imp, (6, 5));
        imp.curves = world.curves;
        world.creatures.push(imp);
        world.dig_orders.clear();
        world.dig_orders.push((6, 5));

        world.step();
        assert_eq!(world.grid.get(6, 5), Some(Tile::Rock));
        let swing = 3 * DIG_WORK_SCALE;
        assert_eq!(world.grid.wall(6, 5), Some(660 - swing));
        // 660 health at `swing` a turn, one turn every eight ticks.
        let turns = 660 / swing as u32;
        for _ in 0..(turns - 1) * CREATURE_MOVE_COOLDOWN {
            world.step();
        }
        assert!(matches!(
            world.grid.get(6, 5),
            Some(Tile::Dirt) | Some(Tile::Floor)
        ));
        assert!(world.dig_orders.is_empty());
    }

    #[test]
    fn make_safe_repairs_the_walls_beside_owned_ground() {
        let mut world = world_with_specials(&[(6, 6, 119)]);
        let keeper = world.keeper_id();
        world.grid.set_owner(5, 5, keeper);
        world.grid.set(5, 6, Tile::Rock);
        world.grid.weaken_wall(5, 6, 600);
        assert_eq!(world.grid.wall(5, 6), Some(60));

        let message = world.use_special_at((6, 6)).unwrap();
        assert!(message.contains("repaired"), "{message}");
        assert_eq!(world.grid.wall(5, 6), Some(660));
    }

    #[test]
    fn destroy_walls_collapses_reinforced_walls_but_not_owned_ones() {
        let mut world = world_with_specials(&[(6, 5, 120)]);
        let keeper = world.keeper_id();
        world.grid.set(10, 5, Tile::Rock);
        world.grid.set_terrain_code(10, 5, 9);
        world.grid.set_wall(10, 5, 900);
        world.grid.set(8, 5, Tile::Rock);
        world.grid.set_terrain_code(8, 5, 9);
        world.grid.set_wall(8, 5, 900);
        world.grid.set_owner(8, 5, keeper);

        let message = world.use_special_at((6, 5)).unwrap();
        assert!(message.contains("collapse"), "{message}");
        assert_eq!(world.grid.get(10, 5), Some(Tile::Rock));
        assert_eq!(world.grid.terrain_code(10, 5), 2);
        assert_eq!(world.grid.terrain_code(8, 5), 9, "your own wall stands");
        assert_eq!(world.grid.wall(8, 5), Some(900));
    }

    #[test]
    fn kill_creatures_slays_a_rival_on_the_object_and_spares_yours() {
        let mut world = world_with_specials(&[(7, 5, 127), (8, 5, 127)]);
        let keeper = world.keeper_id();
        let rival = world.spawn_creature(CreatureKind::Goblin, (7, 5));
        let own = world.spawn_creature(CreatureKind::Goblin, (8, 5));
        world.creatures.iter_mut().for_each(|creature| {
            if creature.id == rival {
                creature.owner = 5;
            } else if creature.id == own {
                creature.owner = keeper;
            }
        });
        assert_ne!(keeper, 5);

        let message = world.use_special_at((7, 5)).unwrap();
        assert!(message.contains("killed"), "{message}");
        assert_eq!(
            world
                .creatures
                .iter()
                .find(|creature| creature.id == rival)
                .map(|creature| creature.hp),
            Some(0)
        );

        let message = world.use_special_at((8, 5)).unwrap();
        assert!(message.contains("spares"), "{message}");
        assert!(world
            .creatures
            .iter()
            .find(|creature| creature.id == own)
            .map(|creature| creature.hp > 0)
            .unwrap_or(false));
    }

    #[test]
    fn wall_health_survives_a_save() {
        let mut world = world_with_specials(&[]);
        world.grid.set(6, 5, Tile::Rock);
        world.grid.weaken_wall(6, 5, 400);
        assert_eq!(world.grid.wall(6, 5), Some(260));
        let loaded = World::load_text(&world.save_text()).unwrap();
        assert_eq!(loaded.grid.wall(6, 5), Some(260));
    }

    #[test]
    fn the_wall_health_table_matches_the_terrain_rows() {
        // `Terrain.kwd` record `+0x1FF`, codes 1 to 38 in file order.
        let expected = [
            1, 660, 660, 1, 1, 660, 100, 660, 900, 10_000, 10_000, 10_000, 10_000,
            10_000, 10_000, 10_000, 2_000, 10_000, 10_000, 10_000, 10_000, 10_000,
            10_000, 10_000, 10_000, 2_000, 1, 100, 100, 1, 2_000, 2_000, 100, 144,
            660, 208, 100, 1,
        ];
        for (index, max) in expected.iter().enumerate() {
            assert_eq!(
                wall_max_for_code(index as u8 + 1),
                *max,
                "terrain code {}",
                index + 1
            );
        }
        assert_eq!(wall_max_for_code(0), 0);
        assert_eq!(wall_max_for_code(39), 0);
    }

    #[test]
    fn movement_uses_the_shipped_walk_speeds() {
        // `Creatures.kwd` +0xEB4 divided by the cadence, the definition's
        // +0x5B4: 12.12 units per engine turn. A tile is 4096 units and a turn
        // is three port ticks, so the Imp's 1884 is 6.5 ticks a tile.
        assert_eq!(CreatureKind::Imp.walk_speed(), 7536 / 4);
        assert_eq!(CreatureKind::BileDemon.walk_speed(), 1638 / 4);
        assert_eq!(CreatureKind::Horny.walk_speed(), 3276 / 4);
        assert_eq!(CreatureKind::Imp.move_cooldown(), 7);
        assert_eq!(CreatureKind::Warlock.move_cooldown(), 20);
        assert_eq!(CreatureKind::BileDemon.move_cooldown(), 30);
        assert_eq!(HeroKind::Knight.move_cooldown(), 24);
        assert_eq!(HeroKind::Firefly.move_cooldown(), 11);
        assert_eq!(HeroKind::Dwarf.move_cooldown(), 13);
        assert_eq!(TICKS_PER_ENGINE_TURN, 3);
        assert_eq!(ticks_per_tile(0), 1, "a still thing still has a clock");
        assert_eq!(ticks_per_tile(TILE_UNITS as u32), TICKS_PER_ENGINE_TURN);
    }

    #[test]
    fn the_creature_spell_rows_match_the_shipped_table() {
        // Id, shipped name and dword at record +0xC8, from
        // `CreatureSpells.kwd` (39 records, stride 266).
        let rows: Vec<(u8, &str, u32)> = [
            CreatureSpell::Fireball,
            CreatureSpell::Firebomb,
            CreatureSpell::Freeze,
            CreatureSpell::Lightning,
            CreatureSpell::GuidedBolt,
            CreatureSpell::HailStorm,
            CreatureSpell::DarkAngelHailStorm,
            CreatureSpell::Arrow,
            CreatureSpell::HealCreature,
            CreatureSpell::SalamanderFireball,
            CreatureSpell::DarkAngelFirebomb,
            CreatureSpell::SalamanderSpit,
            CreatureSpell::Drain,
            CreatureSpell::Disruption,
            CreatureSpell::ReaperFireball,
            CreatureSpell::GasCloud,
            CreatureSpell::GasMissile,
            CreatureSpell::Slow,
        ]
        .iter()
        .map(|spell| (spell.record(), spell.name(), spell.power()))
        .collect();
        assert_eq!(
            rows,
            vec![
                (1, "Warlock Fireball", 300),
                (2, "Warlock Firebomb", 600),
                (3, "Mistress Freeze", 10),
                (4, "Mistress Lightning", 300),
                (7, "Dark Elf Guided Bolt", 300),
                (11, "Mistress Hail Storm", 10),
                (31, "Dark Angel Hail Storm", 12),
                (12, "Dark Elf Arrow", 300),
                (14, "Warlock Heal Creature", 1000),
                (26, "Salamander Fireball", 225),
                (35, "Dark Angel Firebomb", 600),
                (39, "Salamander Spit", 150),
                (10, "Drain", 25),
                (19, "Disruption", 990),
                (38, "Reaper Fireball", 300),
                (5, "Gas Cloud", 60),
                (6, "Gas Missile", 100),
                (8, "Slow", 20),
            ]
        );
        assert!(CreatureSpell::GasCloud.sleeps());
        assert!(CreatureSpell::GasMissile.sleeps());
        assert!(!CreatureSpell::Slow.sleeps());
        assert!(CreatureSpell::Slow.slows());
        assert_eq!(CreatureSpell::GasMissile.damage(), 0, "the gas is an effect");
        // The cast stamps the spell's `+0xC8` power into the shot, so the
        // impact deals that number instead of the `Shots.kwd` row's `+0x98`.
        assert_eq!(CreatureSpell::Fireball.damage(), 300);
        assert_eq!(CreatureSpell::Firebomb.damage(), 600);
        assert_eq!(CreatureSpell::Lightning.damage(), 300);
        assert_eq!(CreatureSpell::Disruption.damage(), 990);
        assert_eq!(CreatureSpell::ReaperFireball.damage(), 300);
        assert_eq!(CreatureSpell::HealCreature.heal_amount(), 1000);
        assert_eq!(CreatureSpell::Fireball.heal_amount(), 0);
        // The freeze handler multiplies the power by the cadence: 10 * 4 turns
        // is ten game seconds.
        assert_eq!(CreatureSpell::Freeze.freeze_ticks(), 10 * TICKS_PER_SECOND);
        assert_eq!(CreatureSpell::Fireball.freeze_ticks(), 0);
        // The trap's shot carries the same 12 as its blast damage, so the trap
        // holds an intruder for twelve seconds.
        assert_eq!(FREEZE_DURATION, TrapKind::Freeze.damage() as u32 * TICKS_PER_SECOND);
        assert_eq!(FREEZE_DURATION, 12 * TICKS_PER_SECOND);
        // Slot 4's speed handler `0x4A4F40` -> `0x485010` uses Slow's power
        // twice: as a percentage of the current speed, clamped up to a quarter
        // of the definition's base speed, and as the timer's length.
        assert_eq!(CreatureSpell::Slow.power(), 20);
        assert_eq!(SLOW_DURATION, 20 * TICKS_PER_SECOND);
        assert_eq!(SLOW_TICKS_PER_STEP, 4);
        // Slot 35 reads Drain's Data1 as a percentage of the caster's
        // health, not as damage.
        assert!(CreatureSpell::Drain.drains());
        assert_eq!(CreatureSpell::Drain.drain_percent(), 25);
        assert_eq!(CreatureSpell::Disruption.drain_percent(), 0);
        assert!(!CreatureSpell::ReaperFireball.drains());
        assert_eq!(
            CreatureKind::Warlock.spell_slots(),
            &[
                SpellSlot { spell: CreatureSpell::Fireball, level: 1, cooldown: 11_345 },
                SpellSlot { spell: CreatureSpell::HealCreature, level: 2, cooldown: 11_345 },
                SpellSlot { spell: CreatureSpell::Firebomb, level: 8, cooldown: 11_345 }
            ]
        );
        assert_eq!(
            CreatureKind::Mistress.spell_slots(),
            &[
                SpellSlot { spell: CreatureSpell::Lightning, level: 4, cooldown: 2_170 },
                SpellSlot { spell: CreatureSpell::Freeze, level: 8, cooldown: 2_170 },
                SpellSlot { spell: CreatureSpell::HailStorm, level: 10, cooldown: 2_170 }
            ],
            "the shipped Mistress slots, including her level gates"
        );
        // Record 35 is `Dark Angel Firebomb`, but the Dark Angel's shipped
        // slots name Disruption, its own record-31 Hail Storm and Skeleton
        // Army instead. Skeleton Army has no modelled effect, so its Hail
        // Storm stays last.
        assert_eq!(
            CreatureKind::DarkAngel.spell_slots(),
            &[
                SpellSlot { spell: CreatureSpell::Disruption, level: 4, cooldown: 4_505 },
                SpellSlot {
                    spell: CreatureSpell::DarkAngelHailStorm,
                    level: 8,
                    cooldown: 4_505
                }
            ]
        );
        // The Vampire's shipped rows are Slow at level 4 and Drain at 8;
        // Raise Dead (10) stays unmodelled.
        assert_eq!(
            CreatureKind::Vampire.spell_slots(),
            &[
                SpellSlot { spell: CreatureSpell::Slow, level: 4, cooldown: 2_990 },
                SpellSlot { spell: CreatureSpell::Drain, level: 8, cooldown: 2_990 }
            ]
        );
        // The Bile Demon's shipped rows are Gas Cloud at level 4 and Gas
        // Missile at 8, both at 2744.
        assert_eq!(
            CreatureKind::BileDemon.spell_slots(),
            &[
                SpellSlot { spell: CreatureSpell::GasCloud, level: 4, cooldown: 2_744 },
                SpellSlot { spell: CreatureSpell::GasMissile, level: 8, cooldown: 2_744 }
            ]
        );
        assert_eq!(
            CreatureKind::Horny.spell_slots(),
            &[SpellSlot { spell: CreatureSpell::ReaperFireball, level: 1, cooldown: 2_539 }]
        );
        assert_eq!(
            CreatureKind::Warlock.spell_slots()[0].cooldown_ticks(),
            34,
            "11345 in 12.12 is 2.77 s, rounded up to 34 ticks"
        );
        assert_eq!(CreatureKind::Mistress.spell_slots()[0].cooldown_ticks(), 7);
    }

    #[test]
    fn heroes_read_their_shipped_spell_rows() {
        let wizard: Vec<(u8, u8, u16)> = HeroKind::Wizard
            .spell_slots()
            .iter()
            .map(|slot| (slot.spell.record(), slot.level, slot.cooldown))
            .collect();
        assert_eq!(
            wizard,
            vec![(25, 1, 11_345), (27, 4, 11_345), (28, 8, 11_345)],
            "Wizard Fireball/Firebomb 1/Firebomb 2"
        );
        let archer: Vec<(u8, u8, u16)> = HeroKind::ElvenArcher
            .spell_slots()
            .iter()
            .map(|slot| (slot.spell.record(), slot.level, slot.cooldown))
            .collect();
        assert_eq!(
            archer,
            vec![(24, 1, 2_867), (30, 4, 2_867), (9, 8, 2_867)],
            "Elf Archer Arrow/Guided Bolt/Grenade"
        );
        assert_eq!(
            HeroKind::Monk
                .spell_slots()
                .iter()
                .map(|slot| (slot.spell.record(), slot.level, slot.cooldown))
                .collect::<Vec<_>>(),
            vec![(32, 1, 3_563)],
            "the Monk's heal; Haste and Armour have no port effect"
        );
        assert_eq!(
            HeroKind::Fairy
                .spell_slots()
                .iter()
                .map(|slot| (slot.spell.record(), slot.level, slot.cooldown))
                .collect::<Vec<_>>(),
            vec![(34, 4, 4_096)],
            "the Fairy's Lightning; Armour and Wind have no port effect"
        );
        assert!(HeroKind::Thief.spell_slots().is_empty());
        assert!(HeroKind::Rogue.spell_slots().is_empty());
    }

    #[test]
    fn shipped_fear_and_threat_values_are_the_records() {
        assert_eq!(CreatureKind::Imp.fear(), 5);
        assert_eq!(CreatureKind::Imp.threat(), 2);
        assert_eq!(CreatureKind::BileDemon.fear(), 300);
        assert_eq!(CreatureKind::BileDemon.threat(), 120);
        assert_eq!(CreatureKind::Skeleton.fear(), 30_000);
        assert_eq!(CreatureKind::Skeleton.threat(), 60);
        assert_eq!(HeroKind::Guard.fear(), 300);
        assert_eq!(HeroKind::Guard.threat(), 120);
        assert_eq!(HeroKind::Firefly.fear(), 19);
        assert_eq!(HeroKind::Firefly.threat(), 8);
    }

    #[test]
    fn a_warlock_casts_its_shipped_fireball() {
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        let warlock = world.spawn_creature(CreatureKind::Warlock, (5, 5));
        world.heroes.push(Hero {
            id: 500,
            kind: HeroKind::Guard,
            level: 1,
            at: (8, 5),
            hp: 1_000,
            max_hp: 1_000,
            boss: false,
            damage: 0,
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
        });
        world.step();
        let caster = world
            .creatures
            .iter()
            .find(|creature| creature.id == warlock)
            .unwrap();
        assert_eq!(
            caster.casting.map(|cast| cast.spell),
            Some(CreatureSpell::Fireball),
            "the warlock issued its Fireball"
        );
        assert_eq!(caster.spell_cooldown, 34, "the slot's cooldown is the wait");
        let before = world.heroes[0].hp;
        assert_eq!(before, 1_000 - caster.damage(), "only the melee so far");
        // Action 16 spawns nothing until that wait has run out (`0x490550`).
        for _ in 0..34 {
            world.step();
        }
        assert!(
            world.heroes[0].hp <= before - 300,
            "the shot lands after the slot's cooldown and deals the spell's 300"
        );
    }

    /// The Bile Demon's shipped Gas Cloud slot is a sleep: `Effects.kwd` row
    /// 66 is `Snorring z's`. The target stops walking for
    /// [`SLEEP_DURATION`] ticks; the duration is port policy.
    #[test]
    fn a_bile_demon_gasses_its_target_to_sleep() {
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        let demon = world.spawn_creature(CreatureKind::BileDemon, (5, 5));
        let level_four = world.curves.total_xp_for(4);
        let index = world
            .creatures
            .iter()
            .position(|creature| creature.id == demon)
            .unwrap();
        world.creatures[index].xp = level_four;
        world.creatures[index].facing = (1, 0);
        world.heroes.push(Hero {
            id: 500,
            kind: HeroKind::Guard,
            level: 1,
            at: (8, 5),
            hp: 400,
            max_hp: 400,
            boss: false,
            damage: 0,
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
        });
        world.step();
        let caster = world
            .creatures
            .iter()
            .find(|creature| creature.id == demon)
            .unwrap();
        assert_eq!(
            caster.casting.map(|cast| cast.spell),
            Some(CreatureSpell::GasCloud),
            "a level-4 Bile Demon's first open slot is the Gas Cloud"
        );
        let wait = CreatureKind::BileDemon.spell_slots()[0].cooldown_ticks();
        for _ in 0..=wait {
            world.step();
        }
        assert!(
            world.heroes[0].sleep > 0,
            "the gas puts the hero to sleep"
        );
        assert_eq!(
            (world.heroes[0].frozen, world.heroes[0].slow),
            (0, 0),
            "sleep is its own status, not a freeze or a slow"
        );
    }

    /// The Vampire's level-4 shipped slot is Slow. The hero keeps its tile
    /// while its move cooldown stops falling: half pace is port policy.
    #[test]
    fn a_vampire_slows_its_target_to_half_pace() {
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        let vampire = world.spawn_creature(CreatureKind::Vampire, (5, 5));
        let level_four = world.curves.total_xp_for(4);
        let index = world
            .creatures
            .iter()
            .position(|creature| creature.id == vampire)
            .unwrap();
        world.creatures[index].xp = level_four;
        world.creatures[index].facing = (1, 0);
        world.heroes.push(Hero {
            id: 501,
            kind: HeroKind::Guard,
            level: 1,
            at: (8, 5),
            hp: 400,
            max_hp: 400,
            boss: false,
            damage: 0,
            bounty: 0,
            cooldown: 0,
            move_cooldown: 10,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        world.step();
        let caster = world
            .creatures
            .iter()
            .find(|creature| creature.id == vampire)
            .unwrap();
        assert_eq!(
            caster.casting.map(|cast| cast.spell),
            Some(CreatureSpell::Slow),
            "a level-4 Vampire's first open slot is Slow"
        );
        let wait = CreatureKind::Vampire.spell_slots()[0].cooldown_ticks();
        for _ in 0..=wait {
            world.step();
        }
        assert!(world.heroes[0].slow > 0, "the hero is slowed");
        let cooldown = world.heroes[0].move_cooldown;
        world.step();
        assert!(
            world.heroes[0].move_cooldown >= cooldown,
            "a slowed hero's cooldown does not fall"
        );
    }

    /// The engine's spell picker keeps every thing not on the caster's side,
    /// not only heroes (`0x509080`), so a Warlock in a skirmish casts at a
    /// rival Keeper's creature when it is the better target.
    #[test]
    fn a_creature_spell_can_strike_an_enemy_keeper_creature() {
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        let warlock = world.spawn_creature(CreatureKind::Warlock, (5, 5));
        let victim = world.spawn_creature(CreatureKind::Goblin, (8, 5));
        let index = world
            .creatures
            .iter()
            .position(|creature| creature.id == victim)
            .unwrap();
        world.creatures[index].owner = 5;
        let caster_index = world
            .creatures
            .iter()
            .position(|creature| creature.id == warlock)
            .unwrap();
        // The caster has come round to face the rival's creature.
        world.creatures[caster_index].facing = (1, 0);
        world.step();
        let caster = world
            .creatures
            .iter()
            .find(|creature| creature.id == warlock)
            .unwrap();
        assert_eq!(
            caster.casting.map(|cast| cast.target),
            Some(CastTarget::EnemyCreature(victim)),
            "the rival's creature is the hostile target"
        );
        let before = world
            .creatures
            .iter()
            .find(|creature| creature.id == victim)
            .unwrap()
            .hp;
        for _ in 0..34 {
            world.step();
        }
        let after = world
            .creatures
            .iter()
            .find(|creature| creature.id == victim)
            .map(|creature| creature.hp)
            .unwrap_or(0);
        assert!(
            after <= before - 50,
            "the fireball takes 50 from the enemy creature, {after} of {before} left"
        );
    }

    /// A rival Keeper's creature runs the same clock as the human Keeper's,
    /// once per tick. `run_rivals` used to carry a second copy of the clock,
    /// so after the shared one was hoisted both timers ran at double speed.
    #[test]
    fn a_rival_creature_ticks_its_clock_once_per_step() {
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        let goblin = world.spawn_creature(CreatureKind::Goblin, (5, 5));
        let index = world
            .creatures
            .iter()
            .position(|creature| creature.id == goblin)
            .unwrap();
        world.creatures[index].owner = 5;
        world.creatures[index].frozen = 10;
        world.creatures[index].cooldown = 10;
        world.creatures[index].move_cooldown = 10;
        world.step();
        let thawing = world
            .creatures
            .iter()
            .find(|creature| creature.id == goblin)
            .unwrap();
        assert_eq!(thawing.frozen, 9, "one freeze tick per step, not two");
        assert_eq!(thawing.cooldown, 9, "one attack tick per step, not two");
        assert_eq!(thawing.move_cooldown, 9, "one move tick per step, not two");
        for _ in 0..9 {
            world.step();
        }
        let thawed = world
            .creatures
            .iter()
            .find(|creature| creature.id == goblin)
            .unwrap();
        assert_eq!(thawed.frozen, 0, "the freeze timer runs down");
        assert_eq!(thawed.cooldown, 0, "the attack timer runs down");
        assert_eq!(thawed.move_cooldown, 0, "the move timer runs down");
    }

    /// A rival Keeper's caster uses its shipped spell rows and picker on the
    /// enemy it can see, the same way the human Keeper's creatures do. This is
    /// the port's field AI choosing to face an intruder; the spell, its cost
    /// and its cooldown come from the shipped tables.
    #[test]
    fn a_rival_caster_issues_its_shipped_spell_at_an_enemy_creature() {
        let mut grid = Grid::filled(13, 5, Tile::Floor);
        grid.set(1, 2, Tile::Heart);
        grid.set_owner(1, 2, 3);
        grid.set(1, 3, Tile::Heart);
        grid.set_owner(1, 3, 4);
        grid.set(12, 4, Tile::Heart);
        grid.set_owner(12, 4, 5);
        let keeper = |id, name: &str, heart_at, kind, at| PlacedKeeper {
            id,
            name: name.to_string(),
            personality: 4,
            gold: 0,
            mana: 0,
            heart_at,
            creatures: vec![PlacedCreature {
                kind,
                level: 1,
                at,
                health_percent: 100,
                gold: 0,
                trigger: 0,
            }],
            roster: Vec::new(),
        };
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            rivals: vec![
                keeper(4, "Fabian", (1, 3), CreatureKind::Warlock, (4, 2)),
                keeper(5, "Faust", (12, 4), CreatureKind::Goblin, (10, 2)),
            ],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(6, 1, Difficulty::Normal, grid, (1, 2), (0, 0), scenario);
        world.configure_imps(0, 100_000);
        let warlock = world
            .creatures
            .iter()
            .find(|creature| creature.owner == 4)
            .unwrap()
            .id;
        let goblin = world
            .creatures
            .iter()
            .find(|creature| creature.owner == 5)
            .unwrap()
            .id;
        world.step();
        let caster = world
            .creatures
            .iter()
            .find(|creature| creature.id == warlock)
            .unwrap();
        assert_eq!(
            caster.casting.map(|cast| cast.target),
            Some(CastTarget::EnemyCreature(goblin)),
            "the rival warlock aims its shipped spell at the enemy creature"
        );
    }

    /// Out of combat a rival caster still runs its rows, so a wounded ally in
    /// its cone draws the shipped Heal instead of the creature idling.
    #[test]
    fn a_rival_caster_heals_a_wounded_ally_out_of_combat() {
        let mut grid = Grid::filled(13, 5, Tile::Floor);
        grid.set(1, 2, Tile::Heart);
        grid.set_owner(1, 2, 3);
        grid.set(12, 4, Tile::Heart);
        grid.set_owner(12, 4, 4);
        let roster = |kind, level, at, health_percent| PlacedCreature {
            kind,
            level,
            at,
            health_percent,
            gold: 0,
            trigger: 0,
        };
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            rivals: vec![PlacedKeeper {
                id: 4,
                name: "Fabian".to_string(),
                personality: 4,
                gold: 0,
                mana: 0,
                heart_at: (12, 4),
                creatures: vec![
                    roster(CreatureKind::Warlock, 2, (4, 2), 100),
                    roster(CreatureKind::Goblin, 1, (7, 2), 50),
                ],
                roster: Vec::new(),
            }],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(6, 1, Difficulty::Normal, grid, (1, 2), (0, 0), scenario);
        world.configure_imps(0, 100_000);
        let warlock = world
            .creatures
            .iter()
            .find(|creature| creature.kind == CreatureKind::Warlock)
            .unwrap()
            .id;
        let goblin = world
            .creatures
            .iter()
            .find(|creature| creature.kind == CreatureKind::Goblin)
            .unwrap()
            .id;
        let index = world
            .creatures
            .iter()
            .position(|creature| creature.id == warlock)
            .unwrap();
        world.creatures[index].facing = (1, 0);
        world.step();
        let caster = world
            .creatures
            .iter()
            .find(|creature| creature.id == warlock)
            .unwrap();
        assert_eq!(
            caster.casting.map(|cast| cast.target),
            Some(CastTarget::Creature(goblin)),
            "the wounded ally in front of the rival draws its Heal"
        );
    }

    /// A long skirmish between the Keeper's army and a rival's exercises the
    /// shared creature clock, the rival's shipped spells and the combat loops
    /// for hundreds of steps. The unit tests above pin one step each; this one
    /// holds the whole exchange together, so a clock ticked twice, a cooldown
    /// that never runs down or a rival that stops casting cannot pass unnoticed.
    #[test]
    fn a_long_skirmish_keeps_both_armies_fighting() {
        let mut grid = Grid::filled(21, 9, Tile::Floor);
        grid.set(1, 4, Tile::Heart);
        grid.set_owner(1, 4, 3);
        grid.set(19, 4, Tile::Heart);
        grid.set_owner(19, 4, 4);
        let roster = |kind, level, at| PlacedCreature {
            kind,
            level,
            at,
            health_percent: 100,
            gold: 0,
            trigger: 0,
        };
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            rivals: vec![PlacedKeeper {
                id: 4,
                name: "Fabian".to_string(),
                personality: 4,
                gold: 0,
                mana: 0,
                heart_at: (19, 4),
                creatures: vec![
                    roster(CreatureKind::Warlock, 1, (16, 4)),
                    roster(CreatureKind::Goblin, 1, (16, 3)),
                    roster(CreatureKind::Goblin, 1, (16, 5)),
                ],
                roster: Vec::new(),
            }],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(8, 1, Difficulty::Normal, grid, (1, 4), (0, 0), scenario);
        world.configure_imps(0, 100_000);
        world.spawn_creature(CreatureKind::Warlock, (10, 4));
        world.spawn_creature(CreatureKind::Goblin, (10, 3));
        let rival_warlock = world
            .creatures
            .iter()
            .find(|creature| creature.owner == 4 && creature.kind == CreatureKind::Warlock)
            .expect("the rival caster")
            .id;
        let fighting = world
            .creatures
            .iter()
            .filter(|creature| creature.owner == 0 || creature.owner == 4)
            .count();
        let mut rival_cast = false;
        let mut keeper_took_damage = false;
        let mut rival_took_damage = false;
        for _ in 0..1_500 {
            world.step();
            if world
                .creatures
                .iter()
                .find(|creature| creature.id == rival_warlock)
                .and_then(|creature| creature.casting)
                .is_some()
            {
                rival_cast = true;
            }
            for creature in &world.creatures {
                if creature.owner == 4 && creature.hp < creature.max_hp() {
                    rival_took_damage = true;
                }
                if creature.owner != 4 && creature.hp < creature.max_hp() {
                    keeper_took_damage = true;
                }
                assert!(
                    creature.hp <= creature.max_hp(),
                    "a creature healed past its maximum"
                );
            }
        }
        assert!(rival_cast, "the rival caster uses its shipped spell under fire");
        assert!(rival_took_damage, "the Keeper's army hurts the rival's");
        assert!(keeper_took_damage, "the rival's army fights back");
        let survivors = world
            .creatures
            .iter()
            .filter(|creature| creature.owner == 0 || creature.owner == 4)
            .count();
        assert!(
            survivors < fighting || world.rivals[0].heart_hp < world.rivals[0].heart_max,
            "the skirmish reaches a decision: a creature falls or the heart is hit"
        );
    }

    /// An allied Keeper's creature is on the caster's side, so the hostile
    /// picker skips it exactly as it skips the caster's own dungeon.
    #[test]
    fn a_creature_spell_spares_an_allied_keepers_creature() {
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        let warlock = world.spawn_creature(CreatureKind::Warlock, (5, 5));
        let ally = world.spawn_creature(CreatureKind::Goblin, (8, 5));
        let index = world
            .creatures
            .iter()
            .position(|creature| creature.id == ally)
            .unwrap();
        world.creatures[index].owner = 5;
        let caster_index = world
            .creatures
            .iter()
            .position(|creature| creature.id == warlock)
            .unwrap();
        world.creatures[caster_index].facing = (1, 0);
        let keeper = world.keeper_id();
        world.script_state.alliances.push((keeper.min(5), keeper.max(5)));
        world.step();
        let caster = world
            .creatures
            .iter()
            .find(|creature| creature.id == warlock)
            .unwrap();
        assert!(
            caster.casting.is_none(),
            "an ally is not a hostile target"
        );
    }

    #[test]
    fn horny_casts_its_shipped_reaper_fireball() {
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        let horny = world.spawn_creature(CreatureKind::Horny, (5, 5));
        world.heroes.push(Hero {
            id: 502,
            kind: HeroKind::Guard,
            level: 1,
            at: (8, 5),
            hp: 1_000,
            max_hp: 1_000,
            boss: false,
            damage: 0,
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
        });
        world.step();
        let caster = world
            .creatures
            .iter()
            .find(|creature| creature.id == horny)
            .unwrap();
        assert_eq!(
            caster.casting.map(|cast| cast.spell),
            Some(CreatureSpell::ReaperFireball),
            "Horny carries one shipped row, Reaper Fireball, open at level 1"
        );
        assert_eq!(caster.spell_cooldown, 8, "2539 in 12.12 is 8 ticks");
        let before = world.heroes[0].hp;
        for _ in 0..8 {
            world.step();
        }
        assert!(
            world.heroes[0].hp <= before - 300,
            "Reaper Fireball stamps the spell's 300, not the shot row's 50"
        );
    }

    #[test]
    fn a_vampire_drains_half_its_health_out_of_its_target() {
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        let vampire = world.spawn_creature(CreatureKind::Vampire, (5, 5));
        let index = world
            .creatures
            .iter()
            .position(|creature| creature.id == vampire)
            .unwrap();
        // Drain is the Vampire's level-8 row.
        world.creatures[index].xp = XP_PER_LEVEL * 7;
        world.creatures[index].hp = 20;
        assert_eq!(world.creatures[index].level(), 8);
        // Four tiles away, so neither side reaches the other's melee before
        // the shot lands.
        world.heroes.push(Hero {
            id: 503,
            kind: HeroKind::Guard,
            level: 1,
            at: (5, 9),
            hp: 400,
            max_hp: 400,
            boss: false,
            damage: 0,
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
        });
        world.step();
        let caster = world
            .creatures
            .iter()
            .find(|creature| creature.id == vampire)
            .unwrap();
        assert_eq!(
            caster.casting.map(|cast| cast.spell),
            Some(CreatureSpell::Drain),
            "a level-8 Vampire's last passing row is Drain"
        );
        assert_eq!(caster.spell_cooldown, 9, "2990 in 12.12 is 9 ticks");
        let max_hp = caster.max_hp();
        let moved = (max_hp * 25 / 100).min(400);
        let hp_before = caster.hp;
        for _ in 0..9 {
            world.step();
        }
        let caster = world
            .creatures
            .iter()
            .find(|creature| creature.id == vampire)
            .unwrap();
        assert_eq!(
            world.heroes[0].hp,
            400 - moved,
            "Drain moves 25% of the caster's level-scaled health"
        );
        assert_eq!(caster.hp, hp_before + moved, "and it lands on the caster");
    }

    #[test]
    fn combat_links_take_the_first_free_slot() {
        let mut world = world_with_specials(&[]);
        world.link_combat(7, CombatTarget::Hero(11));
        world.link_combat(7, CombatTarget::Hero(11));
        world.link_combat(7, CombatTarget::Creature(3));
        let links = world.combat_links[&7];
        assert_eq!(links[0], Some(CombatTarget::Hero(11)));
        assert_eq!(links[1], Some(CombatTarget::Creature(3)));
        assert_eq!(links[2], None, "a duplicate takes no slot");
        for id in 0..COMBAT_LINK_SLOTS as u32 {
            world.link_combat(8, CombatTarget::Creature(100 + id));
        }
        world.link_combat(8, CombatTarget::Creature(999));
        let full = world.combat_links[&8];
        assert!(full.iter().all(|slot| slot.is_some()));
        assert!(
            !full.contains(&Some(CombatTarget::Creature(999))),
            "a full list drops the new opponent"
        );
    }

    #[test]
    fn a_hurt_warlock_cannot_aim_its_heal_at_itself() {
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        let warlock = world.spawn_creature(CreatureKind::Warlock, (5, 5));
        world.creatures[0].hp = 1;
        // Six tiles keeps the guard out of melee reach: this test is about the
        // picker, and a scratch would finish a one-health caster. Its health is
        // high enough that the level-1 Fireball does not kill it either, since a
        // kill would level the caster up and rescale that one health point.
        world.heroes.push(Hero {
            id: 501,
            kind: HeroKind::Guard,
            level: 1,
            at: (11, 5),
            hp: 1_000,
            max_hp: 1_000,
            boss: false,
            damage: 0,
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
        });
        // Level 1 has only Fireball open, so the last passing row is damage.
        world.step();
        let caster = world
            .creatures
            .iter()
            .find(|creature| creature.id == warlock)
            .unwrap();
        assert_eq!(caster.hp, 1, "Heal opens at level 2");
        assert_eq!(caster.spell_cooldown, 34, "the Fireball slot's own cooldown");

        // At level 2 Heal is the last passing row, but the picker cannot return
        // the caster itself: the direction to its own tile has zero length, so
        // `0x509080` scores it `0x1000` and the cone rejects it. No target means
        // no action (`0x508e0c`), and the slot is not spent.
        let index = world
            .creatures
            .iter()
            .position(|creature| creature.id == warlock)
            .unwrap();
        world.creatures[index].xp = XP_PER_LEVEL;
        world.creatures[index].spell_cooldown = 0;
        assert_eq!(world.creatures[index].level(), 2);
        world.step();
        let caster = world
            .creatures
            .iter()
            .find(|creature| creature.id == warlock)
            .unwrap();
        assert_eq!(caster.hp, 1, "a caster does not mend itself");
        assert!(caster.casting.is_none(), "there is no target in the cone");
        assert_eq!(
            caster.spell_cooldown, 0,
            "a picker with no answer starts no action, so no cooldown"
        );
    }

    fn test_hero(id: u32, at: (i32, i32), hp: i32) -> Hero {
        Hero {
            id,
            kind: HeroKind::Guard,
            level: 1,
            at,
            hp,
            max_hp: hp,
            boss: false,
            damage: 0,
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
        }
    }

    fn spell_hero(kind: HeroKind, at: (i32, i32), hp: i32, max_hp: i32) -> Hero {
        Hero {
            id: 900,
            kind,
            level: 1,
            at,
            hp,
            max_hp,
            boss: false,
            damage: kind.damage(),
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
        }
    }

    fn spell_target(world: &mut World, at: (i32, i32), hp: i32) -> usize {
        let id = world.next_id;
        world.next_id += 1;
        let mut target = Creature::new(id, CreatureKind::Imp, at);
        target.curves = world.curves;
        target.hp = hp;
        world.creatures.push(target);
        world.creatures.len() - 1
    }

    #[test]
    fn a_level_one_hero_casts_its_first_shipped_slot_in_place_of_an_attack() {
        let mut world = world_with_specials(&[]);
        world.heroes.clear();
        world.creatures.clear();
        // Wizard Fireball is 300 at the shipped level-1 row, paced 34 ticks.
        world
            .heroes
            .push(spell_hero(HeroKind::Wizard, (5, 5), 150, 150));
        let target = spell_target(&mut world, (7, 5), 500);
        world.step();
        assert_eq!(
            world.creatures[target].hp, 200,
            "the shipped 300 lands instead of the 17-point attack"
        );
        assert_eq!(world.heroes[0].cooldown, 34, "the slot's 11345 is 34 ticks");

        // The Elf's Arrow is 225 at 2867 (eight ticks), but the hero's own
        // attack clock is the floor, so the next cast waits eighteen ticks.
        world.heroes.clear();
        world.creatures.clear();
        world
            .heroes
            .push(spell_hero(HeroKind::ElvenArcher, (5, 5), 100, 100));
        let target = spell_target(&mut world, (7, 5), 500);
        world.step();
        assert_eq!(world.creatures[target].hp, 275);
        assert_eq!(world.heroes[0].cooldown, ATTACK_COOLDOWN);
    }

    #[test]
    fn a_monk_mends_itself_and_a_fairy_does_not_cast_an_unopened_row() {
        let mut world = world_with_specials(&[]);
        world.heroes.clear();
        world.creatures.clear();
        world
            .heroes
            .push(spell_hero(HeroKind::Monk, (5, 5), 100, 250));
        let target = spell_target(&mut world, (7, 5), 500);
        world.step();
        assert_eq!(world.heroes[0].hp, 250, "the shipped 1000 is capped at max");
        assert_eq!(world.creatures[target].hp, 500, "the heal takes the action");
        assert_eq!(world.heroes[0].cooldown, ATTACK_COOLDOWN);

        // The Fairy's only row opens at level 4, so a level-1 fairy keeps
        // its basic 22-point attack.
        world.heroes.clear();
        world.creatures.clear();
        world
            .heroes
            .push(spell_hero(HeroKind::Fairy, (5, 5), 150, 150));
        let target = spell_target(&mut world, (7, 5), 800);
        world.step();
        assert_eq!(world.creatures[target].hp, 778);
        assert_eq!(world.heroes[0].cooldown, ATTACK_COOLDOWN);

        // At level 4 the shipped row opens and the same fairy casts its
        // 600-point Lightning, paced by 4096 (12 ticks) but never faster
        // than the attack clock.
        world.heroes[0].level = 4;
        world.heroes[0].cooldown = 0;
        world.step();
        assert_eq!(world.creatures[target].hp, 178);
        assert_eq!(world.heroes[0].cooldown, ATTACK_COOLDOWN);
    }

    #[test]
    fn a_hero_casts_the_last_shipped_slot_its_level_opens() {
        let mut world = world_with_specials(&[]);
        world.heroes.clear();
        world.creatures.clear();
        // Fireball 300 opens at 1, Firebomb 450 at 4 and 600 at 8; the
        // engine keeps the last row whose minimum level the caster meets.
        let mut wizard = spell_hero(HeroKind::Wizard, (5, 5), 150, 150);
        wizard.level = 4;
        world.heroes.push(wizard);
        let target = spell_target(&mut world, (7, 5), 1000);
        world.step();
        assert_eq!(world.creatures[target].hp, 550, "level 4 picks Firebomb 450");
        world.heroes[0].level = 8;
        world.heroes[0].cooldown = 0;
        world.step();
        assert!(world.creatures.is_empty(), "the 600 row removes the imp");
    }

    #[test]
    fn a_level_two_warlock_mends_the_most_wounded_ally() {
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        let warlock = world.spawn_creature(CreatureKind::Warlock, (5, 5));
        let goblin = world.spawn_creature(CreatureKind::Goblin, (6, 5));
        let index = world
            .creatures
            .iter()
            .position(|creature| creature.id == warlock)
            .unwrap();
        world.creatures[index].xp = XP_PER_LEVEL;
        world.creatures[index].spell_cooldown = 0;
        assert_eq!(world.creatures[index].level(), 2, "Heal opens at level 2");
        let goblin_index = world
            .creatures
            .iter()
            .position(|creature| creature.id == goblin)
            .unwrap();
        let goblin_max = world.creatures[goblin_index].max_hp();
        world.creatures[goblin_index].hp = 1;
        world.heroes.push(test_hero(600, (8, 5), 100));
        world.step();
        assert_eq!(
            world.creatures[goblin_index].hp, 1,
            "the heal lands with the shot, not at issue"
        );
        for _ in 0..34 {
            world.step();
        }
        let healed = world
            .creatures
            .iter()
            .find(|creature| creature.id == goblin)
            .unwrap();
        assert_eq!(healed.hp, goblin_max, "the wounded ally is mended");
        let caster = world
            .creatures
            .iter()
            .find(|creature| creature.id == warlock)
            .unwrap();
        assert_eq!(caster.spell_cooldown, 34, "the Heal slot's cooldown");
    }

    #[test]
    fn a_facing_step_names_the_same_ray_at_every_scale() {
        // Both engine gates are homogeneous in the facing: `0x50a480`
        // compares `cross^2` with `3 * dot^2`, and `0x509080` divides by the
        // normalised length. The port therefore stores the tile step the
        // creature turned to instead of the engine's angle word, and any
        // positive multiple of that step has to read as the same ray.
        let headings = [
            (0, -1),
            (1, -1),
            (1, 0),
            (1, 1),
            (0, 1),
            (-1, 1),
            (-1, 0),
            (-1, -1),
        ];
        for heading in headings {
            for scale in [1, 2, 3, 8, 64] {
                let scaled = (heading.0 * scale, heading.1 * scale);
                for target in [(9, 4), (2, 9), (5, 12), (1, 1)] {
                    assert_eq!(
                        ahead_of_facing((5, 5), heading, target),
                        ahead_of_facing((5, 5), scaled, target),
                        "{heading:?} x{scale} names the same ray"
                    );
                    assert_eq!(
                        facing_score((5, 5), heading, target),
                        facing_score((5, 5), scaled, target),
                        "{heading:?} x{scale} scores the same"
                    );
                }
            }
        }
    }

    #[test]
    fn the_picker_takes_the_thing_straight_ahead() {
        // 12.12: a point dead ahead scores 0, one square to the side scores
        // 0x1000 and one behind 0x2000, both outside the 45 setting's cone.
        assert_eq!(facing_score((5, 5), (1, 0), (13, 5)), 0);
        assert_eq!(facing_score((5, 5), (1, 0), (5, 13)), 0x1000);
        assert_eq!(facing_score((5, 5), (1, 0), (3, 5)), 0x2000);
        // The engine's length keeps four bits past the tile grid, so a diagonal
        // normalises to the rounded unit vector and scores what it should:
        // (5, 4) is (3198, 2559) and scores 898, where a whole-tile length
        // gives 683, and (3, 2) is (3408, 2272) and scores 688.
        assert_eq!(unit_12((1, 0)), Some((4096, 0)));
        assert_eq!(unit_12((5, 4)), Some((3198, 2559)));
        assert_eq!(unit_12((3, 2)), Some((3408, 2272)));
        assert_eq!(facing_score((0, 0), (1, 0), (5, 4)), 898);
        assert_eq!(facing_score((0, 0), (1, 0), (3, 2)), 688);
        assert_eq!(
            pick_along_facing(SPELL_TARGET_CONE, (5, 5), (1, 0), [(1, (13, 5)), (2, (5, 13))]),
            Some(1),
            "the thing in the cone wins over the closer-looking one at 90 degrees"
        );
        assert_eq!(
            pick_along_facing(SPELL_TARGET_CONE, (5, 5), (1, 0), [(2, (5, 13))]),
            None,
            "nothing in the cone means no action at all"
        );
    }

    #[test]
    fn a_placed_creature_faces_the_angle_the_engine_spawns_it_on() {
        // `0x49bf10` seeds `+0xf3` with 0x200 (a quarter turn, east) only when
        // its flag byte is zero; the `Things.kld` spawn path at `0x4ad3e8`
        // passes 1 there, and `0x509080` reads angle 0 as `(sin 0, -cos 0)`.
        let creature = Creature::new(1, CreatureKind::Imp, (3, 3));
        assert_eq!(creature.facing, (0, -1));
    }

    #[test]
    fn a_wider_cone_heals_an_ally_the_shipped_cone_skips() {
        // The caster faces the hero it engages (due east), and the hurt ally
        // sits at (5, 4) from it: inside the engine's 60-degree bearing gate and
        // the 7-tile gate (41 tile-squared), but outside the shipped 45-degree
        // cone's seed of 256, since the picker scores its 12.12 direction 898.
        let build = |cone: i32| {
            let mut world = world_with_specials(&[]);
            world.creatures.clear();
            let warlock = world.spawn_creature(CreatureKind::Warlock, (5, 5));
            let ally = world.spawn_creature(CreatureKind::Goblin, (10, 9));
            let caster = world
                .creatures
                .iter()
                .position(|creature| creature.id == warlock)
                .unwrap();
            world.creatures[caster].xp = XP_PER_LEVEL;
            world.creatures[caster].spell_cooldown = 0;
            let ally_index = world
                .creatures
                .iter()
                .position(|creature| creature.id == ally)
                .unwrap();
            world.creatures[ally_index].hp = 1;
            world.heroes.push(test_hero(601, (9, 5), 100));
            world.configure_spell_cone(cone);
            world.step();
            (world, caster, ally)
        };

        let (narrow, caster, _) = build(SPELL_TARGET_CONE);
        assert!(
            narrow.creatures[caster].casting.is_none(),
            "the shipped cone does not reach an ally off the facing"
        );
        assert_eq!(
            narrow.creatures[caster].spell_cooldown, 0,
            "no cast, no cooldown"
        );

        let (wide, caster, ally) = build(180);
        assert!(
            matches!(
                wide.creatures[caster].casting,
                Some(Cast {
                    target: CastTarget::Creature(id),
                    ..
                }) if id == ally
            ),
            "a 180-degree cone heals the ally"
        );
    }

    #[test]
    fn a_level_can_close_the_spell_cone() {
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        world.spawn_creature(CreatureKind::Warlock, (5, 5));
        world.heroes.push(test_hero(603, (9, 5), 100));
        // Two shipped maps set `GlobalVariables.kwd` record 187 to zero, which
        // makes the picker's seed zero: no score can be smaller, so nothing is
        // ever targeted and no slot is spent.
        world.configure_spell_cone(0);
        world.step();
        assert!(
            world.creatures[0].casting.is_none(),
            "a zero cone refuses every target"
        );
        assert_eq!(world.creatures[0].spell_cooldown, 0, "no cast, no cooldown");
    }

    #[test]
    fn a_caster_aims_along_its_facing_not_at_the_strongest() {
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        world.spawn_creature(CreatureKind::Warlock, (5, 5));
        // Both guards are six tiles away, so neither is in melee reach and the
        // first one fixes the caster's facing: the strong guard sits 45 degrees
        // off it and is never a candidate, however hard it hits.
        world.heroes.push(test_hero(601, (11, 5), 1_000));
        world.heroes.push(test_hero(602, (8, 8), 1_000));
        let melee = world.creatures[0].damage();
        world.step();
        assert_eq!(world.heroes[0].hp, 1_000, "the guard ahead is out of melee");
        assert_eq!(world.heroes[1].hp, 1_000, "the guard to the side is untouched");
        assert!(
            matches!(
                world.creatures[0].casting,
                Some(Cast { target: CastTarget::Hero(601), .. })
            ),
            "the guard in the cone is the one aimed at"
        );
        for _ in 0..34 {
            world.step();
        }
        assert!(
            world.heroes[0].hp <= 700,
            "the guard ahead takes the Fireball's shipped 300"
        );
        // Whatever melee reaches the other guard, the shot never lands on it:
        // the picker only ever named 601.
        assert!(
            world.heroes[1].hp >= 1_000 - melee,
            "the strong guard to the side never draws the shot"
        );
    }

    #[test]
    fn a_heal_takes_the_ally_straight_ahead_of_the_caster() {
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        let warlock = world.spawn_creature(CreatureKind::Warlock, (5, 5));
        let ahead = world.spawn_creature(CreatureKind::BlackKnight, (7, 5));
        let behind = world.spawn_creature(CreatureKind::Goblin, (3, 5));
        let caster = world
            .creatures
            .iter()
            .position(|creature| creature.id == warlock)
            .unwrap();
        world.creatures[caster].xp = XP_PER_LEVEL;
        world.creatures[caster].spell_cooldown = 0;
        assert_eq!(world.creatures[caster].level(), 2, "Heal opens at level 2");
        // Only the ally behind is hurt, so aiming at the one ahead is a choice
        // of facing rather than of wounds. The Black Knight ahead keeps its
        // full health and survives whatever attention the guard pays it.
        let behind_index = world
            .creatures
            .iter()
            .position(|creature| creature.id == behind)
            .unwrap();
        world.creatures[behind_index].hp = 1;
        // An enemy in reach is what puts the caster in a fight, and the fight
        // is what gives the port a facing at all. It sits four tiles away, so
        // the caster melees it and the firing line runs straight down +x.
        world.heroes.push(test_hero(600, (9, 5), 100));
        world.step();
        assert!(
            matches!(
                world.creatures[caster].casting,
                Some(Cast { spell: CreatureSpell::HealCreature, target: CastTarget::Creature(id) })
                    if id == ahead
            ),
            "the picker takes the ally in the cone, not the one behind"
        );
        for _ in 0..34 {
            world.step();
        }
        let behind = world
            .creatures
            .iter()
            .find(|creature| creature.id == behind)
            .unwrap();
        assert_eq!(
            behind.hp, 1,
            "an ally behind the caster is never aimed at"
        );
    }

    /// The creature `Heal Creature` impact mends by the spell's `+0xC8` power,
    /// 1000, and the generic impact clamps at the target's maximum. A level-10
    /// Horny has more than a thousand health, so the difference between "heals
    /// 1000" and "heals to full" shows.
    #[test]
    fn a_creature_heal_restores_its_shipped_thousand() {
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        let warlock = world.spawn_creature(CreatureKind::Warlock, (5, 5));
        let ally = world.spawn_creature(CreatureKind::Horny, (7, 5));
        let caster = world
            .creatures
            .iter()
            .position(|creature| creature.id == warlock)
            .unwrap();
        world.creatures[caster].xp = XP_PER_LEVEL;
        world.creatures[caster].spell_cooldown = 0;
        let ally_index = world
            .creatures
            .iter()
            .position(|creature| creature.id == ally)
            .unwrap();
        // The shipped health row ends at 600 % for level 10, so a Horny has
        // 3,600 there: far more than one heal.
        assert!(world.creatures[ally_index].curves.set(1, 10, 600));
        world.creatures[ally_index].xp = world.creatures[ally_index].curves.total_xp_for(10);
        assert_eq!(world.creatures[ally_index].level(), 10);
        let max_hp = world.creatures[ally_index].max_hp();
        assert!(max_hp > 1_000, "a level-10 Horny outgrows one heal: {max_hp}");
        world.creatures[ally_index].hp = 1;
        world.heroes.push(test_hero(605, (9, 5), 100));
        world.step();
        assert!(
            matches!(
                world.creatures[caster].casting,
                Some(Cast { spell: CreatureSpell::HealCreature, target: CastTarget::Creature(id) })
                    if id == ally
            ),
            "the wounded ally ahead draws the Heal"
        );
        for _ in 0..34 {
            world.step();
        }
        let ally = world
            .creatures
            .iter()
            .find(|creature| creature.id == ally)
            .unwrap();
        assert_eq!(
            ally.hp, 1_001,
            "one heal adds its shipped 1000, not the whole bar"
        );
        assert!(ally.hp < max_hp, "and it stays short of full health");
    }

    #[test]
    fn a_dug_reinforced_wall_collapses_into_rock_first() {
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        world.imp_minimum = 0;
        world.free_imp_interval = u64::MAX;
        // A bare flat map is not a campaign level: no wave may beat the heart
        // down, and no wave count may call the level won, before a wall this
        // size comes apart.
        world.campaign = false;
        world.waves_total = 0;
        world.heroes.clear();
        world.grid.set(5, 5, Tile::Rock);
        world.grid.set_terrain_code(5, 5, 9);
        assert_eq!(world.grid.wall(5, 5), Some(900));
        let id = world.next_id;
        world.next_id += 1;
        let mut imp = Creature::new(id, CreatureKind::Imp, (5, 5));
        imp.curves = world.curves;
        world.creatures.push(imp);
        world.dig_orders.push((5, 5));

        // 900 health at `3 * DIG_WORK_SCALE` a swing, one swing per eight-tick
        // turn, then the facing comes off.
        let swing = 3 * DIG_WORK_SCALE as u32;
        let turns = 900u32.div_ceil(swing);
        let mut ticks = 0;
        while world.grid.terrain_code(5, 5) == 9 && ticks < 4_000 {
            world.step();
            ticks += 1;
        }
        assert_eq!(world.grid.get(5, 5), Some(Tile::Rock));
        assert_eq!(world.grid.terrain_code(5, 5), 2, "the row's collapse is Rock");
        assert_eq!(world.grid.wall(5, 5), Some(660));
        // The imp is already beside the wall, so the first swing lands at once
        // and each later one a movement turn after the last.
        assert!(
            ((turns - 1) * CREATURE_MOVE_COOLDOWN + 1..=turns * CREATURE_MOVE_COOLDOWN)
                .contains(&ticks),
            "900 health at {swing} a swing is {turns} eight-tick turns, took {ticks}"
        );
        assert_eq!(
            world.dig_orders.first().copied(),
            Some((5, 5)),
            "the order is not finished while rock remains"
        );

        // The bare rock's 660 at the same rate is `660 / swing` more turns.
        let mut more = 0;
        while world.grid.get(5, 5) == Some(Tile::Rock) && more < 2_400 {
            world.step();
            more += 1;
        }
        assert_ne!(world.grid.get(5, 5), Some(Tile::Rock));
        assert_eq!(more, 660u32.div_ceil(swing) * CREATURE_MOVE_COOLDOWN);
        assert!(world.dig_orders.is_empty());
    }

    #[test]
    fn a_travelling_imp_wears_a_wall_down_and_counts_the_breach() {
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        world.imp_minimum = 0;
        world.free_imp_interval = u64::MAX;
        // A bare flat map is not a campaign level: no wave may beat the heart
        // down, and no wave count may call the level won, before a wall this
        // size comes apart.
        world.campaign = false;
        world.waves_total = 0;
        world.heroes.clear();
        // The rival owns the dirt behind the wall the imp has to cross, so
        // opening it is a breach.
        world.grid.set(6, 5, Tile::Dirt);
        world.grid.set_owner(6, 5, 5);
        world.grid.set(5, 5, Tile::Rock);
        let id = world.next_id;
        world.next_id += 1;
        let mut imp = Creature::new(id, CreatureKind::Imp, (4, 5));
        imp.curves = world.curves;
        world.creatures.push(imp);

        world.step();
        assert_eq!(
            world.grid.get(5, 5),
            Some(Tile::Rock),
            "one swing does not open a rock wall"
        );
        let swing = 3 * DIG_WORK_SCALE;
        assert_eq!(world.grid.wall(5, 5), Some(660 - swing));
        assert_eq!(world.script_state.walls_breached, 0);

        // A travelling imp swings once per movement turn (eight ticks), so
        // 660 health at `swing` a blow needs `660 / swing` turns.
        let ticks = (660 / swing as u32) * CREATURE_MOVE_COOLDOWN + 8;
        for _ in 0..ticks {
            world.step();
        }
        assert_ne!(world.grid.get(5, 5), Some(Tile::Rock));
        assert_eq!(world.script_state.walls_breached, 1);
    }

    #[test]
    fn a_dig_through_a_wall_beside_a_rival_counts_as_a_breach() {
        // A flat map with no script or portal, so no free worker arrives to
        // fast-tunnel the tile through `burrow_step` while it is under test.
        let mut world = world_with_specials(&[]);
        world.creatures.clear();
        // No free worker may arrive and fast-tunnel the tile under test.
        world.imp_minimum = 0;
        world.free_imp_interval = u64::MAX;
        // A bare flat map is not a campaign level: no wave may beat the heart
        // down, and no wave count may call the level won, before a wall this
        // size comes apart.
        world.campaign = false;
        world.waves_total = 0;
        world.heroes.clear();
        world.grid.set(5, 5, Tile::Floor);
        world.grid.set_owner(5, 5, 5);
        world.grid.set(6, 5, Tile::Rock);
        let id = world.next_id;
        world.next_id += 1;
        let mut imp = Creature::new(id, CreatureKind::Imp, (6, 5));
        imp.curves = world.curves;
        world.creatures.push(imp);
        world.dig_orders.clear();
        world.dig_orders.push((6, 5));

        // Rock ships 660 health and an imp deals 3 a work turn, so the wall
        // opens after 220 turns of eight ticks, not on the first swing.
        for _ in 0..1_800 {
            world.step();
        }
        assert_eq!(
            world.script_state.walls_breached, 1,
            "the human imp broke into the rival's ground"
        );
        let breach = script::ScriptNode {
            id: 1,
            next: 0,
            child: 0,
            repeats: 1,
            tag: script::CONDITION,
            kind: 57,
            params: [5, 0, 0, 0, 1, 0, 0, 0],
        };
        assert!(world.script_holds(&breach), "condition 57 reads the count");
    }

    #[test]
    fn a_thief_that_steals_raises_the_steal_event_on_its_tree() {
        let mut world = open_world();
        let mut script = script::Script::new();
        script.add(script::ScriptNode {
            id: 10,
            next: 0,
            child: 11,
            repeats: 1,
            tag: script::CONDITION,
            kind: 13,
            params: [0; 8],
        });
        script.add(script::ScriptNode {
            id: 11,
            next: 0,
            child: 0,
            repeats: 1,
            tag: script::ACTION,
            kind: 12,
            params: [0; 8],
        });
        script.thing_triggers.insert(10);
        script.finish();
        world.install_script(script);
        let id = world.next_id;
        world.next_id += 1;
        world.heroes.push(Hero {
            id,
            kind: HeroKind::Thief,
            level: 1,
            at: (10, 10),
            hp: 100,
            max_hp: 100,
            boss: false,
            damage: 23,
            bounty: 15,
            cooldown: 0,
            move_cooldown: 0,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        world.hero_trees.insert(id, 10);
        world.gold_piles.push(GoldPile {
            at: (10, 11),
            amount: 250,
        });
        world.step();
        assert!(
            world.script_state.fired.contains_key(&11),
            "the theft runs the thief tree's action: {:?}",
            world.script_state.fired
        );
    }

    #[test]
    fn saves_keep_rival_keepers_and_creature_owners() {
        let mut world = open_world();
        world.rivals.push(RivalKeeper {
            id: 5,
            name: "Morgana".to_string(),
            personality: 4,
            gold: 15_000,
            mana: 100,
            heart_at: (20, 12),
            heart_hp: 400,
            heart_max: 900,
            killed_by: None,
            roster: vec![CreatureKind::Troll, CreatureKind::Skeleton],
            roster_next: 1,
            portal_walks: BTreeMap::new(),
            available_rooms: vec![RoomKind::Lair, RoomKind::Library],
            available_spells: vec![Spell::Heal],
            available_traps: vec![TrapKind::Spike],
            available_doors: vec![DoorKind::Wooden],
            research_order: vec![ResearchStep {
                target: ResearchTarget::Spell(Spell::Thunderbolt),
                points: 1_000,
            }],
            research_step: 0,
            research_progress: 400,
        });
        world.creatures[0].owner = 5;
        let loaded = World::load_text(&world.save_text()).unwrap();
        assert_eq!(loaded.rivals.len(), 1);
        assert_eq!(loaded.rivals[0].name, "Morgana");
        assert_eq!(loaded.rivals[0].heart_hp, 400);
        assert_eq!(
            loaded.rivals[0].roster,
            vec![CreatureKind::Troll, CreatureKind::Skeleton]
        );
        assert_eq!(loaded.rivals[0].roster_next, 1);
        assert_eq!(
            loaded.rivals[0].available_rooms,
            vec![RoomKind::Lair, RoomKind::Library]
        );
        assert_eq!(loaded.rivals[0].available_spells, vec![Spell::Heal]);
        assert_eq!(loaded.rivals[0].available_traps, vec![TrapKind::Spike]);
        assert_eq!(loaded.rivals[0].available_doors, vec![DoorKind::Wooden]);
        assert_eq!(loaded.rivals[0].research_progress, 400);
        assert_eq!(
            loaded.rivals[0].research_target().map(|step| step.target),
            Some(ResearchTarget::Spell(Spell::Thunderbolt))
        );
        assert_eq!(loaded.creatures[0].owner, 5);
        assert_eq!(loaded.state_hash(), world.state_hash());
    }

    #[test]
    fn the_guardian_drops_the_portal_gem() {
        let mut world = World::start(3, 0);
        world.waves_total = 1;
        world.waves_spawned = 0;
        world.heroes.clear();
        // The first wave waits out `FIRST_WAVE_GRACE`, so it lands on the
        // first interval boundary at or after it.
        world.tick = FIRST_WAVE_GRACE.div_ceil(world.wave_interval()) * world.wave_interval() - 1;
        world.step();
        let boss = world
            .heroes
            .iter()
            .position(|hero| hero.boss)
            .expect("the last wave carries the guardian");
        world.heroes[boss].hp = 0;
        world.step();

        assert!(world.boss_slain);
        assert!(world.gem_claimed);
        assert_eq!(world.outcome, Some(Outcome::Victory));
        assert_eq!(world.portal_gems(), 1);
    }

    #[test]
    fn payday_pays_wages_and_unpaid_creatures_leave() {
        let mut world = open_world();
        // Keep the free-imp rule out of a test about payroll.
        world.configure_imps(4, 100_000);
        world.creatures.clear();
        world.gold = 2_000;
        let goblin = world.spawn_creature(CreatureKind::Goblin, world.heart_at);
        world.tick = PAYDAY_INTERVAL - 1;
        world.step();
        assert_eq!(world.gold, 1_500);
        assert!(world
            .creatures
            .iter()
            .any(|creature| creature.id == goblin && creature.morale > STARTING_MORALE));

        world.gold = 0;
        for creature in &mut world.creatures {
            creature.morale = 1;
        }
        world.tick = PAYDAY_INTERVAL * 2 - 1;
        world.step();
        assert!(world.creatures.is_empty(), "unpaid creature should leave");
        assert!(world.log.iter().any(|line| line.contains("gives up")));
    }

    #[test]
    fn a_treat_prepays_the_wages() {
        let mut world = open_world();
        world.configure_imps(4, 100_000);
        world.creatures.clear();
        world.gold = 0;
        let goblin = world.spawn_creature(CreatureKind::Goblin, world.heart_at);
        world.drop_gold(world.heart_at, 700).unwrap();
        let creature = world
            .creatures
            .iter()
            .find(|creature| creature.id == goblin)
            .expect("the goblin");
        assert_eq!(creature.purse, 700, "the creature keeps the treat");
        let morale = creature.morale;

        world.tick = PAYDAY_INTERVAL - 1;
        world.step();
        let creature = world
            .creatures
            .iter()
            .find(|creature| creature.id == goblin)
            .expect("a paid creature stays");
        assert_eq!(creature.purse, 200, "its wage comes out of the treat");
        assert_eq!(
            world.gold, 0,
            "the treasury is not asked for a prepaid wage"
        );
        assert!(creature.morale >= morale, "a treat does not upset it");
    }

    #[test]
    fn an_imp_claims_a_neutral_vault() {
        let mut world = open_world();
        world.configure_imps(0, 100_000);
        world.creatures.clear();
        let keeper = world.keeper_id();
        let vault = world.heart_at;
        world.grid.set(vault.0, vault.1, Tile::ManaVault);
        world.grid.set_owner(vault.0, vault.1, 0);
        let imp = world.spawn_creature(CreatureKind::Imp, vault);
        assert_eq!(world.grid.owner(vault.0, vault.1), 0);
        world.step();
        assert!(
            world.creatures.iter().any(|creature| creature.id == imp),
            "the imp stays"
        );
        assert_eq!(
            world.grid.owner(vault.0, vault.1),
            keeper,
            "standing on a neutral vault claims it"
        );
        assert_eq!(world.grid.get(vault.0, vault.1), Some(Tile::ManaVault));
        assert!(world
            .log
            .iter()
            .any(|line| line.contains("claims a mana vault")));
    }

    /// Water and lava are their own tiles and impassable; the map's authored
    /// bridges are the crossings.
    #[test]
    fn water_and_lava_need_a_bridge() {
        for (code, tile) in [
            (4, Tile::Water),
            (5, Tile::Lava),
            (17, Tile::WoodenBridge),
            (26, Tile::StoneBridge),
            (36, Tile::StoneBridge),
        ] {
            assert_eq!(tile_for(code), tile);
        }
        assert!(!Tile::Water.is_walkable());
        assert!(!Tile::Lava.is_walkable());
        assert!(!Tile::Water.is_walkable_by_hero());
        assert!(!Tile::Lava.is_walkable_by_hero());
        assert!(Tile::Water.is_hazard() && Tile::Lava.is_hazard());
        assert!(Tile::WoodenBridge.is_walkable());
        assert!(Tile::StoneBridge.is_walkable_by_hero());
        assert!(!Tile::WoodenBridge.is_hazard());
        assert_eq!(Tile::Water.terrain_code(), 4);
        assert_eq!(Tile::Lava.terrain_code(), 5);
        for tile in [
            Tile::Water,
            Tile::Lava,
            Tile::WoodenBridge,
            Tile::StoneBridge,
        ] {
            assert_eq!(Tile::from_save_code(tile.save_code()), Some(tile));
        }

        // A river cuts the path until a bridge is laid across it.
        let mut grid = Grid::filled(5, 3, Tile::Floor);
        grid.fill_rect(2, 0, 1, 3, Tile::Water);
        assert!(path_step_for(&grid, &[], 3, (0, 1), (4, 1)).is_none());
        grid.set(2, 1, Tile::WoodenBridge);
        assert_eq!(
            path_step_for(&grid, &[], 3, (0, 1), (4, 1)),
            Some((1, 1)),
            "the bridge carries the path"
        );
    }

    #[test]
    fn the_keeper_builds_bridges_on_water_and_lava() {
        let mut world = World::campaign(1);
        world.gold = 10_000;
        for y in 18..22 {
            for x in 20..24 {
                world.grid.set(x, y, Tile::Water);
            }
        }
        // Ordinary rooms refuse a river.
        assert!(world.build(20, 18, 1, 1, RoomKind::Treasury).is_err());
        // A wooden bridge is 200 gold a tile and remembers the water under it.
        let before = world.gold;
        world.build(20, 18, 2, 2, RoomKind::WoodenBridge).unwrap();
        assert_eq!(world.gold, before - 200 * 4);
        assert_eq!(world.grid.get(20, 18), Some(Tile::WoodenBridge));
        assert_eq!(world.grid.owner(20, 18), world.keeper_id());
        assert_eq!(world.bridge_under.len(), 4);
        assert!(world.build(20, 18, 1, 1, RoomKind::WoodenBridge).is_err());

        // Stone bridges span lava too; wooden ones do not.
        world.grid.set(30, 20, Tile::Lava);
        assert!(world.build(30, 20, 1, 1, RoomKind::WoodenBridge).is_err());
        let before = world.gold;
        world.build(30, 20, 1, 1, RoomKind::StoneBridge).unwrap();
        assert_eq!(world.gold, before - 500);
        assert_eq!(world.grid.get(30, 20), Some(Tile::StoneBridge));

        // Selling a tile restores the hazard and refunds half the price.
        let before = world.gold;
        world.sell(20, 18).unwrap();
        assert_eq!(world.grid.get(20, 18), Some(Tile::Water));
        assert_eq!(world.gold, before + 100);
        let text = world.save_text();
        let loaded = World::load_text(&text).unwrap();
        assert_eq!(loaded.bridge_under, world.bridge_under);
        assert_eq!(loaded.grid.get(30, 20), Some(Tile::StoneBridge));
    }

    #[test]
    fn a_claimed_vault_fills_the_mana_bar() {
        assert_eq!(tile_for(31), Tile::ManaVault);
        assert_eq!(tile_for(32), Tile::ManaVault);
        assert_eq!(Tile::ManaVault.terrain_code(), 32);

        let mut world = open_world();
        world.mana = 0;
        world.set_available_rooms(&[RoomKind::Lair]);
        let keeper = world.keeper_id();
        let (x, y) = world.heart_at;
        let vault = (x + 1, y);
        world.grid.set(vault.0, vault.1, Tile::ManaVault);
        world.grid.set_owner(vault.0, vault.1, keeper);

        let refused = world
            .build(vault.0, vault.1, 1, 1, RoomKind::Lair)
            .expect_err("the manual forbids building on a vault");
        assert!(refused.contains("mana vault"), "{refused}");

        world.tick = TICKS_PER_SECOND as u64 - 1;
        world.step();
        assert!(
            world.mana >= MANA_PER_VAULT_TILE,
            "a claimed vault supplies its shipped 100 mana: {}",
            world.mana
        );

        let loaded = World::load_text(&world.save_text()).expect("a readable save");
        assert_eq!(loaded.grid.get(vault.0, vault.1), Some(Tile::ManaVault));
    }

    #[test]
    fn a_treat_survives_a_save() {
        let mut world = open_world();
        world.creatures.clear();
        let goblin = world.spawn_creature(CreatureKind::Goblin, world.heart_at);
        world.drop_gold(world.heart_at, 700).unwrap();
        let loaded = World::load_text(&world.save_text()).expect("a readable save");
        let creature = loaded
            .creatures
            .iter()
            .find(|creature| creature.id == goblin)
            .expect("the goblin");
        assert_eq!(creature.purse, 700);
    }

    #[test]
    fn free_creatures_do_not_strike_over_wages() {
        let mut world = open_world();
        world.creatures.clear();
        world.gold = 0;
        let imp = world.spawn_creature(CreatureKind::Imp, world.heart_at);
        world.tick = PAYDAY_INTERVAL - 1;
        world.step();
        assert!(world.creatures.iter().any(|creature| creature.id == imp));
        assert_eq!(world.wages_due(), 0);
    }

    #[test]
    fn a_dropped_creature_is_stunned() {
        let mut creature = Creature::new(1, CreatureKind::BileDemon, (3, 3));
        creature.drop_stun();
        assert!(creature.stun >= 30);
        assert_eq!(creature.job, Job::Idle);

        let mut imp = Creature::new(2, CreatureKind::Imp, (4, 3));
        imp.drop_stun();
        assert_eq!(imp.stun, 0);
    }

    fn sacrifice_recipe(items: [SacrificeItem; 3], reward_id: i32) -> SacrificeRecipe {
        SacrificeRecipe {
            items,
            reward: SACRIFICE_REWARD_CREATURE,
            reward_id,
            speech: 0,
        }
    }

    #[test]
    fn the_temple_trades_two_creatures_for_a_recipe_reward() {
        let mut world = open_world();
        world.creatures.clear();
        world.set_sacrifices(&[sacrifice_recipe(
            [
                SacrificeItem::creature(CreatureKind::Vampire),
                SacrificeItem::creature(CreatureKind::Vampire),
                SacrificeItem::default(),
            ],
            3,
        )]);
        let first = world.spawn_creature(CreatureKind::Vampire, (10, 10));
        let second = world.spawn_creature(CreatureKind::Vampire, (11, 10));
        assert_eq!(
            world.offer_temple_sacrifice(first),
            SacrificeOutcome::Waiting { offered: 1 }
        );
        assert_eq!(
            world.offer_temple_sacrifice(second),
            SacrificeOutcome::Granted {
                creature: CreatureKind::BileDemon
            }
        );
        assert!(!world
            .creatures
            .iter()
            .any(|creature| creature.kind == CreatureKind::Vampire));
        assert!(world
            .creatures
            .iter()
            .any(|creature| creature.kind == CreatureKind::BileDemon));
        assert_eq!(world.sacrifices_made, 1);
        assert_eq!(world.temple_offerings(), 0);
    }

    #[test]
    fn a_three_creature_recipe_ignores_the_order() {
        let mut world = open_world();
        world.creatures.clear();
        world.set_sacrifices(&[sacrifice_recipe(
            [
                SacrificeItem::creature(CreatureKind::BileDemon),
                SacrificeItem::creature(CreatureKind::DarkElf),
                SacrificeItem::creature(CreatureKind::Warlock),
            ],
            1,
        )]);
        for (index, kind) in [
            CreatureKind::Warlock,
            CreatureKind::BileDemon,
            CreatureKind::DarkElf,
        ]
        .into_iter()
        .enumerate()
        {
            let id = world.spawn_creature(kind, (10 + index as i32, 10));
            let outcome = world.offer_temple_sacrifice(id);
            if index < 2 {
                assert!(matches!(outcome, SacrificeOutcome::Waiting { .. }));
            } else {
                assert_eq!(
                    outcome,
                    SacrificeOutcome::Granted {
                        creature: CreatureKind::Imp
                    }
                );
            }
        }
        assert_eq!(world.sacrifices_made, 1);
    }

    #[test]
    fn a_combination_no_recipe_can_use_keeps_its_creatures() {
        let mut world = open_world();
        world.creatures.clear();
        world.set_sacrifices(&[sacrifice_recipe(
            [
                SacrificeItem::creature(CreatureKind::Vampire),
                SacrificeItem::creature(CreatureKind::Vampire),
                SacrificeItem::default(),
            ],
            3,
        )]);
        let vampire = world.spawn_creature(CreatureKind::Vampire, (10, 10));
        let goblin = world.spawn_creature(CreatureKind::Goblin, (11, 10));
        assert_eq!(
            world.offer_temple_sacrifice(vampire),
            SacrificeOutcome::Waiting { offered: 1 }
        );
        assert_eq!(
            world.offer_temple_sacrifice(goblin),
            SacrificeOutcome::Refused
        );
        assert_eq!(world.temple_offerings(), 2);
        assert!(world.creatures.iter().any(|c| c.id == vampire));
        assert!(world.creatures.iter().any(|c| c.id == goblin));
    }

    fn object_recipe(items: [SacrificeItem; 3], object: TempleReward) -> SacrificeRecipe {
        SacrificeRecipe {
            items,
            reward: SACRIFICE_REWARD_OBJECT,
            reward_id: i32::from(object.object_id()),
            speech: 0,
        }
    }

    /// A Mana Boost recipe spends its offering and fills the Keeper's mana
    /// bar by the port's policy amount. (The shipped recipe asks for three
    /// Monks, who are heroes the port's hand cannot offer, so this test uses
    /// Keeper creatures to exercise the recovered effect.)
    #[test]
    fn the_temple_pays_a_mana_boost_from_three_imps() {
        let mut world = open_world();
        world.creatures.clear();
        world.mana = 0;
        world.mana_max = 50_000;
        world.set_sacrifices(&[object_recipe(
            [
                SacrificeItem::creature(CreatureKind::Imp),
                SacrificeItem::creature(CreatureKind::Imp),
                SacrificeItem::creature(CreatureKind::Imp),
            ],
            TempleReward::ManaBoost,
        )]);
        let ids: Vec<u32> = (0..3)
            .map(|index| world.spawn_creature(CreatureKind::Imp, (10 + index, 10)))
            .collect();
        for (index, id) in ids.iter().enumerate() {
            let outcome = world.offer_temple_sacrifice(*id);
            if index < 2 {
                assert_eq!(outcome, SacrificeOutcome::Waiting { offered: index + 1 });
            } else {
                assert_eq!(
                    outcome,
                    SacrificeOutcome::GrantedSpecial {
                        object: TempleReward::ManaBoost
                    }
                );
            }
        }
        assert_eq!(world.mana, TEMPLE_MANA_BOOST);
        assert_eq!(world.temple_offerings(), 0, "the recipe consumed the imps");
        assert_eq!(world.sacrifices_made, 1);
    }

    /// A map's placed specials are staged where the author painted them and
    /// their recovered effects run when the Hand uses them.
    #[test]
    fn placed_specials_take_effect_and_leave_the_map() {
        let grid = Grid::filled(20, 10, Tile::Floor);
        let scenario = Scenario {
            starting_gold: Some(0),
            starting_mana: Some(0),
            specials: vec![
                PlacedSpecial {
                    at: (5, 5),
                    object_id: 122,
                },
                PlacedSpecial {
                    at: (6, 5),
                    object_id: 124,
                },
                PlacedSpecial {
                    at: (7, 5),
                    object_id: 117,
                },
            ],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(0, 7, Difficulty::Normal, grid, (2, 2), (0, 0), scenario);
        world.creatures.clear();
        world.mana = 0;
        world.mana_max = 50_000;

        let message = world.use_special_at((5, 5)).unwrap();
        assert!(message.contains("Mana Boost"), "{message}");
        assert_eq!(world.mana, TEMPLE_MANA_BOOST);

        let goblin = world.spawn_creature(CreatureKind::Goblin, (8, 5));
        world.use_special_at((7, 5)).unwrap();
        let goblin = world
            .creatures
            .iter()
            .find(|creature| creature.id == goblin)
            .unwrap();
        assert_eq!(goblin.level(), 2, "Increase Level raises it once");
        assert_eq!(goblin.hp, goblin.max_hp());

        world.use_special_at((6, 5)).unwrap();
        assert_eq!(
            world
                .creatures
                .iter()
                .filter(|creature| creature.kind == CreatureKind::Imp)
                .count() as u32,
            TEMPLE_RECEIVE_IMPS
        );
        assert!(
            world
                .creatures
                .iter()
                .filter(|creature| creature.kind == CreatureKind::Imp)
                .all(|creature| creature.level() == u32::from(TEMPLE_IMP_LEVEL)),
            "the body raises every arrival four times"
        );
        assert!(world.specials.is_empty());
        assert!(world.use_special_at((6, 5)).is_err());

        // The unused object travels in the save.
        world.specials.push(PlacedSpecial {
            at: (9, 5),
            object_id: 125,
        });
        let loaded = World::load_text(&world.save_text()).unwrap();
        assert_eq!(
            loaded.specials,
            vec![PlacedSpecial {
                at: (9, 5),
                object_id: 125
            }]
        );
    }

    /// A placed spell book teaches the shipped `KeeperSpells.kwd` row its
    /// editor field names, is consumed, and travels in the save.
    #[test]
    fn placed_spell_books_teach_their_spell() {
        let grid = Grid::filled(20, 10, Tile::Floor);
        let scenario = Scenario {
            starting_mana: Some(0),
            spellbooks: vec![
                PlacedSpellbook {
                    at: (5, 5),
                    spell_id: Spell::Thunderbolt.kwd_index(),
                },
                PlacedSpellbook {
                    at: (6, 5),
                    spell_id: 2,
                },
            ],
            ..Scenario::default()
        };
        let mut world =
            World::from_scenario(0, 7, Difficulty::Normal, grid, (2, 2), (0, 0), scenario);
        world.set_available_spells(&[]);

        let message = world.use_spellbook_at((5, 5)).unwrap();
        assert!(message.contains("thunderbolt"), "{message}");
        assert!(world.spell_available(Spell::Thunderbolt));
        assert!(world.use_spellbook_at((5, 5)).is_err(), "the book is spent");

        let message = world.use_spellbook_at((6, 5)).unwrap();
        assert!(message.contains("possession"), "record 2 is Possession: {message}");
        assert!(world.spell_available(Spell::Possession));

        world.spellbooks.push(PlacedSpellbook {
            at: (9, 5),
            spell_id: Spell::Heal.kwd_index(),
        });
        let loaded = World::load_text(&world.save_text()).unwrap();
        assert_eq!(
            loaded.spellbooks,
            vec![PlacedSpellbook {
                at: (9, 5),
                spell_id: Spell::Heal.kwd_index()
            }]
        );
    }

    /// Captured heroes fill the recipe slots that name their `Creatures.kwd`
    /// record; a captive waiting on a temple tile is not turned into a
    /// skeleton.
    #[test]
    fn the_temple_accepts_captured_heroes() {
        let mut world = open_world();
        world.creatures.clear();
        world.mana = 0;
        world.mana_max = 50_000;
        world.grid.set(2, 2, Tile::Prison);
        world.grid.set(10, 10, Tile::Temple);
        world.grid.set(11, 10, Tile::Temple);
        let dwarf = SacrificeItem {
            kind: SACRIFICE_CREATURE,
            id: HeroKind::Dwarf.kwd_index(),
        };
        world.set_sacrifices(&[object_recipe(
            [dwarf, dwarf, SacrificeItem::default()],
            TempleReward::ManaBoost,
        )]);
        assert!(world.sacrifices[0].is_playable());
        for at in [(10, 10), (11, 10)] {
            world.prisoners.push(Prisoner {
                kind: HeroKind::Dwarf,
                at,
                progress: 0,
            });
        }
        assert_eq!(world.temple_offerings(), 2);
        world.tick = 120;
        world.run_prisoners();
        assert_eq!(
            world.prisoners.len(),
            2,
            "offerings do not turn into skeletons"
        );
        assert_eq!(
            world.check_temple_sacrifice(),
            SacrificeOutcome::GrantedSpecial {
                object: TempleReward::ManaBoost
            }
        );
        assert!(world.prisoners.is_empty(), "the recipe consumed them");
        assert_eq!(world.mana, TEMPLE_MANA_BOOST);

        // Firefly (12) and Rogue (24) are their own records, so the shipped
        // recipes that name them are payable too.
        let firefly = SacrificeItem {
            kind: SACRIFICE_CREATURE,
            id: HeroKind::Firefly.kwd_index(),
        };
        assert!(object_recipe(
            [firefly, dwarf, SacrificeItem::default()],
            TempleReward::RevealMap
        )
        .is_playable());
        let rogue = SacrificeItem {
            kind: SACRIFICE_CREATURE,
            id: 24,
        };
        assert!(SacrificeRecipe {
            items: [rogue, rogue, SacrificeItem::default()],
            reward: SACRIFICE_REWARD_CREATURE,
            reward_id: i32::from(CreatureKind::Salamander.kwd_index()),
            speech: 0,
        }
        .is_playable());
    }

    /// The shipped Receive Imps recipe spends its offering and brings fresh
    /// imps at the recovered level: one raised four times.
    #[test]
    fn the_temple_receives_imps_from_a_two_imp_recipe() {
        let mut world = open_world();
        world.creatures.clear();
        world.set_sacrifices(&[object_recipe(
            [
                SacrificeItem::creature(CreatureKind::Imp),
                SacrificeItem::creature(CreatureKind::Imp),
                SacrificeItem::default(),
            ],
            TempleReward::ReceiveImps,
        )]);
        let first = world.spawn_creature(CreatureKind::Imp, (10, 10));
        let second = world.spawn_creature(CreatureKind::Imp, (11, 10));
        assert_eq!(
            world.offer_temple_sacrifice(first),
            SacrificeOutcome::Waiting { offered: 1 }
        );
        assert_eq!(
            world.offer_temple_sacrifice(second),
            SacrificeOutcome::GrantedSpecial {
                object: TempleReward::ReceiveImps
            }
        );
        let imps: Vec<&Creature> = world
            .creatures
            .iter()
            .filter(|creature| creature.kind == CreatureKind::Imp)
            .collect();
        assert_eq!(imps.len() as u32, TEMPLE_RECEIVE_IMPS);
        assert!(
            imps.iter()
                .all(|creature| creature.level() == u32::from(TEMPLE_IMP_LEVEL)),
            "every arrival is raised the recovered four times"
        );
        assert!(imps.iter().all(|creature| creature.owner == 0));
        assert_eq!(world.temple_offerings(), 0);
    }

    #[test]
    fn campaign_advances() {
        let mut world = World::campaign(11);
        world.waves_total = 0;
        world.step();
        assert_eq!(world.outcome, Some(Outcome::Victory));
        let next = world.next_level().unwrap();
        assert_eq!(next.level, 1);
        assert_eq!(next.waves_total, 6);
    }

    fn build_one_near_heart(world: &mut World, room: RoomKind) -> bool {
        let mut best: Option<((i32, i32), i32)> = None;
        for y in 0..MAP_HEIGHT {
            for x in 0..MAP_WIDTH {
                if world.grid.get(x, y) != Some(Tile::Floor) {
                    continue;
                }
                let distance = manhattan((x, y), world.heart_at);
                match best {
                    Some((_, known)) if known <= distance => {}
                    _ => best = Some(((x, y), distance)),
                }
            }
        }
        match best {
            Some((at, _)) => world.build(at.0, at.1, 1, 1, room).is_ok(),
            None => false,
        }
    }

    #[test]
    fn every_campaign_level_is_winnable() {
        for level in 0..CAMPAIGN_LEVELS {
            let mut world = World::start(23, level);

            let mut seams = Vec::new();
            for y in 0..MAP_HEIGHT {
                for x in 0..MAP_WIDTH {
                    if matches!(world.grid.get(x, y), Some(Tile::Gold) | Some(Tile::Gems)) {
                        seams.push((x, y));
                    }
                }
            }
            for (x, y) in seams {
                let _ = world.dig(x, y);
            }

            let plan = [
                (RoomKind::Treasury, 10),
                (RoomKind::Hatchery, 4),
                (RoomKind::Lair, 4),
                (RoomKind::Library, 6),
                (RoomKind::GuardRoom, 2),
                (RoomKind::Workshop, 1),
                (RoomKind::Prison, 1),
                // Vampire and Dark Angel are the only kinds with a room
                // requirement, and the harness used to summon both into a
                // dungeon that never built their Graveyard or Temple, so those
                // two summons failed on every pass of every level.
                (RoomKind::Temple, 1),
                (RoomKind::Graveyard, 2),
            ];

            for _ in 0..12_000 {
                if world.outcome.is_some() {
                    break;
                }
                for (room, want) in plan {
                    while world.room_count(room) < want {
                        if !build_one_near_heart(&mut world, room) {
                            break;
                        }
                    }
                }
                // One of each affordable kind per pass, so the mana buys a
                // mixed army instead of being spent on the first kind alone.
                // Imps dig and never fight, so a player keeps a handful of
                // them and buys soldiers with the rest; without this cap the
                // spare mana went into imps - level 13 ended with 124 of them
                // and no fighting creature at all.
                let imps = world
                    .creatures
                    .iter()
                    .filter(|creature| creature.kind == CreatureKind::Imp)
                    .count();
                for kind in [
                    CreatureKind::BlackKnight,
                    CreatureKind::DarkAngel,
                    CreatureKind::Mistress,
                    CreatureKind::Salamander,
                    CreatureKind::Vampire,
                    CreatureKind::Troll,
                    CreatureKind::Warlock,
                    CreatureKind::Goblin,
                    CreatureKind::Skeleton,
                ] {
                    let _ = world.summon(kind);
                }
                if imps < 12 {
                    let _ = world.summon(CreatureKind::Imp);
                }
                // Aimed Keeper spells need the hero's tile; a plain `cast`
                // finds no target and the harness was spending nothing.
                if let Some(at) = world.heroes.first().map(|hero| hero.at) {
                    while world.cast_at(Spell::Thunderbolt, at).is_ok() {}
                    while world.cast_at(Spell::Inferno, at).is_ok() {}
                    if world.heroes.len() > 8 {
                        while world.cast_at(Spell::Turncoat, at).is_ok() {}
                    }
                }
                // A player sends the whole army at the intruders; the harness
                // used to let every creature choose on its own.
                let army: Vec<u32> = world
                    .creatures
                    .iter()
                    .filter(|creature| !creature.is_rival(world.keeper_id()))
                    .map(|creature| creature.id)
                    .collect();
                for id in army {
                    let _ = world.creature_attack(id);
                }
                // Heal names one creature, like the original: mend the
                // worst-wounded one each pass.
                let keeper = world.keeper_id();
                if let Some(at) = world
                    .creatures
                    .iter()
                    .filter(|creature| !creature.is_rival(keeper) && creature.hp < creature.max_hp())
                    .min_by_key(|creature| creature.hp * 100 / creature.max_hp().max(1))
                    .map(|creature| creature.at)
                {
                    let _ = world.cast_at(Spell::Heal, at);
                }
                while world.cast(Spell::Tremor).is_ok() {}
                while world.cast(Spell::CreateGold).is_ok() {}
                // A caster now releases its shot on its slot's clock - up to
                // 34 ticks from issue - so a blank 20-tick pass re-targets the
                // army after the shot has already left. Ten ticks is the
                // cadence a player who keeps clicking actually keeps to.
                for _ in 0..10 {
                    world.step();
                }
            }

                        let combat = world
                .creatures
                .iter()
                .filter(|c| c.kind != CreatureKind::Imp)
                .count();

            println!(
                "level {}: {:?} at tick {} heart {} combat {} imps {} heroes {} gold {} mana {} research {}",
                level + 1,
                world.outcome,
                world.tick,
                world.heart_hp,
                combat,
                world.creatures.len() - combat,
                world.heroes.len(),
                world.gold,
                world.mana,
                world.research
            );
            assert_eq!(
                world.outcome,
                Some(Outcome::Victory),
                "level {} (seed 23) not won: tick {}, heart {}, heroes {}, creatures {}, gold {}, mana {}, research {}\n{}",
                level + 1,
                world.tick,
                world.heart_hp,
                world.heroes.len(),
                world.creatures.len(),
                world.gold,
                world.mana,
                world.research,
                world.log[world.log.len().saturating_sub(10)..].join("\n")
            );
            // Winning is not enough: the gate must keep margin. Before the
            // harness built the room-gated kinds' rooms, level 13 finished with
            // no fighter and level 14 with one. With mana now coming only from
            // the claimed tiles' `Terrain.kwd` rates, the run ends every level
            // with 22 to 44 fighting creatures and an untouched heart, so a
            // floor of 20 catches a collapse without pinning the exact run.
            let fighters = world
                .creatures
                .iter()
                .filter(|creature| {
                    creature.kind != CreatureKind::Imp && !creature.is_rival(world.keeper_id())
                })
                .count();
            assert!(
                fighters >= 20,
                "level {} won with only {} fighters",
                level + 1,
                fighters
            );
            assert_eq!(
                world.heart_hp,
                world.heart_max,
                "level {} won but lost heart health",
                level + 1
            );
        }
    }

    /// A strategy a player could actually follow: mine the nearest seams,
    /// build an economy, summon the best creature affordable, and burn down
    /// whatever reaches the heart.
    #[test]
    fn a_scripted_run_can_win() {
        let mut world = World::campaign(11);

        // Mine every seam we can see.
        let mut seams = Vec::new();
        for y in 0..MAP_HEIGHT {
            for x in 0..MAP_WIDTH {
                if matches!(world.grid.get(x, y), Some(Tile::Gold) | Some(Tile::Gems)) {
                    seams.push((x, y));
                }
            }
        }
        for (x, y) in seams.into_iter().take(6) {
            let _ = world.dig(x, y);
        }

        for _ in 0..6000 {
            if world.outcome.is_some() {
                break;
            }

            if world.room_count(RoomKind::Treasury) < 4 {
                let _ = world.build(16, 8, 4, 1, RoomKind::Treasury);
            }
            if world.room_count(RoomKind::Hatchery) < 2 {
                let _ = world.build(16, 9, 2, 1, RoomKind::Hatchery);
            }
            if world.room_count(RoomKind::Lair) < 2 {
                let _ = world.build(21, 9, 2, 1, RoomKind::Lair);
            }
            if world.room_count(RoomKind::Library) < 2 {
                let _ = world.build(16, 10, 2, 1, RoomKind::Library);
            }

            for kind in [
                CreatureKind::BlackKnight,
                CreatureKind::Troll,
                CreatureKind::Warlock,
                CreatureKind::Goblin,
                CreatureKind::Imp,
            ] {
                while world.summon(kind).is_ok() {}
            }
            while world.cast(Spell::Thunderbolt).is_ok() {}
            while world.cast(Spell::Heal).is_ok() {}
            while world.cast(Spell::CreateGold).is_ok() {}
            while world.cast(Spell::Tremor).is_ok() {}

            for _ in 0..20 {
                world.step();
            }
        }

        assert_eq!(
            world.outcome,
            Some(Outcome::Victory),
            "expected victory, ended at tick {} with heart {} and {} heroes",
            world.tick,
            world.heart_hp,
            world.heroes.len()
        );
    }

    #[test]
    fn only_the_imp_has_the_zero_group_fear_byte() {
        assert_eq!(CreatureKind::Imp.group_fear(), 0);
        for kind in CreatureKind::ALL {
            if kind != CreatureKind::Imp {
                assert_ne!(kind.group_fear(), 0, "{} packs the wrong byte", kind.name());
            }
        }
        // The shipped attribute word's bit 10 would make a creature immune to
        // fear; no row sets it, so none is born fearless.
        assert_eq!(CreatureKind::ALL.len(), 13);
    }

    #[test]
    fn dread_samples_once_every_120_seconds() {
        // 480 engine turns at the shipped four turns a second.
        assert_eq!(DREAD_PERIOD_TURNS, 480);
        assert_eq!(DREAD_PERIOD_TICKS, 1440);
        assert_eq!(DREAD_PERIOD_TICKS / TICKS_PER_SECOND as u64, 120);
    }

    #[test]
    fn dread_panics_a_coward_but_not_a_skeleton() {
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        let mut goblin = Creature::new(1, CreatureKind::Goblin, (20, 10));
        goblin.curves = world.curves;
        let mut skeleton = Creature::new(2, CreatureKind::Skeleton, (20, 12));
        skeleton.curves = world.curves;
        world.creatures.push(goblin);
        world.creatures.push(skeleton);
        world.heroes.push(Hero {
            id: 40,
            kind: HeroKind::Guard,
            level: 1,
            at: (21, 10),
            hp: 1000,
            max_hp: 1000,
            boss: false,
            damage: 5,
            bounty: 10,
            cooldown: 0,
            move_cooldown: 0,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        // A Guard threatens 120; the Goblin's fear is 50 and the Skeleton's
        // 30000, both the shipped level-1 columns.
        for expected in 1..=3 {
            world.run_dread();
            assert_eq!(world.creatures[0].panic, expected);
            assert_eq!(world.creatures[1].panic, 0);
        }
        assert_eq!(
            world.creatures[0].fear_threshold(),
            50,
            "fear is the shipped column"
        );
    }

    #[test]
    fn an_imp_panics_outright_beside_another_side() {
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        let mut imp = Creature::new(1, CreatureKind::Imp, (20, 10));
        imp.curves = world.curves;
        world.creatures.push(imp);
        world.heroes.push(Hero {
            id: 40,
            kind: HeroKind::Guard,
            level: 1,
            at: (21, 10),
            hp: 1000,
            max_hp: 1000,
            boss: false,
            damage: 5,
            bounty: 10,
            cooldown: 0,
            move_cooldown: 0,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        world.run_dread();
        assert_eq!(world.creatures[0].panic, 3);
        // Ten tiles away the same Guard still threatens the imp, but the
        // group override needs a neighbour; the shipped threat alone is below
        // the shipment's 5 only when the source is another Imp.
        world.heroes[0].at = (30, 10);
        world.creatures[0].panic = 0;
        world.heroes[0].kind = HeroKind::Firefly; // threat 8 > imp fear 5
        world.run_dread();
        assert_eq!(world.creatures[0].panic, 1);
    }

    #[test]
    fn dread_panics_a_hero_too() {
        let mut world = open_world();
        world.creatures.clear();
        world.heroes.clear();
        // A Horny threatens 560, above the Dwarf's shipped fear of 50.
        let mut horny = Creature::new(1, CreatureKind::Horny, (20, 10));
        horny.curves = world.curves;
        world.creatures.push(horny);
        world.heroes.push(Hero {
            id: 40,
            kind: HeroKind::Dwarf,
            level: 1,
            at: (21, 10),
            hp: 1000,
            max_hp: 1000,
            boss: false,
            damage: 5,
            bounty: 10,
            cooldown: 0,
            move_cooldown: 0,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
        });
        assert_eq!(world.heroes[0].fear_threshold(&world.curves), 50);
        for expected in 1..=3 {
            world.run_dread();
            assert_eq!(world.heroes[0].panic, expected);
        }
        // With the threat gone the counter clears on the next sample.
        world.creatures.clear();
        world.run_dread();
        assert_eq!(world.heroes[0].panic, 0);
    }

    #[test]
    fn saves_keep_dread_panic() {
        let mut world = open_world();
        world.creatures.clear();
        world.creatures.push(Creature::new(1, CreatureKind::Imp, (5, 5)));
        world.creatures[0].panic = 2;
        world.heroes.clear();
        world.heroes.push(Hero {
            id: 40,
            kind: HeroKind::Dwarf,
            level: 1,
            at: (8, 5),
            hp: 100,
            max_hp: 100,
            boss: false,
            damage: 5,
            bounty: 10,
            cooldown: 0,
            move_cooldown: 0,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 2,
            slow: 0,
            sleep: 0,
        });
        let text = world.save_text();
        assert!(text.starts_with("freedkii-save 58\n"));
        let loaded = World::load_text(&text).expect("reload");
        assert_eq!(loaded.creatures[0].panic, 2);
        assert_eq!(loaded.heroes[0].panic, 2);
    }
}

