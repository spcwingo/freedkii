# FreeDKII porting notes

This file is the evidence ledger for the port. Every fact below was observed
in the shipped files in this install. Anything not observed is in
**Open questions** and must not be presented as fact.

Target: **Dungeon Keeper II** (Bullfrog Productions / Electronic Arts, 1999).

```
DKII.exe        2,922,496 bytes   1999-06-17
DKII.icd        2,922,496 bytes
secdrv.sys         14,304 bytes   SafeDisc driver
Redist/DIRECTX   DirectX 6.1 redistributables
Data/            450 MB
```

`DKII.exe` and `DKII.icd` are the same size; `icd` is an enciphered copy of the
same image (identical headers and entry point, every section but `.rsrc`
different) and `Crack/DKII.exe` is byte-identical to `DKII.exe`, so nothing was
patched. FreeDKII does not use either binary at runtime — it only uses the
data.

## The playable slice

`freedkii play` is a complete twenty-level campaign built on the deterministic
core in `crates/freedkii-core`. Its shape is the original's — imps dig and bank
gold, a hidden portal is claimed and brings creatures according to the rooms
you build, rooms give income, healing, research or defence, the Keeper summons
creatures and casts spells, heroes arrive in waves at a gate, and the final
wave carries the realm's Portal Gem guardian. Kill the guardian and Horny
claims the Gem; twenty Gems complete the campaign. Creature health, melee
damage and payday wages are now the shipped values (see "Recovered: creature
record fields" below), as are room costs, Keeper spell mana costs and the
heroes' own health and damage (their `Creatures.kwd` rows `0x0F0C`/`0x0F14`,
for example Guard 3000/40 and Rogue 1650/40); wave pacing, room effects and
research tiers remain FreeDKII's own. `Heal` names the one creature it is cast on, as in the original, and
`Thunderbolt`, `Chicken`, `Turncoat`, `Create Gold` and `Call to Arms` act on
the clicked tile too, and Thunderbolt now uses the shipped pair (200 at a
clicked creature, 150 on a bare cast). Chicken runs for 90 s targeted and 60 s
bare, and Turncoat for 40 s and 25 s, restoring the target at expiry; save
format 67 appends both timers and the caster to creatures and heroes. A bare
`Call to Arms` keeps the port's beside-the-heart stand-in;
the rally destination is unrecovered, so both the click point and the bare-heart
fallback are port policy. The whole-dungeon spells (Tremor, Inferno) keep
their own area as a port policy: the original's Tremor and Inferno handlers
(`0x4a6230`, `0x4a6550`) run their area walk from the shot's landing point,
not from the world's hero list. Inferno's radius is now recovered (its tier
amount doubles as the radius in tiles, which covers the whole 40x24 map),
while Tremor's walk is inert as shipped and deals no health damage; see
`docs/TREMOR_INFERNO_NOTES.md`.

What is implemented and verified:

- a 40x24 map per level, generated deterministically from the seed and level:
  a starting hall, an L-shaped corridor to the gate and six diggable seams;
- digging, mining (recovered pro-rata 3000-gold seam yield, 250 for gems)
  and claiming;
- 15 room records (13 rooms plus wooden and stone bridges), all with real effects: port-policy casino income,
  training and combat pits, hatchery food capacity and starvation, library
  research by a researcher creature, guard-room damage bonus, workshop-gated
  traps and workshop-manufactured doors, temple
  heart healing and resurrection, prison capture and conversion, graveyard and
  torture-chamber prerequisites (a fallen creature or hero leaves a dead body
  for 60 seconds, then its `Creatures.kwd` `+0xF22` value — 200 for most,
  5000 for the Dark Angel, 0 for imps and the undead — feeds the graveyard
  room it lies in; 60 points raise a Vampire on a rolled crypt tile when the
  room has crypts and on a free tile otherwise once the owner's summed
  graveyard capacity admits the room's dead bodies; crypts, structural room
  objects and furniture follow the shipped handlers and are rebuilt each tick
  from the saved persistent map RNG);
- 13 creature types with distinct hit points, damage, range, speed, mana cost
  and research tier; shipped health/damage/pay values; experience and levelling
  to 10; a claimed portal that attracts them according to the rooms built, and
  drop-stun for every non-imp; the original's self-repair, 33 health every five
  seconds per creature (global variable 115) and no lair requirement;
- a Portal Gem guardian in the last wave of every realm, with Horny claiming
  the Gem on the guardian's death; twenty realms named in the original order;
- 11 Keeper spells, including single-target, area, transformation, conversion
  and gold-generation effects;
- 11 traps and 8 doors (six buildable in a workshop); heroes break doors down
  when they are the only route to the heart;
- captured heroes convert into skeletons instead of dying;
- twenty campaign levels with up to ten waves each, a widening hero pool,
  scaled hero stats, a per-level heart maximum and a guardian-held Portal Gem;
- three difficulties, a score, and surviving creatures carried between levels;
- a portable text save format that round-trips to an identical state hash;
- a native isometric GUI (`freedkii gui`) with a DK2-style status strip and
  command bar, a cropped camera with pan and zoom, a circular minimap, icon
  palettes, mouse dragging for rooms and a real-time loop, plus a from-scratch
  PNG renderer and a truecolour terminal tile view;
- synthesised WAV cues for game events.

Difficulty is pinned by tests, not by intent:

- `ignore_the_gate_and_lose` — a player who gives no orders loses the heart;
- `a_scripted_run_can_win` — mining, building, summoning and casting wins;
- `every_campaign_level_is_winnable` — an adaptive scripted player wins each
  of the twenty levels in turn;
- `the_guardian_drops_the_portal_gem` and `a_claimed_portal_brings_creatures`
  — the objective and the portal economy terminate and start correctly;
- `save_and_load_round_trip`, `identical_games_stay_identical`, and focused
  tests for building, income, research gating, levelling, traps, doors,
  starvation and prison conversion.

That keeps the campaign from silently regressing into an auto-win or an
unwinnable wall.

### Port policy on the army

Three things stand in for map scripts and timing the port cannot read, and all
three are the port's own, not the original's:

- **The garrison is released in slices.** A retail realm places its heroes as
  parties and releases each from a trigger tree; the port holds them at their
  posts until the first wave, then frees an equal slice of the placed heroes
  per wave (`World::hero_released`). Without it, level 3's thirty-three placed
  heroes marched on the opening tick and took a 1800-point heart to zero inside
  a minute.
- **Summons are paced.** A called creature takes 90 ticks (7.5 seconds) to
  arrive before another can be called (`SUMMON_INTERVAL`), so a full mana bar
  cannot be spent in one instant.
- **A summon respects the portal allowance.** Global variables 73 and 177 —
  fifteen creatures for the first portal, five for each further one — already
  bound what the portal draws; the port applies the same ceiling to creatures
  the player calls, so an army is sized by the map rather than by the bank.

Two things a retail map's own data made plain during the level 6–8 playthroughs:

- **Hero parties are staged, not placed.** `Things.kld` records a party and its
  members at the origin, and the editor places the group when a trigger spawns
  it. Flattening the members into the starting garrison dropped 49 of level
  6's 77 heroes on the map corner, inert but counted. `good_creatures()` now
  returns only the creatures the map actually places; parties arrive through
  `spawn_party` from their action point.
- **A rival's rubble does not win a realm.** The campaign's goal is its Portal
  Gem, so `rivals_fallen` now only ends a skirmish map. Level 8 used to declare
  itself won at tick 957 because a rival's heart had been chewed down while
  nine hero waves were still unspent; a campaign realm still ends on the Gem.
- The Lord of the Land and the Portal Gem's carrier hold their keep until the
  realm's last wave. They are its prize, and one walked into the dungeon with
  the Gem on wave one of level 6.

A per-creature *upkeep* drain on the mana bar was tried and taken back out: at
a fiftieth of a creature's cost per second it stalled an army at about seven
creatures, and even at a three-hundredth it left the campaign's own scripted
player short of the twenty fighters the levels need. The shipped income
(250 a second per creature, capped at 500) and the summon prices do not leave
room for a drain that still permits a realm-sized army, so the army is limited
by time and by the portal, not by a running bill.

### Port policy on digging

The per-swing powers are recovered, and the per-call factor with them. The
dig step `0x48eb10` (action-table entry 1, the XP-paying tile-work
action) picks a signed power by ownership: setting slot 16 when the
tile-owner word equals `creature+0x28`, slot 8 when it equals the side word
(`0x6dd5d0`), slot 17 otherwise — the old text here had slot 16 backwards,
tied to the side word; the branch compares with `creature+0x28` first.
The file records feeding those slots ship as -130 (record 9),
-5000 (record 8) and -8 (record 10); the mine-gold record 7 (-300) feeds
slot 7, which the neighbouring tile-work step reads at `0x48ef80`, and a
separate no-XP wall step (`0x490890`, entry 9) charges slot 17 directly with
no scaling. The dig step lifts the power to 12.12 and scales it once
through the fixed-point multiply `0x42f650` with a per-call factor that
`0x436980` sums from `WorkModifier` (`creature+0x3ae`) plus
`WorkEnhancement` (`+0x3b2`). The constructor sets 0xCCC and 0, and the
level-up gain is 0 in every shipped row, so an unmodified creature's factor
starts at 0xCCC: one unpossessed swing lands `slot * 0xCCC >> 12`, i.e.
-104 own, -4000 neutral, -7 enemy (six times slot 16 off the TypeId arm).
How often it re-fires is recovered too: the nine paying actions all carry
duration 0, and the dispatcher's untimed path runs one full-power swing per
action cycle, clearing the cycle only through the animation gate
(`creature+0xdc`, the `+0x3ad` countdown, `+0xf0` bits) before the AI
re-issues. The two cached player words name the branches: `0x6dd5d4` is
the Good Player's id and `0x6dd5d0` the Neutral Player's, so the three
ownership arms are own ground, Neutral Player ground, and everyone else.

Ordered digging and burrowing now use the recovered powers through
`dig_work_for`: -104 on a tile owned by the working side, -4000 on
neutral or unowned ground (neutral rock drops its owner byte on load, so
zero maps here beside the Neutral Player's explicit id 2), -7 on enemy
ground, and -624 on the non-Imp arm. Gold seams use slot 7's scaled
-240. Enemy walls therefore hold: 660-health rock takes 95 swings and a
900-health reinforced wall 129, while neutral rock opens in one. The
tests that pin wall wear give their walls an enemy owner and derive their
turn counts from these constants.

Each `Creature` now stores its own work state: `work_modifier` (0xCCC at
birth), `work_enhancement` (refreshed every tick from the
`work_faster_timer` at `creature+0x4ca` and the two bonus flags at
`+0x2ea`/`+0x2bb`), and `possessed_work_factor`. `refresh_work_enhancement`
adds 0x199 while the timer runs or the selected flag is set. The selector
is `definition+0x686` bit 0, loaded from `Creatures.kwd` record `+0xEFC`
behind presence flag `+0x25C`: bit 0 chooses the byte `+0x2ea`, clear
chooses the dword `+0x2bb`. In the shipped 44 rows only the Imp and the
Dwarf hero set bit 0; among the 13 Keeper kinds that is the Imp alone.
The Dungeon Heart offer handler `47` also tests this bit: clear posts
`0xb9`, while set requires the owned Heart, the heart object distance
and sacrifices the creature for the Create Imp spell cost in mana.
`creature+0x2ea` is read at `0x481b03`, but no instruction in the shipped
executable writes it, so it stays zero unless a save sets it.
`creature+0x2bb` has two writers, `0x4de1ff`/`0x4de214` inside
`0x4ddf30(creature, mode)` on its mode-0 path: it returns before touching
`+0x2bb` while `creature+0x3f1` (`CasinoBigWinnerGameTickRemaining`, kept
as the transient `casino_big_winner_game_tick_remaining` field) is
nonzero. Otherwise it indexes the 0x29-byte room descriptor table at
`0x693d37` by room kind, reads row `+0x25`, and writes that id (or zero
when the row lookup fails) only after posting message 1 and the row's
`+0x19` use action through `0x483240`. Good and Neutral owners
(`0x6dd5d4`/`0x6dd5d0`) skip the permission test; every other owner calls
`0x48c1f0`, which returns true when the room permission is in the
four-byte definition list at `definition+0x66e` (count `+0x78e`), and a
hit returns without the write. `0x48bddd` fills that list from the low
bytes of `Creatures.kwd` record `+0xE74`, `+0xE78`, `+0x14E1` and
`+0x14E5`; the last two dwords are `0xF0000000` and `0x4C00E872` in
every shipped row, so the list always ends `[0, 0x72]`. The nonzero room
permissions are Hatchery 2, Library 3, Training Room 4, Workshop 5,
Guard Room 6, Torture Chamber 7, Temple 8, Casino 9 and Prison 22;
Treasury, Lair, Heart, Bridges, Graveyard and Combat Pit are zero. The
port exposes `RoomKind::work_bonus_permission`,
`CreatureKind::work_bonus_permissions`,
`CreatureKind::has_work_bonus_permission` and `RoomKind::use_action`,
applies the `+0x3f1`, owner and list gates in `refresh_room_work_bonus`,
and models the posts: message 1 and the row's use action go through the
recovered 270-row dispatcher, and the no-action path posts `0xf7`. The
`f7` handler now runs: an active job returns 1, otherwise `fb_count`
must be within 50 of the tick and action `0x2b`'s descriptor flag and
creature action-script bit must allow it before job `0x2b` starts; the
handlerless action dispatcher then clears that untimed action on the
same call. The message table, 32-state table and `0x471c10` transition
rules live in `freedkii_core::message`; `MessageBrain::think` advances
the think count like `0x471e90` and `Creature::post_message_at` applies
the recovered room-member enter/leave bodies. `Creature.room_member`
records the room entered by states 4, 5, 11, 12, 13, 14, 15, 16, 17 and
31 and is cleared
when those states are left; state 16 sets `combat_pit_fighter` and state
31 clears it. The room-work flag now requires that membership instead of
being recomputed only from the tile. Per-message handler bodies that join
the job and room-object managers remain unported.

The possessed arm multiplies through `definition+0x5c6`, which `0x48b566`
loads from `Creatures.kwd` record `+0xEF8` (presence flag `+0x1B4`) as
`(record * cadence) >> 12`; the shipped cadence is 4. Every one of the 44
rows is nonzero: the Keeper kinds are Imp 4, Goblin 5, Skeleton 5,
Warlock 9, Dark Elf 8, Mistress 7, Troll 5, Salamander 5, Vampire 10,
Bile Demon 14, Black Knight 6, Dark Angel 7 and Horny 6. The port stores
that factor per creature, initialises it from the kind's shipped value,
and applies it to dig and mine work only while possessed.

The re-fire pacing is now the explicit action block rather than a movement
cooldown. Ordered digs, burrows, imp mining and rival mining hold
`action_id`, `action_bits`, `action_timer`, `action_flags` and
`action_target`; `start_work_action` issues the table entry and
`dispatch_work_action` follows the recovered untimed path of `0x48e7d0`.
No shipped code writes the creature animation field `+0xdc` or bits 1-2 of
`+0xf0`, so with `+0xdc == 0` the dispatcher opens the animation bit 1
immediately when the entry flag is nonzero, skips the countdown, and with
the handler's bit 0 set clears the whole block on the same call. The AI
re-issues the action on the next tick, giving one swing per tick; the
port therefore has no animation stand-in constants or `animation_ticks`
field. The hero tunnelling stand-in (`hero_route_step`, below) uses the
recovered non-Imp arm -624. Imps do not step across an unclaimed portal
tile on the way to another target, so a portal is only claimed by an
explicit order to dig it.

A gold seam now follows the recovered mine yield. Its shipped `Terrain.kwd`
yield is 3000; the mine handler scales slot 7 through the creature's work
factor to -240 a swing for a default creature and pays
`floor(old * 3000 / max) - floor(new * 3000 / max)` from the 660-health
wall, so the seam pays exactly 3000 over its life. Mined gold fills the
working creature's GoldHeld up to its level-scaled capacity (1400 for a
level-1 imp) and the overflow becomes a loose pile on the seam tile,
matching `0x48eec0`'s `0x483380`/`0x449c50` split. Imps bank carried
GoldHeld at a Treasury or beside the Heart as the explicit `Job::Deposit`
state. The bank applies job `0x1d`'s recovered cap (`0x4652f0`): each owned
Treasury tile holds 3000 gold (variable 24, global `0x6dd62c`) and an intact
Heart holds 16 times that (48 000), so a deposit accepts at most the free
space and leaves the rest in GoldHeld. The port pools a Keeper's gold in one
number, so it caps against the summed capacity of its owned Treasuries and
Heart minus that pool, rather than persistent per-room `GoldTally` values
(the steal-gold handlers derive a per-room map from the pool when they
run); the walk and beside-the-Heart shortcut remain port simplifications.
Rivals now use the same action id 2 mine handler, pro-rata seam yield,
cap and deposit job as the Keeper's imps instead of removing a seam
instantly; a rival imp with an active work action holds its post instead
of drifting back to its heart.

Gem seams keep the port's 250-gold lifetime and the recovered Gems branch's
slot 20 value, 25 gold a swing. The executable's Gems branch neither damages
nor removes the tile, which would leave an endless seam, so the port spends
ten wall health a swing to deplete the row's 100-health wall after ten swings.
That is a port policy built on the recovered 25, not a recovered damage rule.

A realm that starts with an empty purse also gets `FIRST_WAVE_GRACE` (3 600
ticks) before its first wave, because a Keeper with no gold has to mine before
they can raise a treasury, a lair or a hatchery. The grace is unconditional for
wave one: the port has no map scripts to say when heroes attack, and level 7's
first wave at 1 150 ticks arrived with the first seam still half open. Every
generated campaign level still wins its harness with the grace in place.

Two wave rules were retuned against level 7, both port policy:

- The posted garrison is released on a squared curve, `places * wave^2 / total^2`,
  not a straight split. A straight split put eight of level 7's twenty-five
  posted heroes on wave three, on top of the wave.
- Hero tiers arrive later: elven archers at progress 6, knights and monks at 16,
  wizards and fairies at 24, giants and black knights at 30 (was 4, 10, 18, 26).
  A knight has 400 hit points and 30 damage against a goblin's 150 and 10, and
  at the old thresholds level 7 opened with knights on wave one.

Level 7 is winnable, and `level_seven_can_be_won` in the level crate's install
tests is the playthrough that wins it: 16 001 ticks, all ten waves, the guardian
and its Portal Gem, the heart untouched. An earlier round of playtests called
the realm unwinnable, and that was wrong in a way worth recording. Its script
mined exactly the two seams beside the heart, spent most of the run digging a
solid-rock block below it, never cast a spell and summoned goblins alone, so it
lost at wave six with a full mana bar. Level 7 authors no starting gold, but it
puts twenty-five giants and wizards on the map and gives the Keeper Thunderbolt,
a 200 000-mana pool and a 6 000-mana Warlock that needs no research. Working the
seams the heart and its shaft touch and the gold the north corridor reaches,
building a training room and putting every spare point of mana into warlocks
and Thunderbolt holds the heart and takes the guardian at wave ten. Nothing
about the realm needed a creature-progression rule or a starting force, and
neither was added. The map, its players and its things all parse, and the same
script wins levels 1–6 and 8–12.

A hero with no road to the heart now breaks the rock in its way
(`hero_route_step`), which is the port's stand-in for the original's heroes
tunnelling into a sealed dungeon. It runs when neither the heart nor the
nearest door can be walked to, so it costs nothing in an open realm; it exists
because a Keeper could otherwise wall the gate off and every wave would stand
still for ever. It uses the recovered non-Imp arm `DIG_WORK_OTHER` (624), so
a sealed realm is invaded inside a wave rather than an afternoon.

The route is a shortest-work field to the heart (`hero_dig_field`), not a
greedy step: walking costs a tile, a wall six, a door three, and water and lava
are impassable. A greedy step could not get around a moat — level 10's heroes
walked to the water's edge and stopped — while the field routes them along the
shore and through the rock beyond it. It is built the first time a hero needs
it and reused, because walls only ever come down; it is derived state and is
not part of the save.

The door leg needed the same fall-through. Level 10's heroes could see a door
they could not reach and stopped at the water's edge: the walk tried the heart,
then the door, and if the door was unreachable the hero simply stood. With the
fall-through in place the same run resolves — the heart falls at wave four
instead of standing untouched for 20 000 ticks with 187 heroes alive. Heroes
still do not swim: water and lava are the one terrain the route
refuses, so a moat is a real wall to them.

Heroes march on the Keeper's heart and on no other. In the retail game a hero
is an ordinary creature of player slot 1 (that slot's spawns hand its id out as
the owner, see the portal paragraph), and the recovered target search
(`0x45a4b0`, `0x45a880`, `0x45ab90`, `0x45ae60`, `0x45b180`) tests a
candidate's alliance byte, `SneakingAs`, class, owner, distance, line of sight
and the ring's free-slot flag, and the only candidates it names by kind are the
`+0x25d` sub-object id 6 with `+0x32c` at `0xf8` or `0xc7`, which two of the
four scoring variants reject while the seeker's `+0x52e` is set; nothing
recovered keeps a hero off a rival Keeper's heart. The category byte
`+0x67e` only picks which scorer runs and how it weights an already-engaged
target. The port still uses a simplified scorer: `run_heroes` picks the
nearest living Keeper heart, the player's first on a tie, and walks to or
strikes it; a rival Keeper's heart is now a valid target and its fall records
the good player as killer. The full rules and ring scoring remain unported.

## Verified: DWFB archive format

Five archives: `Paths.WAD` (80 entries), `Sprite.WAD` (24),
`Frontend.WAD` (428), `Meshes.WAD` (1950), `EngineTextures.WAD` (129).

```text
0x00  4  magic "DWFB"
0x04  4  version = 2
0x08  0x40  zero
0x48  4  entry count
0x4C  4  unknown word
0x50  0x28 * count  entry records
then    8 bytes of zero padding
then    payload blobs
then    name pool (names are stored at the end, in reverse entry order)
```

Entry record, little-endian `u32`:

```text
+0x00  group     non-zero only on the first entry of a run
+0x04  reserved  zero in every retail entry
+0x08  hash      per-entry value, not an offset
+0x0C  name_off  absolute file offset of name bytes (no NUL)
+0x10  name_len  byte length
+0x14  data_off  absolute file offset of the payload
+0x18  data_len  byte length
+0x1C  reserved  zero
+0x20  reserved  zero
+0x24  reserved  zero
```

Evidence that this reading is complete rather than a lucky fit:

- sorting all entries by `data_off` yields a gapless run with zero overlaps
  in all five archives;
- the first blob starts exactly 8 bytes after the end of the entry table;
- names decode as ASCII and describe the payloads (`MapRock.png`,
  `GUI\Traps\w-tba.png`, `G_Mon-Torture.kmf`, `EnginePath66.KCS`);
- payloads start with real signatures.

Example entries (`EngineTextures.WAD`):

```
id  hash   name                       data_off  data_len  magic
1741 0x8f5 MapRock.png                 0x1480     225335  \x89PNG\r\n\x1a\n
   0 0x867 MapBack.PNG                0x384b7     673585  \x89PNG\r\n\x1a\n
   0 0x1171 GUI\Traps\w-tba.png       0xdcbe8      10856  \x89PNG\r\n\x1a\n
```

## Verified: `.KCS` camera paths

`Paths.WAD`'s 79 `.KCS` entries are the cameras its own
`Engine Path Info.txt` lists: level entrances (`EnginePath201` is level 1),
creature intros, the heart explosion, end-of-level cuts and the 3D front end.
Every retail entry has the same layout:

```text
0x00  4      keyframe count (u32)
0x04  12     zero
0x10  56 * count  keyframes
```

One keyframe is fourteen little-endian floats: three position floats, then
nine basis floats, then the field of view in radians and a distance-like
scalar. The nine basis floats are a rotation — across all 79 files and 34,176
keyframes every row is unit length and every pair is perpendicular, worst
deviation 2.4e-7. The loader (`0x445ce0`) transposes that basis and flips its
y and z signs before storing it, so the file's frame is not the engine's.
`freedkii wad paths` prints every path's count, coordinate bounds and field of
view range.

The player is recovered too. `0x444efd` advances the keyframe counter by
`elapsed_ms * 0.03` and keeps the remainder, so a path runs at **30 keyframes
per second**. `0x58e401` samples the current and next keyframe and mixes them:
positions and field of view linearly (`0x41ad40` for the position), rotations
by slerp. `0x446620` snaps to the last keyframe at the end and resets the
counter to zero (`0x446827`). Entering the path state records the previous
controller state at `+0xed2` (`0x4436d5`), and the end routine restores it,
so the path returns to what was playing before instead of restarting. The
zero `once` argument only sets bit 5 of `+0xe3c`, which the busy query
`0x443ae0` reads; the end routine ignores it. There is no automatic loop, and
the port always stops. Path start
(`0x4432f0`) puts path ids 50..99 (the shipped creature intros are 50..66) on
keyframe 7 (`0x4433d6`) and starts every path half a keyframe in (`0x4433f2`). Positions are tile
offsets relative to the script action point — `0x4432f0` adds the point's two
coordinates and half a tile — and the conversion at `0x446620` scales by 4096
(12.12 fixed point, one tile per 4096), mirrors the file's negative z around 1
and puts the file's y on the ground plane. The field of view feeds
`viewport_width / (2 * tan(fov / 2))`; the second scalar is truncated after
`* 500` and clamped to 8 in the front end (`0x44670f`), where it is a 12.12
distance, but no shipped value gets below that clamp, so
`CameraFrame::distance` keeps the raw number.

The native port follows action 31 by panning the isometric camera through the
file's x/y positions at the same 30/s; the fixed projection has no height, no
free angle and a fixed lens, so the path's height, rotation and field of view
stay decoded but unrendered. Whether a path
loops when the script's `once` flag is clear is not established, so the port
always plays one pass and leaves the camera on the last keyframe.

## Verified: payload kinds

| Signature | Kind | Seen in |
| --- | --- | --- |
| `\x89PNG\r\n\x1a\n` | complete PNG image | `Frontend`, `EngineTextures`, `Sprite` |
| `PSFB` | Bullfrog sprite sheet (`.spr`) | `Sprite` |
| `10 FB` + u24be size | compressed mesh payload, expanded by the WAD token stream | `Meshes` |
| printable ASCII | text (camera path notes) | `Paths` |

Measured over `EngineTextures.WAD`: 102 PNG, 27 other. Over `Meshes.WAD`:
all 1,950 `.kmf` entries start with `10 FB`, a three-byte big-endian decompressed
size and the WAD's token stream. An early reading of only the `G_*-Torture`
family saw a 12-byte `10 FB 00 00` prefix and doubted a shared signature; after
decoding every entry the wrapper is uniform and each blob expands to exactly its
declared length, consumes every byte and ends with the finished token.

`EngineTextures.WAD` is predominantly PNG, which means the original did not
need a custom texture codec for those: any PNG-capable renderer can load them.
That is the single most important fact for the port's renderer plan.

## Verified: the mesh compressor and the `.kmf` chunk tree

Every `Meshes.WAD` entry is stored as `10 FB`, a three-byte big-endian
decompressed size, then a token stream. The tokens are LZ77-style and were
verified by expanding all 1,950 entries: each stops on a "finished" token, ends
exactly at the declared size, and consumes the whole blob.

```text
flag & 0x80 == 0   u8 low;   literals flag & 3;
                   distance ((flag & 0x60) << 3) + low + 1;
                   length   ((flag >> 2) & 7) + 3
flag & 0x40 == 0   u8 t1, t2; literals t1 >> 6;
                   distance ((t1 & 0x3F) << 8) + t2 + 1;
                   length   (flag & 0x3F) + 4
flag & 0x20 == 0   u8 t1, t2, t3; literals flag & 3;
                   distance ((flag & 0x10) << 12) + (t1 << 8) + t2 + 1;
                   length   t3 + ((flag & 0x0C) << 6) + 5
otherwise          count (flag & 0x1F) * 4 + 4;
                   when count > 0x70 the stream is finished and
                   count is flag & 3, otherwise it is literals
```

A decompressed file is a chunk tree (little-endian, sizes include the tag and
size word):

```text
KMSH  version 17
HEAD  kind (1 static mesh, 2 animated mesh, 3 positioned group), one
MATL  count * MAT2 (name, texture stems, flags, emissive, specular, env map)
MESH | ANIM
  HEAD  name, sprite count, [frames, indices,] geometry count,
        [frame factor,] position, [cube scale,] scale, LOD count
  CTRL  control records (meaning unread)
  SPRS  sprite count * SPHD (per-LOD face counts, vertex count, mm factor),
        then sprite count * SPRS (material, POLY faces, VERT vertices)
  ITAB  ceil(frames / 128) * indices u32
  GEOM  packed ten-bits-per-axis positions (+ a keyframe byte when animated)
  VGEO  indices * frames u8 offsets
```

Static vertices carry a geometry index, a 15-bit texture coordinate and a
normal; animated vertices replace the geometry index with an index-table entry.
An animated position is `geometry[itab[frame / 128][index] + vgeo[index][frame]]`,
decoded as `((bits - 512) / 511) * scale - position`. Each geometry entry's
`frame base` byte is the frame its key starts on (checked against where the
`VGEO` key index changes), so a fractional frame is a linear blend of the two
surrounding keys. The model's z axis points down (its feet are at the larger
bound). Parsing all 1,950 entries classifies
840 static meshes, 1,102 animations and 8 positioned groups, and every animated
vertex resolves on the first and last frame.

## Verified: `.kwd` rule table format

`Data/editor` holds eleven fixed-stride tables that the editor and the game both
read. Format, recovered from the shipped files and checked on all eleven:

```text
0x00  u32  table id / flags      (varies per table)
0x04  u32  4                     (constant)
0x08  u32  file size             (equals the byte length)
0x0C  u32  header word + 1
0x10  u32  28                    (info block size)
0x14  u32  record count
0x18  u32  1
0x1C  28   info block (timestamps, saved editor state)
0x38       record 0, record 1, ...
```

`(len - 56) % count == 0` holds for every table, so the record stride is
`(len - 56) / count`; each record begins with a NUL-terminated name. Measured
counts and strides:

| File | Records | Stride | Record 0 |
| --- | --- | --- | --- |
| `Creatures.kwd` | 44 | 5449 | `Imp` |
| `CreatureSpells.kwd` | 39 | 266 | `Warlock Fireball` |
| `Doors.kwd` | 8 | 616 | `Wooden Door` |
| `KeeperSpells.kwd` | 13 | 406 | `Sight Of Evil` |
| `Rooms.kwd` | 23 | 1055 | `Treasury` |
| `Shots.kwd` | 60 | 239 | `Fireball` |
| `Traps.kwd` | 15 | 579 | `Gas Trap` |
| `Objects.kwd` | 137 | 894 | `Gold` |
| `Terrain.kwd` | 38 | 552 | `Impenetrable Rock` |
| `EffectElements.kwd` | 572 | 182 | `Cloud` |
| `Effects.kwd` | 363 | 246 | `Explosion` |

Cross-checks that make this more than a fit: record strides divide the payload
exactly with zero remainder in every table; the first record of every table is
the entity the editor lists first; `Creatures.kwd` record 1 is
`Prince Tristran`, record 9 is `Troll`, and `KeeperSpells.kwd` records 0-3 are
`Sight Of Evil`, `Possession`, `Call To Arms`, `Create Imp` — all at exactly
`56 + index * stride`. `GlobalVariables.kwd` is *not* fixed-stride (its stored
size disagrees with its length) and `freedkii-kwd` rejects it rather than
mis-parsing it. There are eleven tables because the game does not open them by
name: its loader scans for `*.kwd`, so `EffectElements.kwd` — the 572 spawned
effect kinds that `Effects.kwd` composes — is a rule table like the rest.

Records are memory images of the editor's C++ objects: pointer fields hold
stale addresses that mean nothing in the file, so they are never interpreted.
`freedkii-kwd` exposes structure and names; three statistics fields inside a
creature record are now mapped (below).

Exe side, observed in `DKII.exe` (Ghidra 12.2, image base `0x400000`):

- `0x5538a0` builds the install's directory strings, including
  `"%sdata\editor\\"` (`0x6b1534`), `"%sdata\Save\\"`, `"%sdata\Text\\"` and
  the five `*.WAD` paths;
- `0x5370a0` enumerates `*.kwd` in that directory and builds a list of table
  names with the extension stripped;
- `0x537880` loads a map through `"%sMaps\\%s.kwd"`.

The per-table record parser was not located: the enumerator hands names to
`FUN_00528190`, which only frees a string, and the name list is later freed by
the engine destructor at `0x524270`, so the load path is indirect. The creature
fields were instead recovered by known-plaintext matching, which is stronger
than a guessed parser because it is falsifiable.

## Recovered: creature record fields

The published DK2 creature table gives health, melee damage and pay for every
creature. Matching those values against all 44 shipped `Creatures.kwd` records
found three fixed offsets where all thirteen Keeper creatures agree exactly:

| Field | Record offset | Type | Encoding |
| --- | --- | --- | --- |
| health | `0x0F0C` | `u16` | tenths (50 → `0x01F4` = 50.0) |
| melee damage | `0x0F14` | `u16` | tenths (3 → 30, 84 → 840) |
| payday wage | `0x0F1C` | `u16` | whole gold (500, 600, 750) |
| mana contribution | `0x0F18` | `u16` | 250 in all 44 rows |

Every one of the thirteen matches; no other offset pair does. The game stores
fixed-point tenths, so the vampire's 67 appears as 66.6 and the bile demon's 53
as 52.5 — the original's own truncation, not a transcription error.

`freedkii tables Data/editor --creatures` reads and prints these fields from the
user's copy, and `freedkii-core` uses the recovered health and damage values
for all thirteen Keeper creatures (`CreatureKind::base_hp`, `base_damage`,
`pay`). Movement is paced in turns, not seconds: `+0xF5` is reloaded with 10
and the tick runs once per game turn, so there is no per-second speed to
recover and `CreatureKind::move_cooldown` stays an abstraction. The
move tick itself is `FUN_0046dc00`: it decrements the thing's `+0xf5` and,
when that reaches zero, builds a step at `0x46e08f`..`0x46e09b` from the
nibble at `+0x51c` — 0x2000 when the nibble is zero and 0x400 when it is not,
so the non-default state moves at an eighth of the default — scales that step
by the sine/cosine tables at `0x6b59e8`/`0x6b61e8` (0x10000 is one unit),
offers the resulting vector to `0x4aa140`, and on a successful move reloads
`+0xf5` with 10 and writes the destination to `+0xe3`/`+0xe7`.

The unit is now pinned. `0x4aa140` takes the candidate position, shifts both
coordinates right by 12 (`sar 12`) before comparing them with the map size and
indexing the walkability grid, so positions are 12.12 with 0x1000 units per
tile, the same scale `0x446620` uses for the camera path. A 0x2000 step is
therefore two tiles and 0x400 is a quarter tile. What the step does is not a
per-tick velocity: the code subtracts it from the **target's** position along
the target's facing before the walkability test, then commits the point
through `0x4c70c0`, so it is the stand-off point the creature walks toward.
The counter reload of 10 is exact, and it counts **turns**, not seconds: the
move tick runs once per game turn, and a single-player turn is one session
pass with nothing pacing it, so its rate is the frame rate (see "what a game
turn is" in `docs/reversing-dkii-exe.md`). There is therefore no fixed
per-second speed to recover, and `CreatureKind::move_cooldown` stays FreeDKII's
own rather than converting a two-tile stand-off into a velocity.

A fifth field, the `u16` at `+0xF20`, is a rate the record dwarfs: 4096 for
the imp, fireflies and the fairy, 2048 for the goblin, dark elf, mistress,
salamander and the fast heroes, 1365 for the warlock, skeleton, vampire and
most knights, 1024 for the troll, giant and guard, and 682 for the bile demon
and stone knight — a clean 1, 1/2, 1/3, 1/4, 1/6 ladder in 12-bit fixed point,
so the editor is scaling some rate rather than a count. The chain out of the
record is proven: `FUN_0055f170` moves it to settings block `+0x1310`
(`0x55f2e5`/`0x55f2f2`, presence flag `+0x14C`) and `FUN_0048a150` copies it
to the creature definition at `+0x6a0`, divided by `game+0x40` and floored at
1 (`0x48a3b6`..`0x48a3e1`). It is the creature's **turn rate**: `FUN_004a96b0`
takes the angle from the thing to a point (`FUN_006500d4`), clamps the
creature's `+0x6a0` (masked to `0x7ff`) against the table value for that angle
and adds or subtracts it from the thing's facing word at `+0xf3`, so the unit
is 1/2048 of a turn per tick — an imp swings 1024 of 2048 (half a turn) a
tick, a bile demon 170. Its callers are the turning code (`0x44f01a`,
`0x44f3f7`, `0x453010` and the rest of that family), and `0x513483` clones it
with the definition. Nothing reads it for movement pacing, so
`CreatureKind::move_cooldown` stays FreeDKII's own: movement still walks in
four directions, while the port's facing vector and handler `49` use the
turn rate.

`freedkii-kwd` also reads the 36 action slots at `record+0x20 + 0x54*action`:
slot 0 is rejected, and an action is present when its name is nonempty and
terminated with a type byte in `1..=8`. `freedkii-core` keeps the pinned
presence masks for all 44 rows; `0x95` uses actions `0x1c` and `8`.

`+0xF12` is the creature's **threat**. The stat tables printed when the game
was current quote a Threat of 120 for the Bile Demon and 213 for the Black
Knight, and no other even offset of the record holds both numbers; the ladder
paces that table too — Imp 2, Warlock 20, Goblin 37, Skeleton 60, Mistress 107,
Bile Demon and Guard 120, Giant 160, Knight and Black Knight 213, Dark Angel
280, Horny 560. `freedkii-kwd`'s `creature_stats` test pins the column and the
two published numbers.

`+0xF10` is the creature's **fear**. It goes to definition `+0x696`
(`0x55f227`..`0x55f24f`, then `0x48a251`..`0x48a270`), as `+0xF12` goes to
`+0x698` and `+0xF1E` to `+0x69c` — the field family the executable's own
attribute setter `FUN_0048c7e0` writes, whose 32-entry jump table (`0x48c9e4`)
makes ids 1, 2, 3, 5 and 6 health (`+0x692`), fear (`+0x696`), threat
(`+0x698`), damage (`+0x69a`) and `+0x69c`. Id 5 is damage, not pay. Fear is
attribute 2 because the
manual names Fear, Threat and Health together, and because the column pins
itself: the triple (Imp 5, Bile Demon 300, Skeleton 30000) sits at exactly one
even offset of the record, 5 and 30000 are its minimum and maximum over all 44
rows, the two skeletons are the only rows at the maximum, and thirty-five of
the other forty-two rows sit within one of 5/2 of their threat, the ratio the
shipped table was built with before the designer overrode it.

`+0xF18` is the creature's **mana contribution**. Every shipped row holds 250,
and it is the only column of the record that holds 250 in all 44 of them. The
chain is complete: the row filler copies the word to settings `+0x1308` under
presence flag `+0x13c` (`0x55f3ec`/`0x55f3f9`), `0x48b1e0`..`0x48b1ee` copies it
to definition `+0x6a2`, the attribute setter's id 10 (`0x48c888`) writes the
same word, and the creature tick at `0x476600` pays the level-scaled value (row
10 of the `DAT_006cf048` grid) to the owner player's mana through `0x4b7c90`,
which clamps `player+0x82` to `[0, player+0xfee]`. `+0xfee` is the mana maximum:
`0x5006dd` sets it from `0x6dda54`, the global of variable 222
(`MAXIMUM_MANA_THRESHOLD`, 200000).

The tick that pays it (`0x4b7380`) works on fields the executable's own player
dump names: `+0xfe6` `ManaGainPerSecond`, `+0xfea` `BasicManaPerSecond`,
`+0xff2` `OneShotManaGain` (where creature contributions land), `+0xff6`
`OneShotManaLoss`, `+0xfda`/`+0xfde` `MaintainImpManaPerSecond` and
`MaintainTrapManaPerSecond`, and `+0xfee` `MaxMana`. It clamps the gross total
to the word at `0x6dda76` — variable **235**, setter `0x51138a`, 500 in the
shipped globals — and raises a converted creature's share by
`(variable 112 + 100) %`. Variable **112**'s setter `0x510e9f` writes the word
`0x6dd978` that `0x4767de` reads; its shipped value is 0, so `(0 + 100) %`
leaves the share unchanged and no shipped creature pays the bonus. The port has
no per-creature mana generation, so the field stays unused.

The executable consumes both fields. `FUN_0045d8f0` runs inside every
creature update, so once per tick. It returns early while `FUN_00487360`
(the sub-object message id at `+0x25d`) is `0xce`, `0xfc`, `0xfd` or
`0xfe`, or while the `ChickenTimer` word at `+0x44a` is nonzero. Otherwise
it rolls the creature's own `+0x517` into `+0x519`: it clears `+0x517`,
multiplies the saved word by `max(|dx|,|dy|)` against its owner player's
position pair at `+0xb43`, clamps that distance to 10 and divides by 10
(truncating). It then scales its definition threat (`+0x698`, level 1 raw,
otherwise `+0x105`*threat/100) and counts the nonzero slots across the
scratch word at `+0x4f5` and both eight-word lists at `+0x4f7`/`+0x507`;
an empty ring returns. `share = threat / count` (signed division) is
offered to each listed slot in scratch-then-slotwise order whose thing id
resolves, is class 0 and passes `FUN_00449e70` line of sight
`(level+0x9da, source+0x1a, target+0x1a, 0, 1)`. An accepted target gets
`share` added to its `+0x517` with 16-bit wraparound, and the source's id
goes to `+0x526` when the signed share beats the target's `+0x528`
threshold. No shipped writer raises that threshold above its zero value,
so in practice a positive share records the source.

`0x45b970` is only the signed share adder used by the shared area walk
(`0x4a9e20`) and not the per-tick roll: it adds its argument to `+0x517`
with the same wrap and updates `+0x526` when the signed share beats
`+0x528`. The shipped area/damage amounts (Tremor and Inferno's first pass)
are zero, so they add nothing.

`FUN_0045df40` compares the sampled `+0x519` with the level-scaled fear and
steps the panic byte at `+0x51b`. An early bit 15 of `+0x3e5` returns 0
without touching panic; the clamps reset it above 5 and cut it to 3 above
3 before the increment, so it can reach 4; a clock mismatch and the
never-set `+0x40000` immunity flag clear it and return 0. A sample above
fear increments, otherwise panic resets to 0. Finally a species whose
definition byte `+0x67e` is zero (only the Imp ships zero) runs
`FUN_0045ded0`: it scans only the two eight-word lists (not the scratch
slot), with no side, distance or line-of-sight test, and returns 1 when a
listed live thing's `+0x36e` type differs from the global Imp type, which
sets panic straight to 3. Both level curves live in the runtime-built
`DAT_006cf048` tables (`+0xf3` fear, `+0x105` threat, `+0xe1` health) and
are not in the file.

The owner position pair at `+0xb43`/`+0xb45` is that player's Dungeon Heart
tile: the game-level tick `0x500580` (and room path `0x4d0ddb`) scans the
player's rooms for room kind 5 holding object species `0xd` and calls
`0x4bbfe0` with the heart's tile. The port maps the human Keeper's side to
`World::heart_at` and a rival's to its `RivalKeeper::heart_at`; Good,
Neutral and wild sides have no Keeper heart and keep the record's
zero-initialised `(0, 0)` fallback. The record is one of seven and is
described in the reversing notes.

The port reads the shipped halves of the mechanism: every `Creatures.kwd`
row's fear (`+0xF10`) and threat (`+0xF12`) through
`CreatureKind::fear`/`threat` and `HeroKind::fear`/`threat`, and the level
ladders in `GlobalVariables.kwd` rows 2 and 3 through
`LevelCurves::fear_percent`/`threat_percent`. The original's `FUN_0045df40`
returns early unless the game clock equals the creature's `+0x3d6` stamp,
armed by the thing update at `0x475cb3` with `now + [0x6dd618] *
[0x6dda1c]`; both slots ship 4 and 120, so the period is 480 engine turns,
or 1440 port ticks at three ticks an engine turn. The port keeps that
1440-tick cadence but samples globally in `World::run_dread` instead of
only from the three brain-state handlers that call `0x45df40`.

`World::dread` now keeps `DreadState` per thing: `accumulated` (`+0x517`),
`sample` (`+0x519`) and `source` (`+0x526`), transient and not saved like
`combat_links`. `World::run_dread_broadcast` runs before the creature and
hero updates each tick and implements the roll, decay against the owner
heart, 17-slot occupancy, share division, line-of-sight check and wrapping
adder above; `add_dread_share` mirrors `0x45b970`. The port's stand-ins are
`line_is_clear` (tile Bresenham blocking rock and doors) for `0x449e70`,
and the four trap-reaction message ids plus a legacy saved `fear` countdown
for the trap-reaction skip; the new `chicken_timer` and `HeroKind::Chicken`
cover the ChickenTimer skip, and turned sides use
`effective_side`/`creature_side`. The `+0x528` threshold is modelled as its
shipped zero value: a positive share always records the source.
`World::run_dread_source_flee` runs right after `run_dread` on each sample and
implements the creature and hero branches of the source-based flee from
`+0x526` (`0x481fb2`..`0x482331`). It skips a possessed creature, a dead one,
one whose sample does not exceed its fear, `0xfc`, a full combat ring, and
`0xda` inside message 6. Otherwise it raises event 12 unconditionally
(`0x48209c`) and bumps `creatures_afraid` once per panic episode when
`panic` is at most 1, as a save/GUI summary with no condition reader.
Kind 22 keeps the source; every other path consumes it. Class-0 creature
and hero sources are cleared without fleeing. A live boulder, or a trap with
an armed `+0x10E` field (matched by tile and kind), within five tiles is
chased with five LCG attempts for a point away from it; an accepted message
1 and a walkable tile lead to point message 6 with `outer = 0xda` for a
creature. Heroes take the same path: an accepted message 1, the walkable
tile and message 6 with `outer = 0xda` are stored in the hero brain, the
chosen point is mirrored in `World::hero_flee_points`, and arriving posts
the saved outer message and clears both copies. The port's stand-in for the
original motion component is tile-by-tile stepping toward the point for
both creatures and heroes. Panic 3 still sends
a creature home and a hero to its gate on the fallback flight branch. Heroes
are broadcast sources and class-0 targets too, with `GOOD_PLAYER` as their
side. The creature's `fear` field is now only a legacy saved timer; the Fear
trap no longer sets it, and the dread comparison lives in `panic`. The
possessed-object/trap tail (`0x482343`) is
ported for its Fear trap branch and now also for live TurncoatTimer and
ChickenTimer fields: on a sample above the threshold with a live Fear trap
source or either timer nonzero, the possessed creature releases possession
(the effect type `0x15` clearing the owner's possession bit) and logs sound
cue `0x317`. The never-set fearless bit, the `+0xf1` byte and the `+0xf5`
countdown remain unmodelled; the `+0x3da` marker is tracked in
`MessageBrain::motion_reached_3da`. The recovered sub-tile helpers
in `motion.rs` reproduce `0x4C70C0`'s flags, `0x4CBAD0`'s endpoints,
`0x4CB600`'s progress and `0x46DA70`'s `0x200` arrival and stop bit.
`run_kind2_motion_handler_at` now runs the `06`, `07` and `09` bodies from
both passes: action-state 4 accepts early, an Imp rebuilds its endpoints,
the threshold updates the stop bit and marker, `07` checks the target
room through a scan-order anchor stand-in, and `09` counts down in
`kind2_wait` before tail-calling `06` or cancelling. Point posts populate
the 12.12 target union and endpoint state. `motion.rs` now carries the
route model: `MotionRoute` holds BFS waypoints, a 12.12 position, 16.16
remaining length, `0x4CB600` progress and per-tick `advance`, and
`velocity_for_move_cooldown` spreads a tile over the cooldown. Kind-2
world movement caches a `MotionRoute` per actor in `World::kind2_motion`
and advances its 12.12 sub-tile position every tick, syncing endpoints,
face and counters into `MessageBrain` and stopping only when the next
move would cross into the null route; tile steps remain the round-trip
arrival boundary for the handler fields.

`+0xF0E` is **health per chicken**: the
definition word `+0x694` that all four eating paths heal by, capped by the
missing health, and the Prima guide's `Health/Chicken` column (Bile Demon 200,
Knight 500, Troll 83, zero for the Imp, the Firefly, the undead, Horny and the
Stone Knight). The port keeps its own 0..100 hunger scale and clock, but now
uses the shipped hunger step (`Creatures.kwd` `+0x0F4E`): a kind with step 0
(the Imp, the undead and Horny) never hungers and never eats, and one chicken
sates a `step`th of the bar rounded up, so a full bar takes `step` chickens. It
heals by the health-per-chicken row rounded to whole points
(`CreatureKind::health_per_chicken`). `+0xF0A` is the **manufacturing rate**: filler `0x55f49e` stores it
in settings `+0x12fa` (flag `+0x128`), the definition copier divides it by the
level cadence (`game+0x40`, 4) into `definition+0x6bd` alongside the research
skill `+0xF08` -> `+0x6bb`, and the workshop tick `0x475e50` scales it by level
row 18 (125 % at level 2 up to 700 % at level 10, the same cells research
reads from row 17) and adds it to the room's point word. Bile Demon 50, Troll
60, Giant 150, Guard 30 and Fairy 20 are exactly the guide's MPs/sec column
times ten; Stone Knight 70 and Unique Troll/Unique Bile Demon (120/150) are the
other nonzero rows. The port applies the column the way the tick does: only
`CreatureKind::manufacturing_rate` reads it (Troll 15, Bile Demon 12, the word
over the cadence), a troll or bile demon on a workshop tile takes `Job::Manufacture`,
and `World::manufacturing` gains three times the rate scaled by row 18 every
second (`FUN_004b9560` adds it once per cadence, and the shipped cadence is 4
against 12 ticks a second). Every workshop feeds one pool because the core keeps
no room entities, and the points are saved as a `manufacturing` line (format 32). Traps have no recovered point
column, so they still cost only gold. `creature+0x11d` is not this value: it comes from record
`+0xEAC`, 327 in every row, and the physics dump calls it `AirFriction`.
`+0xF06` is the **training rate**: `0x55f476`/`0x55f483` take it to settings
`+0x12f6` behind flag `+0x120`, the copier divides it by the cadence into
`definition+0x6b9`, and the training tick `0x475f90` scales it by level row 16
(100 at every level) and stops once `thing+0x402` reaches variable 126's 4. The
guide's `EPs/sec (Train)` column is this word divided by ten on all 24 rows it
prints as 2, 3 or 4. Two gates sit ahead of the award: the level, and the
"may this creature work?" check `0x475f90` shares with `0x475ef0`
(`-ds:0x6dd9a5` against `[creature+0x2a]+0x7e`). The `+0xb3`/`+0xb4` counters
that follow the `0x457650` call pace only the walk and the sound, so the award
lands on every call that clears the gates, while the library tick `0x475ce0`
pays `0x4b9080` on every call with no gate at all. Read as a literal
per-second figure the training column would need a call period far slower than
the research column implies, so both keep their observed shapes; item 9 traces
the training handler to a once-per-update call, but the update period itself
stays open. The port pays each creature this quarter of its row word on every
training update (`CreatureKind::training_rate`), and keeps the shipped 8
(variable 179) for the separate digging award. A `.kwd` test pins all thirteen
Keeper kinds to their `+0xF06` rows.

A sweep of the record's whole stat block leaves three words unread. `+0xF02`
carries the bit-2 "immune to fear" flag, and no shipped row sets it, so there
is nothing to apply. `+0xF16` (definition `+0x61a`) is the percentage-shaped
100..273 column whose role is still open; `+0xF20` is 4096 in every row with no
recovered reader. The fourth non-reader, `+0xF22`, is now read: it reaches
`definition+0x6bf` and feeds the graveyard decompose meter. Everything else the
port reads: health `+0xF0C`, health per chicken `+0xF0E`, fear `+0xF10`, threat
`+0xF12`, damage `+0xF14`, mana contribution `+0xF18`, pay `+0xF1C`, gold
capacity `+0xF1E`, walk speed `+0xEB4`, hunger step `+0xF4E`, the
training/research/manufacturing trio `+0xF06`/`+0xF08`/`+0xF0A`, the three
spell rows at `+0xDC4`, the attack range and the record's name and glyph. So no
recovered, applicable creature statistic is left on the table; the open words
are open because their meaning or reader is unknown, not because the port
skipped a known effect.

The hatchery's chicken timer is recovered and wired to real birds: `FUN_004d2fc0`
sets room `+0x4d` to game setting slot 18 times the cadence (4),
`FUN_004d33d0` recomputes it on a resize as `(int)(setting / pow(tiles,
0.315477776)) * 4`, and `FUN_004d3000` lays a chicken whenever `+0x49 + +0x4d
<= now`, counting it in `+0x51`. Slot 18 is the global at `0x6dd614`; the
room init reads it at `0x4d2fd1`, the resize handler at `0x4d33d3`, and the
only writer is variable 18's setter stub at `0x510b1d`. The per-id setter
table routes by variable id minus 3, record ids reach the dispatcher
unchanged, and the stub at entry 15 writes slot 18, so `GlobalVariables.kwd`
record 18 feeds it: the shipped record carries 16 and no shipped level
overrides it. The old "two behind" reading took record 20's 25 for this
slot; record 20 writes slot 20 (`0x6dd61c`), which the dig path adds to the
owner's counter. `hatchery_generation_ticks`
carries the shipped arithmetic with `HATCHERY_BASE` = 16, and since the
chicken increment the port lays real birds on it: each Keeper's hatcheries
share one per-owner `+0x49` clock (the original keeps one per room and
gates laying twice: `[player + 0x1c1] < 0x6dd953` at `0x4d3726` — variable
86, shipped 12, counting live type-`0x9` things — and the room's coop
list `+0xe` against the counted `Chicken Coop` things (`0x23`) at
`0x4d373f`), live birds stop at the smaller of twice the owner's hatchery
tiles and the shipped per-side 12; the landing tile is a uniform pick
over the tiles free of creatures, heroes and birds (the original's
`0x4d3480` indexes its `0x44c330`-clear candidates with
`(rand % count) + 1` off a Numerical Recipes LCG — the port's generator
differs but the uniform structure matches), and a hungry creature walks to the nearest
bird of its own side on its own hatchery and eats it whole — one
`hunger_step`th of the bar plus `health_per_chicken` per bird, with
nothing served when no bird is on the tile. An unclaimed tile reads as
the human Keeper's, the way the library seats read it. Hunger still caps
at 100 and the starvation clock still bites.

The port's spell damage now comes from the shipped tables. `KeeperSpells.kwd`
byte `+0xF0` names the shot each keeper spell casts (Thunderbolt 21, Tremor 24,
Inferno 15, OneShotReaper 46), and the cast writes the spell's own amount into
the shot's `Data1` — so the number that reaches `FUN_004a33f0` and is
subtracted through `FUN_004a98b0` is the spell's, not the shot table's. The
table carries two pairs: `+0xD0` for a bare cast and `+0x114` when the click
names a creature. Thunderbolt is therefore 200 against a target (150 bare),
while Tremor and Inferno land on the floor and keep 5 and 100. OneShotReaper's
targeted pair is 0 because the original never offers the row, so the port keeps
its own 99. `Heal` uses the targeted 25000 and refuses while the clicked
creature is already full — `FUN_004b2a40`'s guard for a health-modifying shot.
The damage impact always passes `-Data1`; a heal instead reaches the `Modify
Health` row's own handler (slot 3 at `0x4a4a80`), which clamps `Data1` to the
target's missing health and calls `FUN_004a98b0` with the positive delta, so the
bar never overfills. The port mends the one creature standing on the clicked
tile, like the original, and a rival's creature there is not the player's to
heal; a cast that names no tile is refused rather than healing the whole
dungeon. The shot
table's own `+0x98` column still holds the damage a shot spawned without a
keeper spell applies (Fireball 50, Arrow 100). The two words at
`+0xac`/`+0xae` are a different thing entirely and nothing reads them at
runtime.

The impact now carries the four creature status timers: `armour_timer`,
`invulnerable_timer`, `on_fire_counter` and `on_fire_player`, plus the
`lightning_timer` reaction timer; all tick on creatures and heroes and
round-trip in save format 70. `take_damage` applies the recovered 128 scale,
freeze +32, armour -64, trap-victim brain message +128 and a Combat Pit
fighter's additive term `25 - 128` (variable 239 ships 20, scaled by
128/100); the Horny
`0x4000` change-immunity and `0x400000` damage-immunity flags are honoured.
`take_shot_damage` refuses damage under `InvulnerableTimer` and fires the
element-4 trigger at 20% health or below, setting ten turns and the shot
owner. Keeper spells, creature spells and traps pass their known shot
elements and test the target tile's authored `Terrain.kwd` code: the row's
`+0x190` dword, copied to definition `+0x17b`, has bit 7 clear except on
Water (row 4), which blocks ignition. The possessed bit of `+0x3e5` now
takes the same -64 through each creature's mirrored flag; the held/dying
bits, the vtable `+0x94` gate (`+0x3c6` being dragged) and the in-hand gate
are unreachable in the port's model because carried creatures leave the world
and the interface drags tiles, not creatures.

The `0x47bcf0` trap-enter adjustment, `0x489760` reaction (message, action
52/53, condition 15) and `0x47bd50` `0xfc`/`0xfe` chain are modelled.
`PrisonOwner` (`+0x3ca`) is modelled on creatures and heroes as a nonzero
room-owner token (`owner + 1` in the port, because the human Keeper's
owner id is zero): the `0x72` Prison handler and the `0x7f` torture
handler write it, the `01` clear runs when message 1 is active and
CombatPitFighter is clear, and the lightning and boulder gates test it
instead of the player-possession bit. The `0x7f` torture path uses an
occupied kind-8/`0x3d` Torture Chamber room object on the same tile and
raises creature event 8. Room-use handler `4c` now runs in both passes
with the exact room-kind switch recovered from `0x46d874`/`0x46d890`:
Treasury, Portal, Heart, Workshop, Torture Chamber and Temple, plus the
second-action writer that stores `RoomKind::second_action` (Heart `0x47`,
Prison `0x72`, Torture `0x7f`, Temple `0x65`) into `PrisonOwner`.
The room-use context uses the real tile owner, an 8-neighbour
same-room interior test and `grid_tile_has_room_thing` for tile
occupancy. Handler `d3` (`0x47c120`) resets the scale and delegates to
the shared `0x46d160` room-use body, including the `0x4000`
definition-bit branch. Portal messages `be`, `bf` and `c0`..`c3` run in both
passes: `be` clears words `+0x95`/`+0x97`/`+0x99`, records sound
`0xe0`, writes the position point, posts 1, and runs the documented
`0x451dd0` gates and optional `0x50` spawn with a `PortalHandlerContext`;
`bf` marks `Leaving` and posts point `c0` to the nearest portal by
squared room-centre distance, `c0` posts point `c1` with the room
centre shifted `+/-0x400`, `c1` and `c2` clear the purse and
`DeadBodyOnDestroy`, set `Job::Leaving` and queue the departure
condition/message counts, and `c3` starts job `0x2b` with its cadence
sound word. Departures raise condition `0x3f`, queue player message
`0x3d`, player record `0x13` and sound `0xdf` in `ScriptState`, and
write the portal block; heroes drop out during cleanup when `Leaving`.
The weighted portal wheel now advances the level LCG `game+0x15a0` and
picks modulo the last cumulative value. The `be` definition byte
`+0x771` is only known for Goblin (`0x16`), so other species suppress
the optional spawn instead of inventing a record mapping, and
`record_5d6` is a port default rather than a recovered per-record fact.
Combat
Pit handlers `86`..`89` run in both passes: `86` validates the pit tile
and posts `87`, `87` clears reach bits 17/18, sets
`CombatPitFighter`, posts `88` and records `PrisonOwner`, `88` starts
job `0x2c` at the level cap and otherwise posts point `88` flag `0xe8`,
and `89` starts job `0x23` under the think limit or posts `87` and
advances the room-event timer afterwards. The handlers use documented
context structs because the exact room-instance entity list and
per-creature lair/room mapping are not modelled. Trap-entry `0xce`,
timeout `0xfc`/`0xfd`, failure `0xfe`, the `0x47f92f` reset and the
`0x47f290`/`0x47f4c0`/`0x473800` event timers are also modelled in
`MessageBrain` and both creature/hero passes. The timeout waits the
creature record's `+0xed0` delay in port ticks, then records the
type-`0x65` spawn when the tile accepts it or starts action 53 and posts
`0xfe` on failure, clearing `PrisonOwner`; `trap_spawn_*` fields still
stand in for spawned world objects, and `run_trap_attack_handler` is the
documented `0x47bd90` stand-in. The
cleanups `82` and `84` clear the creature scratch words at
`+0x64`/`+0x66`/`+0x68`, and `82` also cancels an active job other than
`0x15`. Heroes carry the same `7f`/`82`/`84` torture
handlers. Handler `85` now runs in both passes: it selects a free kind
8/`0x3d` station within the shifted distance, records `PrisonOwner`,
starts job `0x24`/`0x25`, sets the kind-8 scratch word, runs the
facing/stride/animation tail from connected chamber tiles, handles the
chair `0x80000` flag, and posts `0x7f`. Handler `80` runs in both
passes: it restores the saved `brain+0xab` facing unless `0xff`, gates
on action slot `0x11`, selects a free station, reapplies the point and
indoor obstacle/chair tail, records `PrisonOwner` and starts job
`0x24`/`0x25`. Torture station order follows the room object chain
(reverse spawn), the `[0x749804]` wheel-table flag defaults false, the
`0x80`/`0x85` busy test matches message `0x80`/`0x85` occupants, and
`80`/`85` now scope stations to the tile's connected room like `7c`
and `7f`.
Handlers `48`/`49` run from the creature pass and `95`..`9b` from both
passes: `98` selects an owned Treasury or
intact Heart using a per-room GoldTally reconciled from the pooled gold
(deficits filled in scan order, excess trimmed in reverse) and
tile-granular points, `99` turns and posts `9a`, `9a` moves the current
room's tally into the purse (capped by the capacity table or hero curve),
queues the `47` owner shortfall/stranded manager event and `ca` sound
cue on `ScriptState`, and clears the countdown on a full removal, and `9b`
gates on `World.steal_gold_enabled` (default false) before starting
`0x39`/`0x23`. `4d9e80` free-tile selection remains approximated by the
first room tile. The creature and hero loops post message 1 whenever any
decoded per-message handler returns 0, as `0x471e90` does, so no-op
rows, `c7`, `fb`'s 31st call, cleanup, failed tile tests and ally paths
all return to message 1. Heroes carry the reaction brain, message
health cost, lightning timer, movement mode, `PrisonOwner` and the full
action block, including actions 52/53 and the `0xfc` damage tail that
posts `0xfe`.
`OnFireCounter` expiry visuals/audio remain recorded but not modelled.
There is still no generic shot object or class-2/class-4 target layer in the
port.

The Casino's own room object has no gold rule. Its descriptor row is kind
`0xf` in the packed table at `0x693ddb` (stride `0x29`): init `0x4cc380`,
tick `0x4cc3a0`, constant `0x8e`. `FUN_004cc3a0` runs every
`12 * player+8` ticks, picks a random room tile and spawns the gambling
object, then moves the gamblers (job `0x96`) through the mode switch; the
mode-switch branch pushes `-settings[272] * 4` or `-settings[273] * 4` per
creature through `FUN_004cd1d0`. That call resolves the room's placement tile
and finds the player there: a positive amount credits the player's treasury
(`FUN_004938c0`), a negative one is charged to that treasury first and then to
the creature's owner (`FUN_004b0f10`). The job `FUN_00475ab0` takes a wager
from the creature's own purse and calls the big win on an LCG remainder of 42
(the odds are `1/settings[278]` or `1/settings[279]`, not a fixed one in 42).
The follow-up `FUN_004ccd60` removes `min(winnings * 25 / 100, purse)` from the purse through
`FUN_00483460` and drops `min(purse, winnings / 4)` as one to three piles. The
direction of that deduction is recovered but its meaning (win, rake or spilled
coins) is not, so nothing in the port depends on it. Settings 272..282 do not
ship in this install, so the port keeps the manual's flat
one-gold-per-forty-ticks-per-tile as a documented stand-in and does not claim
it as the original rule.

`FUN_00483da0` is the thing-message handler, not an action dispatcher: the
virtual dispatcher at `0x4b7220` calls it with the message object and payload.
Five ids leave early (0x4c, 0x65, 0xbe return; 0xce and 0xfc take the
`0x484208` tail), and everything else either posts a follow-up message or runs
the continuation at `0x483ff3`, which faces the creature, builds its movement
vector, serves a pending casino payout or plays the hit effect, and then
subtracts `definition+0x61a`. The creature's current room (`+0x3b8`, the same
pointer the casino's `FUN_004cd1d0` uses to find the placement tile) selects a
shorter path when it belongs to the payload's player: kind 0xc — 12 in the
shipped ordering, the Torture Chamber — subtracts the same field and returns
without the facing, vector and effect.

So the field is not torture-specific: `Creatures.kwd` `+0xF16` is the
message health cost table, 1-based across the 44 shipped rows (100..273).
The `0xce`/`0xfc` tail `0x484208` applies `-word[record+0x61a]` through
`0x4a98b0`, so entering those messages costs health at the current damage
factors. `creature_record_message_cost` reads the table; accepted `0xce` or
`0xfc` reactions (trap effects, lightning hits, boulder hits) apply it for
creatures and heroes, while `0xfd`/`0xfe` cost nothing. Torture health loss
is now applied by state-15 think from the record's `+0x107f` signed delta.

The creature health entrance is ported too. `Creature::take_damage` is
`FUN_004a98b0` for a creature: the amount is scaled by 128/128 and by 160/128
while the creature is frozen (`Creature::frozen`, the port's `FreezeTimer`, set
by the freeze trap instead of the old reuse of `stun`), a creature already at
zero takes nothing, the result is clamped at zero so overkill is not carried,
and the positive cap is the definition's health: the exe multiplies it by
`settings+0xe1+2*level`, a table that initialises to 100 and whose only writer
is trigger action 65, which no shipped map uses, so `Creature::max_hp` is flat
across levels. Damage is the same: `FUN_00483bc0` scales `def+0x69a` by
`settings+0x129+2*level`, also 100, so `Creature::damage` is flat - a level does
not change a creature's stats at all, including for heroes placed at a level.
The level-up
now keeps the health fraction the way `0x483630` does — `Creature::add_xp` takes
`floor(hp * 4096 / max_hp_at(level))` and repays it against the new level's
maximum, truncating again — and demotion needs nothing, because the exe's own
level-down `0x4834b0` recomputes its ratio against the old maximum, cancels, and
leaves health where it was. Experience follows `0x4501b0`: the counter at
`+0x3fe` levels the creature **once** when it reaches the definition's `+0x6b5`
threshold (scaled by a second table at block `+0x1b9`) and is then zeroed, so
surplus is discarded and a big grant is never worth two levels. The threshold is
shipped data, not a stand-in: every `Creatures.kwd` row carries 3000 at `0x0F00`,
which the copier `FUN_0048a150` lands in `+0x6b5`, and the level multiplier at
block `+0x1b9` is 100, so it is 3000 at every level — the port uses that value.
The training room itself stops at `TRAINING_ROOM_MAX_EXPERIENCE_LEVEL`
(variable id 126, global 4), and the port reads it from the level's variables at
load (`World::training_max_level`, `configure_training_cap`) instead of holding
the shipped 4, so a `Variables.kld` that raises or lowers it moves the cap with
it. No shipped level table overrides either rule: 126 is 4 and 179 is 8 in the
globals and absent from every `Variables.kld`, which `real_install` checks. Levels above the cap come from the combat pit, an experience-granting object
or the Increase Level spell. The port enforces the cap and no longer hands out
experience to creatures that are not standing in a room; the combat pit keeps
training past it, as the original does.

The *grants* now follow the evidence instead of the port's own numbers. The
original's only positive source is the settings word the nine work-room handlers
hand to `0x4501b0`; damaging or killing a creature never touches `+0x3fe`, and
the penalty variable is 0, so nothing else pays. FreeDKII therefore grants
experience only from work rooms — eight per tick, because the action table's
initialiser gives all nine paying actions a duration of 0 while the actions
that do not pay carry real durations — and pays **nothing** for a hit or a
kill; the damage- and kill-based amounts it used to add are gone. Combat
itself is ported: every hit that reaches a creature — a hero's blow, a
sentry bolt, a trap's blast, a magic door's fireball, hunger and a slap —
goes through `take_damage`, as the exe's 72 call sites funnel into the one
function. The port now applies every recovered factor: armour, possession,
the trap victim's doubling and the Combat Pit's additive `25 - 128` term.
The level-scaled heal cap is the creature's own `max_hp()`.

The runtime creature's own fields are named as well: `FUN_00488270` prints 164 of
them and the executable ships the format strings that name each one, so the block
from `+0x235` to `+0x4ed` is no longer anonymous. Two of the fields are flag
dwords (`+0x3e5`, `+0x3e9`) broken out bit by bit, and the rest are values —
`+0x402` Level, `+0x3fe` ExperiencePoints, `+0x3fa` GoldHeld, `+0x3f8`
AttackingId, `+0x458` SpeedChangeTimer and the timers around it, `+0x462` Flags,
`+0x4d2` Scale. The reversing notes carry the whole table. It also names bits the
script actions already write: the flags byte of `Create Creature` sets
`+0x3e9` bit 7 (`DestroysRooms`) and bit 9 (`DieInstantly`) through its own
two setters, so those two bits of the parameter are no longer opaque.

The same fixed layout covers the good creatures, so the heroes take their base
statistics from their own records with no new field mapping:

| hero | record | health | damage |
| --- | --- | --- | --- |
| Knight | 13 | 400 | 40 |
| Dwarf | 14 | 100 | 13 |
| Giant | 15 | 400 | 45 |
| Wizard | 16 | 150 | 17 |
| Elven Archer | 17 | 100 | 14 |
| Thief | 18 | 150 | 23 |
| Monk | 19 | 250 | 15 |
| Fairy | 20 | 150 | 22 |
| Black Knight | 22 | 400 | 40 |
| Guard | 25 | 300 | 40 |

The named lords (`Prince Tristran`, `King Reginald`, `Lord Of The Land`, …)
and the `Unique` variants each have their own record too, but `freedkii-level`
still folds them into the closest hero type, so they keep that type's values
except for immunity, where `World::hero_record_flags` resolves their exact
`hero_species` id. The Chicken spell's form has no `Creatures.kwd` record and
keeps the port's own 120 health. The Chicken and Turncoat spells now use timed
effects instead of the old permanent conversion: Chicken keeps the hero's
stats and restores its original kind when the timer expires, while Turncoat
sets the timer and caster and the target fights for that side until expiry.
Durations of 90/60 s and 40/25 s (targeted/bare) come from the two
spell-definition tier fields. The immunity checks read definition `+0x686`,
which `0x48ba92` fills from `Creatures.kwd` `+0xEFC`: bit 9 (`0x200`) resists
Turncoat (`0x4a54b1` tests `dh,2`) and bit 17 (`0x20000`) resists Chicken
(`0x4a5217`). Among the Keeper rows only Horny carries either bit; the hero
rows add Prince Tristran, King Reginald, Prince Felix, Stone Knight, Lord Of
The Land, Prince Balder and Horny, and Chicken also checks Unique Firefly and
Unique Rogue. The port now carries the full 44-word table, and the `boss`
flag is no longer a blanket immunity (the shipped named-lord rows set the
bits themselves). A hero's Turncoat attacks the nearest non-allied hero;
creature targeting and dread side checks use the effective side. Chicken
expiry posts message 1 and then clears the render animation byte at
`creature+0xf1` (`0x486449`); that byte is the embedded sprite object's
`+0xad` pose id, so the port omits the clear with the visual animation
layer. Turncoat expiry only decrements the timer: it leaves
`TurncoatPlayer` stale and posts no message, and the port now matches that.
Turncoat's cast handler posts message 1 when the active state kind is
`0x16`; the creature path matches, while the split hero path has no brain.
The retail test
`crates/freedkii-kwd/tests/creature_stats.rs` reads the shipped table and
asserts every one of these values against the core constants, so the two
cannot drift.

Heroes placed by a retail map fight with these values scaled only by their
placed level and the difficulty. The **generated** campaign, whose waves and
counts are FreeDKII's own rather than the original's trigger-authored ones,
uses 20% of the health and 15% of the damage
(`GENERATED_HERO_HP_PERCENT`, `GENERATED_HERO_DAMAGE_PERCENT`); the pinned
winning and losing paths are tuned around that, and the difference is recorded
here rather than hidden in a constant.

## Verified: the game's own rule tables

`Data/editor/*.kwd` are the editor's entity tables and contain the names and
GUI asset paths of every creature, room, door, spell, object and effect
(`Treasury`, `ROOM_TREASURE`, `gui\rooms\treasury`, `CREATURE_BILE_DEMON`,
`Bile_Demon-Walk`, …). `Data/editor/maps/` holds 337 files covering the
shipped levels (`*.kwd` level metadata, `*Map.kld` tiles, `*Things.kld`,
`*Players.kld`, `*Triggers.kld`, `*Variables.kld`). The variables table also
has a global companion, `Data/editor/GlobalVariables.kwd`.

## Verified: `.kld` level maps

`Data/editor/maps` holds 56 terrain maps (`*Map.kld`) plus the sibling
`Things`, `Players`, `Triggers` and `Variables` layers. The terrain layer is
fully decoded and drives `freedkii play`/`gui` whenever the retail data is
available.

```text
0x00  u32  record id            100
0x04  u32  version              4
0x08  u32  file size            equals the byte length
0x0C  u32  record id + 1        101
0x10  u32  extra header size    8   (the two dimension words)
0x14  u32  width in tiles
0x18  u32  height in tiles
0x1C  u32  width * height * 4
0x20  u32  payload size         equals the byte length minus 0x24
0x24       width * height tiles, 4 bytes each
```

`0x24 + width * height * 4 == len` holds for all 56 maps, with sizes from
30x38 (`level1`) to 121x66 (`Level9`) and 120x103 (`Level15a`).

Each tile is four single bytes: terrain, ownership flags, a value byte and a
variant byte (the last is always 1). The terrain byte is the `Terrain.kwd`
record index **plus one**:

- the border of every map is terrain `30`, and it is exactly the perimeter,
  `2*(w+h)-4` tiles, in all 56 maps — `Terrain.kwd` record 29, *Edge of Map*;
- the empty fill is terrain `1` — record 0, *Impenetrable Rock*;
- the heart chamber is a 5x5 block of terrain `14` — record 13, *Dungeon Heart*
  — ringed by terrain `9` (*Reinforced Wall*) and floored with terrain `8`
  (*Claimed Path*);
- portals are terrain `12` and their counts are always multiples of nine, i.e.
  a 3x3 portal: 9, 18, 27, 54, 63 across the campaign.

Reading the byte as a direct index instead would make the border a mana vault,
the fill diggable rock and the heart a library, so the offset is a measurement
rather than a guess.

Some maps contain more than one heart-shaped block, so the loader picks the
heart tile with the fullest 5x5 neighbourhood, tie-broken by surrounding
reinforced wall. A few maps put no gate in the terrain layer; those get one at
the walkable tile farthest from the heart.

Water (code 4) and lava (5) are their own tiles and block walking creatures;
the maps' wooden (17), stone (26) and hero stone (36) bridge terrains stay
walkable, and across the campaign these are 7,616 water, 4,309 lava and 255
bridge tiles. The Keeper can lay new bridges: the Wooden Bridge room
(`Rooms.kwd` record 8, 200 gold a tile) spans water only and the Stone Bridge
(record 17, 500 gold) spans water or lava. Each built tile remembers the hazard
beneath it, so selling the bridge puts the water or lava back. Bridges are not
in a level's room list; `room_available` offers them whenever the Keeper can
pay. The save format is 31, adding a `bridges` line of position and underlay.

Heroes in FreeDKII cannot dig or build bridges, while the original expects imps
to open the route to the hero gate. When a loaded gate is sealed by rock,
water or lava the loader carves **the cheapest corridor** (fewest blocking
tiles, weighted shortest path) from the gate to the heart, so no shipped map
is unwinnable. Only the corridor's tiles change, so the rest of a sea or lava
river still blocks. This adaptation is the one place the loaded level differs
from the shipped bytes.

`freedkii-level` exposes the parser, the terrain-name table, the code-to-tile
mapping, level lookup (case-insensitive, first part of split missions such as
`Level6a` and `level11A`) and the world construction. `DK2_DATA` enables three
real-install tests: one parses every shipped map and checks the perimeter
invariant, one loads all twenty campaign levels and flood-fills from the gate
to the heart the way a hero walks, and one checks the authored starting state
(level 1's four imps, no gold and 100 mana; level 2's 16000 gold and no mana;
placed creatures in bounds on every level).

## Recovered: `.kld` Things and Players

Every sibling layer uses the same container:

```text
0x00  u32  signature            190 Things, 180 Players
0x04  u32  byte size            4
0x08  u32  file size            equals the byte length
0x0C  u32  signature + 1
0x10  u32  extra header size    28
0x14  u32  item count
0x18  u32  version              1
0x1C  u64  created timestamp
0x24  u64  modified timestamp
0x30  u32  signature + 2
0x34  u32  content size         content_start + content_size == file size
0x38       content
```

`Things.kld` is a stream of `type u32`, `size u32`, payload. The shipped sizes
pin every layout: object 24, trap 16, door 20, action point 56, neutral
creature 24, good creature 32, Keeper creature 28, hero party 555, dead body
16, effect generator 36, room 20, camera 0 (type only). Across all 56 shipped
maps the record kinds in use are 194..201 and 203/204 (440 objects, 792 traps,
766 doors, 972 action points, 237 neutral creatures, 902 good creatures, 563
Keeper creatures, 192 hero parties, one effect generator and 242 rooms); no
map authors a 202 dead body. Corpses are runtime state, so there is nothing to
stage for them from the things layer.

| Type | Record | Layout |
| --- | --- | --- |
| 194 | object | x, y, unused, keeper spell, money, trigger, object id, player id |
| 195 | trap | x, y, unused, shots, trap id, player id, unused |
| 196 | door | x, y, unused, trigger, door id, player id, flag, unused[3] |
| 197 | action point | start x/y, end x/y, wait, flags, trigger, id, next id, name[32] |
| 198 | neutral creature | x, y, z, gold, level, flags, health, trigger, creature id, wander |
| 199 | good creature | x, y, z, gold, level, flags, objective point, health, trigger, objective player, objective, creature id, wander, party, flag |
| 200 | Keeper creature | x, y, z, gold, level, flags, health, objective player, trigger, creature id, player id |
| 201 | hero party | name[32], trigger, id, unused[8], 16 members of 32 bytes |
| 202 | dead body | x, y, z, gold, creature id, player id |
| 203 | effect generator | x, y, unused[2], width, height, effects[4], frequency, id, pad[6] |
| 204 | room | x, y, unused[2], width/height words, health, room type, player id |
| 205 | camera | bookmark only |

Every authored door and trap the core models becomes world state, keeping the
player that owns it. All eight `Doors.kwd` rows are modelled: wooden (1),
steel (2), braced (3), magic (4), secret (5), barricade (6), hero barricade
(7) and hero portcullis (8). All eleven `Traps.kwd` rows the maps use are
modelled too: a trap record (1 gas, 2 boulder, 3 sentry, 4 alarm, 5
fireburst, 6 lightning, 7 freeze, 8 fear, 9 trigger, 10 spike, 11 guard
post) is laid with the same owner and keeps the `shots` byte as authored
metadata; the trap tick ignores that byte. Rows 14 and 15 are the good
side's own sentry and alarm and stage as those models under its
ownership. Across the campaign's maps this stages 566 doors (237
wooden, 71 steel, 49 braced, 15 magic, 4 secret, 41 barricade, 112 hero
barricade, 37 hero portcullis) and 573 traps: 57 gas, 34 boulder, 319
sentry, 14 alarm, 1 fireburst, 33 lightning, 40 spike, 37 freeze, 25 fear,
9 trigger and 4 guard post records.

Record 198 is a free-roaming creature: the map names its id, level, health and
plot, but no owner. Every campaign realm from the fifth authors some — 88 in
all, the twelfth realm alone 19 skeletons — and the core now stages 86 of them
as the neutral player's creatures, wild units that fight heroes and Keeper
creatures alike through the rival pass but have no heart, no wages and no
economy. Two Fairy records (the fourteenth and nineteenth realms) use a
hero-only id, which has no monster type in the core, so they are left out
rather than turned into a different creature. The record's `wander` byte and
the neutral rooms the maps paint are not used yet.

A hero's record also carries the author's gold. The manual's *Hero Bounty*
(section 7.6.1.4) says "certain enemy creatures and heroes carry far more
cash on them", so that purse is added to the kind's own bounty and collected
when the hero falls: 4393 gold on the first maps' 79 good-creature records and
7797 on their 187 hero-party members, 12190 in all once the party rosters are
folded into the placed heroes. A hero party is spawned by its trigger with
the same purse, so a party that arrives mid-level still brings it. The 51 authored Keeper-creature records with gold are decoded but
left unstaged: the manual documents enemy purses and payday wages, not what a
Keeper creature drops when it falls, so the value is not guessed at.

The `Things` layer also places loose gold. `Objects.kwd` rows 1-3 (`Gold`,
`Gold Bag`, `Gold Pile 1`) store the pile's gold in the record's money
field, and the first map of every campaign realm together places 77 piles
worth 43,700 gold (all 56 shipped maps place 81 worth 46,802). A pile lies
on the floor tile the author painted until an imp reaches it; the whole
amount then goes to the treasury, as if the imp had carried it in.

The `Special [ ... ]` object rows 117 to 129 are staged where the author
painted them — 180 across the 56 shipped maps. Clicking one runs the recovered
body of `FUN_0049aee0` and removes it. Increase Level, Increase Gold, Mana
Boost, Stun Imps, Receive Imps, Make Happy, Make Unhappy, Heal All, Make Safe
and Destroy Walls have effects here; Reveal Map is a no-op because FreeDKII has
no fog of war. Walls carry the shipped `Terrain.kwd` health, and the two wall
objects use the recovered bodies: Make Safe tops every wall beside the
player's own ground up to its terrain maximum, Destroy Walls brings down every
Reinforced Wall outside the player's ground. Kill Creatures takes the creature
standing on the clicked object's tile; it kills a rival's creature and spares
the player's own. Locate Hidden Land marks its map overlay, which
this port does not have. Increase Gold spends the level's variable-27 budget
(10000 shipped, 50000 in Level17) topping owned Treasury rooms up to
`tiles × 3000` (slot 24) and `slot 25 << 4` for an intact Heart, where slot
25 (`0x6dd630`) is variable 178, setter `0x51113a`, shipped 1000 and
overridden by no level, so the Heart adds 16000. Any budget left over is
dropped as a loose gold pile at the special's tile, the `0x449c50` path.
Because the port pools a Keeper's gold, it caps the top-up against the
summed owned Treasury and intact Heart capacity minus the pool rather than
each room's `GoldTally`. (Job `0x1d` still uses slot 24 for its `16 × 3000`
Heart cap.) Stun Imps holds the
enemy imp's stun timer for ten seconds in place of job `0xce`, and Receive Imps reuses the
temple's ten level-5 arrivals (variable 188). All nine placed `Spell Book` objects
(`Objects.kwd` record 3) are staged where the author painted them, on
`Hopping` (eight) and `Secret3` (one). Each book's object record carries the
1-based `KeeperSpells.kwd` row it teaches — the shipped rows are 1 (`Sight Of
Evil`), 2 (`Possession`), 6 (`Thunderbolt`), 9 (`Inferno`) and 11 (`Chicken`).
A Hand click makes that spell available and removes the book, the same click
policy the other pickups follow; every row the books name is modelled now,
`Possession` included. The original
picks books up through the hand and marks them learned without a magnitude of
their own, so no invented cost or rule is added.

A Thief hero goes for that loose gold before the Keeper's heart. The third
realm's own briefing introduces him as the creature who "will ever try to
steal your gold right from where you've stored it in your Treasuries", and
the port has no roomful of chests — its bank is a number — so the piles the
map exposes as things are what he carries off, at each pile's authored
amount. The theft is behaviour only: the executable's top condition layer
answers every `Creature Steals` record with 0 (see the condition table), so
no shipped chain ever observes it, and the core leaves condition 13 false to
match.

The crate rows are staged, because the row itself says what the crate holds:
`Crate Spike` (43), `Crate Gas` (40), `Crate Fear` (37) and `Crate Sentry`
(42) are the ones the maps use, with alarm (5), boulder (36), fireburst (38),
freeze (39), lightning (41) and trigger (44) mapping the same way, and the
door crates wooden (52), steel (53), braced (54), magic (55), barricade (56)
and secret (57). The first map of every realm places 49 crates (all 56
shipped maps place 87). A crate lies on the floor until an imp reaches it,
then waits in the workshop as one free placement: `place_trap` and
`place_door` spend a hauled crate before they charge gold. The original's
own delivery path is not recovered; this reuses the imp abstraction the
loose gold uses, but the contents come from the row's name, not from an
invented magnitude.

Trap costs are the manual's table: 600 gas, 1500 boulder, 1000 sentry, 500
alarm, 6000 fireburst, 3000 lightning, 750 spike, 1500 freeze, 750 fear,
300 trigger and 300 guard post. The
shipped table agrees row for row: the `u16` at `Traps.kwd +0x1F2` holds
exactly those numbers, and `Doors.kwd`'s `u16` price at `0x22E` holds 500,
1500, 1000, 6000, 3000, 400 and 1500 for the eight door rows.
`freedkii-kwd`'s `building_costs` test pins every room, trap and door row
against the files, and `spell_costs` pins the thirteen keeper spells to
`KeeperSpells.kwd +0x11C`, so the shop's prices are the shipped ones and
cannot drift.
A sentry sees three tiles (Manhattan), fires one bolt at the nearest
intruder for 50 damage, and recharges for the shipped 24 engine turns
(six seconds) between shots; its `shots` byte is authored metadata, not
a charge count.

A trap's damage is no longer FreeDKII's own scale. `Traps.kwd` names a shot
at `+0x20D`; the trap copier `0x566410` moves it to definition `+0x2B5`, the
object builder `0x4A0E56` stores it in the trap's settings at `+0xBB`, and the
firing routine `0x49E400` spawns that `Shots.kwd` row through `0x4ADC30`.
The shipped column names each trap's own row, and the port takes the row's
`+0x98` damage: 50 spike, 25 lightning, 50 gas, 50 fireburst, 5 alarm, 50
for the sentry's `Cannon Ball`, 12 for the `Freeze Trap Shot`. The boulder,
fear and trigger rows carry 0; the boulder trap's shot is only a spawner. Its
impact slot 22 handler `0x4A5AF0` creates `Objects.kwd` row 73 (`Boulder`),
gives it global 157 (4000) health, a roll duration of global 158 (4915) over
the game rate 4, and a direction from the tile-arrow tables.

The crush is recovered. The spawner looks up the thing on the impact tile and
destroys it outright (`0x44C1C0(thing, 3, ..)` then vtable `+0x20`), so a
boulder landing on something is a kill rather than a damage number. It then
`SetState(0x11)` at `0x4A5CBE`, putting the object in state 17: `0x495F40`
dispatches `StateId` through 20-byte entries at `0x6CFA04` (built by
`0x4956F0`), and handler `0x4983D0` advances and collides it. The collision
`0x4979B0` skips a victim whose current message is `0x4c`/`0xfd` or that is
dying, then deals `min(level-scaled max health / 2, health - wear)` through
the trap damage context and adds the health actually lost to the boulder's
wear `+0x155`. A surviving victim takes reaction `0xfd` unless its previous
message row has group 1 or its `PrisonOwner` is nonzero (creatures only;
the port reads the recovered field rather than player possession). The
boulder destroys itself once wear reaches its
`+0x40` health, so its 4000 lasts several hits. The earlier
`+0x13C`/`+0x140` sweep (`0x4A3570`) belongs to a different object class and
stays unused.

The rest of the tick is two helpers. `0x497E70` moves the boulder 1228 world
units per tick (variable 158's 4915 over the game rate 4), scaled by variable
160 (50) so that wear drags it down to half speed at the break; a step crosses
at most to the next tile centre, `0x4970B0` reports each crossing and one of
`0x497610`/`0x497440`/`0x4977E0`/`0x497270` turns it, but only where
`0x44C760` says the cell ahead is blocked - both perpendicular neighbours open
reverses it, one open turns into it, neither open picks a perpendicular at
random. After moving it shoves every thing within three tiles through
`0x4A9E20`: that counts the accepted warring, line-of-sight-clear things,
splits 701
(variable 161) by that count, and calls `0x45B970` with the share on each,
accumulating on `+0x517` and recording the boulder's id at `+0x526`.
The port models the accepted set as live creatures and heroes at war with
and not allied to the owner, so non-thing objects in the original set are
not yet targets. `0x498110`
wears it by `health/10` on water, `health/6` on lava and `health/3` at the
centre of a Portal, Temple or Combat Pit (the occupant classes 3, `0xD` and
`0x10`; a room's kind is its `Rooms.kwd` row + 1), so 4000 health lasts ten,
seven and four ticks respectively.

The port resolves a boulder trap on its own tile, which is exactly the spawn
crush, and then models the roll as `RollingBoulder` in `World::run_boulders`:
1228 units a tick slowing with the wear, half maximum health on contact
(through the trap damage context with the `0xfd` reaction and message cost),
wear by health actually lost, ground wear on water/lava/those three room
kinds, and the break at 4000. Four choices are the port's own, and the code
says so: the roll uses four directions instead of eight (the spawn aim rounds
to the dominant axis, and a victim on the trap tile itself leaves no aim, so
it starts east); a door
tile blocks, since the port has no open/closed door state; when no lane at all
is open the boulder shatters rather than choosing a random perpendicular; and
the three-tile shove is modelled as the recovered dread share (701 split by
the accepted warring things, source recorded as a boulder id) while the
original's immediate force and knock-back component is not. The boulder
records a transient id on first appearance and the dread/source-flee code
resolves live boulders by it. Both the native window and the PNG/terminal
renderer draw the boulder at its fixed-point position between tile centres,
so the roll is visible as it crosses the map.

A guard post has no shot
(the byte is 0). The
`freedkii-kwd` `building_costs` test pins every trap's byte and damage to
the files.

The Lightning trap follows the block at `0x4a60e0`: records 21 and 28 skip
it entirely, water doubles the 25-point base, the hit goes through the trap
damage context, `lightning_timer` is set to 20 engine turns (60 port ticks),
and `0xfc` is posted unless the target is already in active kind `0x17`
(Cyclone), is health-change immune or is possessed. Mistress and Fairy
Lightning hits use the same reaction and timer.

A freeze trap senses intruders within one tile and catches everyone in that
3x3 blast for ten seconds: they can neither move nor fight, and an intruder
already at or below a quarter of its health shatters outright. The Fear
trap's shot 25 has a no-op impact handler (`0x6172d0`), so it applies no
direct status; its armed `+0x10E` dread field is the whole fear pressure,
which reaches the dread sample as event 12 and the source-based flee. The
manual gives neither a radius nor a duration, so freeze's are FreeDKII's own
scale; the freeze trap's 12 damage is the `Freeze Trap Shot` row's. The
recovered trap tick also arms a lingering dread field for every fired trap
whose `Traps.kwd +0x1D0` duration and `+0x1EA` amount are nonzero: the
recovered amount/radius rows are Fear 600 over 4 tiles, Fireburst 185 over
2, Sentry 74 over 6, Gas/Lightning/Spike 74, Freeze 37, and the rest none,
with the non-behavior-1 rows using the fixed 5-tile radius. Each tick the
field counts opposing live things inside the outer strict squared radius
with a clear line, splits the amount by that count, and applies the share
inside the inner `radius - 1` strict radius, recording `DreadSource::Trap`.
The port keeps these fields in `trap_dread_fields` after a trap fires; since
`+0x10E` has no clearing write in the original tick, a field lasts with its
trap object, and the port resolves a trap source through the armed field or
a live trap entry. A trigger
trap runs behavior 3's four-step pulse: firing draws `+0x10C = 4`, runs
step 1 immediately on the trigger's own tile, then steps every engine turn
(three port ticks). Steps 3, 2 and 1 still use radius zero; step 4 reaches
one tile and fires the four orthogonal neighbours of the same owner at the
intruder the trigger caught, nine port ticks after the trigger fired. A
neighbouring trigger draws its own pulse, so the chain walks outward a tile
every nine ticks, matching the manual's line of four triggers. Each
activation sets the trigger and the trap it fires on their recovered
recharge timers; both stay in place and can fire again later. Every blast
also checks sides: a trap's area picks out only things whose `owner` is
not the trap's own, so a Keeper's freeze or fear trap never catches the
Keeper's creatures standing beside the hero that set it off, and a good-side
trap never hurts heroes (the alarm's damage is skipped when the good player
owns it). The freeze/fear radius and duration remain FreeDKII's own scale. A
trap's trigger and its area sensing only count the living: a creature or hero
at zero health that cleanup has not yet removed neither sets a trap off nor
arms a trap's field. The same living check gates combat targeting, so neither
side wastes a swing or a shot on a body still awaiting cleanup.

Traps are persistent. The trap constructor `0x49E770` initialises its burst
counter `+0x10A` to zero, and no trap field gates firing or deletion on the
map's `shots` byte. Trap fire `0x49F000` sets the next-fire deadline `+0xFE`
to `now + settings+0x74`, where the builder `0x4A1440` computes
`+0x74` from `Traps.kwd +0x1C8` scaled by cadence 4: Gas 16, Boulder 4,
Sentry 24, Alarm 4, Fireburst 48, Lightning 48, Freeze 24, Fear 24,
Trigger 16, Spike 16 and Guard Post 4 engine turns. FreeDKII stores these
as `TrapKind::recharge_turns` and converts them through `recharge_ticks`
at three port ticks per turn. Every fired trap stays in `World::traps` and
its `cooldown` stops another firing until the deadline. The map `shots`
byte and `Trap::charges` remain only for save round-trip. Trigger chains
use the same cooldown check to terminate.

A guard post is the manual's alarm without the damage: it watches a sphere
of five tiles (FreeDKII's own scale, the guard room's reach, since the
manual draws the sphere but does not size it) and when an intruder enters
it, its owner's creatures inside the same sphere go after that intruder even
from beyond their usual aggro. It watches only the other side: a post's own
creatures are never the intruder it reports, so a rival's post does not alarm
itself. It never fires and is never spent; its existing alert cooldown is
the port's own scale. Only the Keeper keeps creature state, so a guard post
another player owns still raises the alarm in the log but has no creatures
of its own for the sighting to reach. The good side's posts are ordinary
guard posts in the good player's hands. The trap also carries health and
self-repair: `TrapKind::hp` holds the `Traps.kwd +0x1F0` word divided by ten
(20 to 80), and `TrapKind::repair`
holds the `+0x241` word. The port batches the original's tenths repair into
one whole-point application every `TRAP_REPAIR_PERIOD_TICKS` (120 port
ticks) and stops at maximum health. The `+0x1D8` ambient period
(`TrapKind::ambient_period_turns`) drives `Trap::ambient_timer`; the port
keeps the timer but has no sound or visual consumer for the `+0x1F6` effect
id. `Trap::pulse` and `Trap::pulse_timer` drive Trigger's delayed pulse and
`Trap::trigger_target` keeps the `+0x116` target id; all of these fields
round-trip in save format 72. The original's `+0x106` timestamp starts at
zero and catches up by four turns per tick until it reaches the current
clock; the port's periodic repair timer intentionally does not reproduce
that catch-up burst. Trap disarming is modelled: `Trap::disarmer` is the
`+0x114` hero id, `MessageBrain` carries the Rogue's trap tag, kind-24
stage `0xC9`/`0xCA`/`0xCB`, `0xCB` deadline and `+0x43E` cooldown, and
`run_traps` solicits an eligible Rogue when that trap's existing sensing
branch finds one (skipping cooldown, non-Rogue, busy state `0x16` and
saved cooldown). The chance byte comes from `Creatures.kwd +0xF51` via
settings `+0x1341` to definition `+0x5E0`, 100 for Rogue and Unique Rogue,
scaled by row 20 (`LevelCurves::disarm_percent`, shipped 100 at every
level) and clamped to `0xFE`. The port uses the same `map_rng` LCG. A
solicited Rogue walks to the trap tile, posts `0xCA`, waits a random
`roll % 200 + 50` engine turns (three port ticks each) for job `0xD`,
then rolls `roll % 100` against the chance. Success posts `0xD9`, clears
both links,
starts the 50-turn cooldown and gives the trap its normal recharge
cooldown so the port's area radii cannot immediately hit the Rogue;
failure removes the trap and posts `0xD0` (or message 1 if rejected).
Job `0xD` is a standstill and the `0xD9`/`0xD0` side effects are reduced
to their posts; invalid links, hero death, frozen/chicken transitions and
kind-24 leave clear `Trap::disarmer` and the tag. All Rogue fields and the
trap disarmer are saved in format 72, with older saves defaulting to no
link.

Door costs are shipped data: a `Doors.kwd` record holds a plain `u16` price at
`0x22E` — 500 wooden, 1000 braced, 1500 steel, 6000 magic, 3000 secret, 400
barricade, 1500 for each hero row — and the six workshop prices match the
official guide. The neighbouring word at `0x22C` is health, in tenths of the
port's hit points: 2000, 6000, 8000, 12000 and 3000 for the six buildable
rows and 3000 and 8000 for the heroes' barricade and portcullis, so
`DoorKind::hp` keeps the guide's 200, 600, 800, 1200, 300, 300, 300 and 800
and the file agrees row for row. Reading `0x22C` as a 16.16 price, as this
port first did, only appeared to work because the low half of that number is
the health word. The record's `0x234` field is manufacturing points in tenths
(3000, 9000, 6000, 12000, 9000 and 1500, so 300, 900, 600, 1200, 900 and
150), a separate word again. The
port spends those points when `place_door` hangs a door, except for a door that
arrived as a hauled crate; `DoorKind::manufacturing_points` holds the halved
values and the hud's door line shows the bank against the price.

A damaged door repairs itself: the word at `0x21C` (2, 5, 3, 20, 10, 1, 16
and 17 for the eight rows) is what the engine's thing update adds to a thing's
health each time it runs, clamped to the `0x22C` maximum. That update is
`0x49c4a0`, and `docs/reversing-dkii-exe.md` maps the definition slot it reads.
The port applies one word every ten ticks, since the file counts health in
tenths of a hit point: `DOOR_REPAIR_PERIOD_TICKS` and `DoorKind::repair` hold
the two constants and `freedkii-kwd`'s `door_costs_match_the_core` test pins
both against the shipped rows. Trap and door damage is still FreeDKII's own
combat scale, so what a door repairs from is the port's numbers; the rate and
the maximum are the file's.

The owner decides the side. A door opens for the player that owns it and for
no one else, so the good player's heroes walk through their own portcullis
while the Keeper's creatures must break it, and the Keeper's creatures pass
its own doors while heroes must break them. A barricade is a fence rather
than a gate: it blocks every land creature, its owner's included, and any
side may break it. A trap fires for every side but its owner's: the Keeper's
traps are set against heroes, and every other player's — including a rival
Keeper's — against the Keeper's creatures. An alarm alerts the good side
whoever laid it. Condition records 27 and 28 (`Player Doors`, `Player Traps`)
still count only the human Keeper's, since the core keeps no per-player tally
for the others.

A save from before format 18 carries no owner beside a door or trap; those
records were the human Keeper's, so loading them assigns player 3.

The magic door fires back: a creature or hero that lands a blow on one takes
50 damage and cannot be burned again for 8 seconds (96 ticks), the guide's
recharge. The power is shipped: `Doors.kwd +0x227` holds 12 for the magic door
(0 for every other), the door copier `0x560180` moves it to definition
`+0x29B`, the thing builder stores it at `+0xB0`, and the retaliation at
`0x49C436` fetches that settings record and spawns the shot at its `+0xBB`.
`Traps.kwd` record 12 is `Magic Door`, whose `+0x20D` names shot 57,
`Door Fireball`, and that row's `+0x98` is 50.

A creature blocked by a door of another side breaks it the way a hero does:
the creature takes a step toward the nearest enemy door when the path with
all doors open exists, and hits it for its own damage on the same cooldown as
its attacks. The target check keeps a creature from chewing on a door when
its goal is simply walled off by rock. Imps are excluded, as they are from
fighting; they dig and claim instead.

Creature ids are `Creatures.kwd` ids, recovered from the `id` byte at record
offset `0x0F4B`: 1 Imp, 2 Prince Tristran, 3 Bile Demon, 4 Mistress, 5 Warlock,
6 Dark Elf, 7 Goblin, 8 Vampire, 9 Skeleton, 10 Troll, 11 Salamander, 12
Firefly, 13 Knight, 14 Dwarf, 15 Giant, 16 Wizard, 17 Elven Archer, 18 Thief,
19 Monk, 20 Fairy, 21 King Reginald, 22 Black Knight, 23 Dark Angel, 24 Rogue,
25 Guard, 26 Prince Felix, 27 Horny, 28 Stone Knight, 29 Lord Of The Land, 30
Royal Guard, 31 Prince Balder, and 32–44 the unique variants. `freedkii-level`
carries the whole 44-name table and maps each id to a `CreatureKind` or
`HeroKind` (Firefly and Rogue have their own kinds; the princes and kings
fight as Knights and bosses).

`Players.kld` records are `content_size / count` bytes (205 in the campaign).
The fields used are fixed from the start and the end of the record:

```text
+0x00  i32  starting gold
+0x04  u32  is AI
+0x08  u8   AI personality (first byte of the AI settings block)
+0x09  u8[157] rest of the shipped AI settings block
-59    u32  starting mana
-43    u8[4] AI policy bytes (the block's last four bytes)
-39    u16  trigger id
-37    i8   player id
-32    char name[32]
```

`startMana` is at `stride-59`, not `stride-63`: after it come the exploration
radii, the build rectangle, the four AI policy bytes, trigger id, player id,
two camera words and the name. With the corrected offset the campaign reads
100 mana on level 1 and 0 on most later realms, which matches the shipped
values; the earlier offset read 3000 and stray AI words.

Campaign players are 1 *Good Player*, 2 *Neutral Player*, 3 the human (named
`Player` on most maps and `Keeper 1` on levels 6b, 16 and 20), and 4+ the named
computer keepers. `freedkii-level` selects the human by name, then id 3, then
the first non-AI player; every player with id 4 or greater is a rival Keeper.
The AI flag is not what makes a rival: level 8 names `Keeper 2` without setting
it.

A rival is staged from the files the map already carries. Its dungeon heart is
the centroid of the 5x5 `Dungeon Heart` block the map paints in that player's
ownership byte, and its army is every Keeper creature `Things.kld` gives the
player, at the authored tile and experience level. Fourteen campaign factions
are staged this way — level 10 is Asmodeus with ten creatures, level 13
Malleus with 43, level 18 Nemesis, Fabian and Faust.

The AI settings block is the 158 bytes at record offsets 8..166. The level's
player applier `0x512d00` copies it into the computer player and calls the
settings applier `0x4ed3b0`, which reads block offsets `0x00..0x9d` and maps
them to the named fields the debug dump at `0x4f8e00` prints (room style, trap
and door preferences, spell preferences, tendency money and speed, threat and
mana ratios and so on). `freedkii-level` carries the whole block as
`Player::ai_settings`; its first byte is the personality (also `ai_type`).

The block's last four bytes are the four policy bytes at record `-43..-40`.
The shipped applier reads them as four settings, and the debug dump names
them at their destinations:

```text
block +0x9a & 3  -> +0x4ae bits 17..18  ProbabilityOfMovingCreatureForResearch
block +0x9b      -> +0x4c1             SpecialSearchChance
block +0x9c      -> +0x4d1             SpecialFindChance
block +0x9d & 3  -> +0x4b2 bits 28..29  ImprisonedCreatureAction
```

Every shipped tuple has 0/1/2 in the first byte, 0/1 in the second, one of
0/20/50/90 in the third and 0/1/2 in the fourth; `(0, 1, 90, 0)` is the
campaign default, and human rows are usually all zero. The tuple tracks the
personality byte, and `docs/reversing-dkii-exe.md` lists the shipped families.

The first setting's reader is recovered: `0x4f59af` rolls `random % 3` and
skips the step when the roll is below the value, so the shipped 0/1/2 means
0, 1/3 or 2/3. Every rival now carries its four bytes in `ai_policy`, the
level loader copies them from `Player::ai_policy().raw`, saves keep them in
`rival_ai_policy`, and the rival research assignment rolls that gate before
taking a new library seat. The fourth is the switch at `0x4f5221`: 0
selects the Torture Chamber, 2 the Combat Pit, 3 the Temple, and 1 does
nothing; friendly creatures go to the Lair. The four bodies were decoded
from `0x4f5160` and now run in `run_rival_imprisoned_policy`, which picks
a creature from a rival-owned
Prison after the age, state and eligibility gates, assigns the rival as
owner and moves it to the selected room centre. The second and third are
inert in this build — written, checksummed at `0x4f85ba` and printed by the
dump, but never branched on. The port carries all four and the comment on
`AiPolicy` records which are live.

The block's middle bytes `0x1b..0x29` are also shipped data: a 15-entry AI
**job order**, copied to the player's `+0x4c2..+0x4d0` by `0x4ed497` and
walked by the chooser `0x4eded0`, which treats each byte as a job id and takes
the first one the player can run. The default is
`1,2,3,4,6,7,8,9,10,11,12,13,14,15,16` (job 5 omitted) and eight distinct
orders ship. The engine also stores its job icon names in order, and taking the
job id as the index fits the chooser's fixed skips (5 `Busy`, 8 `Fighting`,
9 `Gambling`, 17 `Researching`) and the default order's missing id 5;
`AI_JOB_NAMES`/`ai_job_name` carry that inferred mapping. The rival AI does
not drive itself from the order yet.

The rival AI is FreeDKII's own, not the shipped policy bytes: a rival's
creatures engage the nearest hero or creature of a Keeper they are not allied
with within twelve tiles, always answer an intruder standing on the rival's
own ground, and strike the human's heart when they reach it. Action 18's
alliances are respected, so a realm that pairs its rivals sees them stop
fighting each other.

A rival's economy uses the same shipped rules as the human Keeper where the
files supply them. It starts with its `Players.kld` gold and mana, collects the
same port-policy one gold per forty ticks from each Casino slab it owns, and
earns the per-creature
mana share on the same one-second tick and cap as the human Keeper. On the
shipped pay period it pays its own army's `Creatures.kwd` wages from its own
treasury; a paid army gains heart, a short treasury costs every creature heart
and a creature whose heart reaches zero walks to its own claimed portal and
leaves the dungeon there, blocking its type's portal draw like the human
Keeper's departing creatures. Each player
walks its own portal schedule — past `last + (count^2 + 25) * 4` engine turns
(348 port ticks for a bare rival), the shipped `FUN_004d10a0` formula with
both settings pinned by the shipped globals —
so its own portals draw from that player's `Variables.kld` `CREATURE_POOL`
counts with the same recovered per-type weighted draw and the same
fifteen-for-the-first-portal and five-for-each-further allowance as the
human's portal. The pool, its per-type slots and the walk stamp are saved
with the rival. Level 10's five-row pool and the zero-row factions therefore
stay as the map authored them, while level 18's Nemesis, Fabian and Faust
and the skirmish Keepers can reinforce from their shipped pools. Every imp
now works for the Keeper whose side it is on: the existing worker pass mines
gold and
gems into that Keeper's treasury, claims dirt and portals for it, and still
banks the human Keeper's piles and crates. A rival's imp does not take the
human's dig orders; it chooses the nearest gold or gem within fourteen tiles
of its own heart, then claims dirt in the same radius. The shipped free-imp
rule is also applied per dungeon, so a rival below the authored minimum
receives its own worker at the same interval as the human Keeper. This is the
shipped imp work applied symmetrically, not the original build planner. Rivals
do raise rooms: a rival takes the first room in its own need order that its
own availability rows open and that has not grown to nine tiles, then lays
one tile per decision
beside the room or near its heart, paying the shipped `Rooms.kwd` per-tile
cost from its own treasury while keeping one payday's wages in hand. The room
order and the nine-tile shape are the port's; only the Casino acts (its
port-policy yield), the other rooms are structure. Once it owns a Workshop, a rival also
defends its dungeon at the same cadence: it hangs the toughest affordable door
on a corridor tile of its own (a floor tile with open ground on one axis and
walls on the other) and, when no new chokepoint is open, sets the strongest
affordable trap within eight tiles of its heart, paying the shipped costs and
still keeping one payday's wages in hand. The placement rules and the
`RIVAL_TRAP_RADIUS` are the port's, not a recovered AI table. Difficulty also
changes the plan: an easy rival reserves two paydays and lays no traps, a
normal rival reserves one and buys one defence per decision, and a hard rival
keeps one payday back but may hang a door and still lay a trap in the same
decision. A rival's spell thinking ticks at half speed on easy and double
speed on hard; the easy plan only heals, calls its army home and conjures gold
when broke, while the hard plan strikes the enemy in sight first, then heals
and summons Horny before conjuring gold. The port does not recover the
original's build-before-recruit policy, so the recruitment order is the
shipped table order rather than a reconstructed AI plan.

Availability is per player, and the port applies it that way. Each
`AVAILABILITY` row carries a player id; `VariablesFile::records_in_state`
merges the player-0 base with that player's own rows in file order, so a
rival's build menu, spell book, workshop doors and traps are the ones its own
rows open, not the human Keeper's, and the same per-player filter selects the
`RESEARCH_ORDER` steps its library may study. `World::set_rival_availability`
stores those lists on the rival in table order, as the human Keeper's lists
are kept, and the level loader calls it for every rival it stages. Save format
49 writes them with the rival's library cursor; a save from before 49 carries
none and its rivals keep the old shared-list behaviour.

A rival's own library then studies that queue at the shipped rate: each
research-capable creature's `Creatures.kwd` skill (`+0xF08`) over the level's
cadence, scaled by the level's row-17 percentage, banked once a second. A
rival's researchers take the same job the human Keeper's do: `run_creatures`
gives a research-capable creature a free seat in its own library (one seat per
tile, claimed only on tiles its Keeper owns, plus unclaimed tiles for the
human), walks it there one step per move cooldown, and keeps it at the seat
instead of drifting back to the heart. A rival with no library owns no seat,
so none of its creatures take the job. The steps, costs, rate and per-player
queues are shipped data; finishing a step
adds its room, spell or trap to that rival's lists, and a researched creature
step is recorded without touching the map's authored `CREATURE_POOL` pool.

Rival creatures also live on the same clock as the human Keeper's. They grow
hungry and tired at the same twelve- and fourteen-tick cadences, eat at a
Hatchery their own player id owns, sleep in an owned Lair, and otherwise take
a training job at an owned Training Room or Combat Pit; a rival's creature
ever uses the human Keeper's rooms, and imps take no training job, as the
human Keeper's imps do not. The needs, bite, rest and experience numbers are
the human Keeper's own code, applied per owner rather than a recovered rival
AI table. The engine's own repair step is now placed (`0x476600`): a five-call
cycle heals `min(missing health, variable 115)`, which the shipped global
table sets to 33 and no level overrides. Only the step's call rate is
unmeasured (the port reads it as once per second, so a repair lands every
five seconds), and the 33 points are the shipped amount; the port's ceiling
of the creature's maximum health is its own.
The HUD names each living rival's library step and the map repeats that label
over the rival's heart.

A fallen heart kills its remaining army, and razing every rival heart wins the
realm. Creature ownership is `owner == 0` for the human Keeper and the rival's
player id otherwise; saves write that byte and one `rival` line and
`rival_portal_pool` and `rival_portal_slots` lines per faction (the human
Keeper's own pool and slots use `portal_pool` and `portal_slots`).

## Recovered: sound banks, room and spell costs

Every `.sdt` under `Data/Sound/Sfx/Global` is a flat container:

```text
0x00  u32  entry count
0x04  u32  entry offsets[count]      absolute from the file start
           entry header, 40 bytes:
             u32 header size         always 40
             u32 data size
             u8  name[16]            NUL padded, usually truncated
             u16 sample rate
             u8  resolution
             u8  type                0 blank, 36 mono MPEG, 37 stereo MPEG
             u32 unused
             u32 sample count
             u32 unused
           data at header + header size
```

There are 102 banks and 5273 slots: 3953 mono (type 36), 288 stereo (type 37)
and 1032 blank slots. No slot is a WAV; every payload begins with an MPEG
frame header (`FF F7`, sometimes `FF FF`). `freedkii-audio` parses the bank,
feeds the payload to FFmpeg's MPEG-audio demuxer (`-f mp3`, which reads layers
I–III; FFmpeg has no `mp2` *demuxer*, only an encoder by that name) and plays
the resulting WAV. Without FFmpeg or the data it falls back to the synthesised
cue. The cue-to-entry mapping is curated because the bank names are truncated
and the original's event tables are not shipped; `Cue::source` lists it.

`Rooms.kwd` records are 1055 bytes and store the cost as a `u16` at `0x0378`
(the `0x0376` word belongs to the preceding `ArtResource` block). The recovered
costs are Treasury 200, Lair 300, Portal 0, Hatchery 300, Heart 0, Library 600,
Training 500, Wooden Bridge 200, Guard 600, Workshop 600, Prison 750, Torture
1500, Temple 3000, Graveyard 2000, Casino 750, Combat Pit 750 and Stone Bridge
500.

`KeeperSpells.kwd` records are 406 bytes: the spell id is at `0x00EE` and the
mana cost is an `i32` at `0x011C`. Recovered costs are Sight 5000, Possession
500, Call to Arms 10000, Create Imp 1500, Summon Horny 100000, Thunderbolt
6000, Turncoat 20000, Tremor 30000, Inferno 50000, Heal 5000, Chicken 10000,
Create Gold 15000 and OneShotReaper 0. The core therefore keeps mana on the
original's 0..200000 bar (`MAXIMUM_MANA_THRESHOLD` in the variables), and a
level's `startMana` replaces the difficulty default.

The shipped cast path has no per-spell cooldown. `CPlayer::CastSpell`
(`DKII.exe` 0x4b2a40) checks only that the spell is offered and that the mana
bar can pay its `+0x11C` price (`0x4b79f0` is `cost <= player+0x82`), then
deducts it; no session-clock or timer field is read. What paces a Keeper is
the mana bar's own income, and the port adds no cast delay because the
original has none. See "Verified: a Keeper cast is gated by mana only" in
`docs/reversing-dkii-exe.md`.

Create Gold follows manual 10.2.11: the spell "dumps a pile of wealth in the
spot where it is cast", which the Hand or an imp then banks, so it leaves a
300-gold pile on the ground instead of crediting the treasury. A cast names
the tile and the pile lands there; a bare cast leaves it beside the heart,
FreeDKII's stand-in for a click it was not given. Repeated casts merge into the
pile already there and the imps haul it in.

The other two rows the port used to leave out are now castable at their
shipped prices. **Possession** (row 2, 500 mana) names one of your creatures by
clicking its tile and takes direct control of it, the same state the GUI's own
possess command sets; a bare cast is refused because the hand must name the
creature. **Create Imp** (row 4, 1500 mana) calls a new Imp onto the clicked
tile, or beside the heart on a bare cast, and refuses a tile that is not
walkable or already holds a creature or hero. No shipped record says whether
that tile must be claimed, so accepting any free walkable tile is port policy.
Both spells are subject to the realm's `AVAILABILITY` rows like any other
Keeper spell; the shipped levels grant row 2 in 91 player records and row 4 in
100.

The Hand of Evil carries gold as well as creatures. Manual 3.7.1.1 says the
Hand picks up and drops objects, 10.2.11 says a Create Gold pile is grabbed
and deposited in the Treasury, and 7.6.1.4 Hero Bounty means scattered cash
is worth collecting, so a click or `H` lifts a whole pile, and dropping it on
a Treasury tile or the heart banks it while any other open ground turns it
back into a loose pile for the imps. Dropped on a Keeper creature it is a
*treat* (7.6.2.3): the creature keeps the gold in `Creature::purse`, its
morale rises, and at the next payday its own wage comes out of that purse
before the treasury is asked, which is the manual's "paid in advance and
do not stop working to collect their wages". A creature whose purse covers
its wage is not upset by a short treasury; only the ones still owed lose
heart. The purse is saved from v24. The exact morale step has not been
recovered from the exe, so it uses the same +5 as a paid payday and a
shortfall still costs 25.

## Verified: action 6 `Make` opens content, action 7 is `Flag`

An earlier note here read action 7 as a room type. It is not: `ACTION_NAMES[7]`
is `Flag`, and action 7's payload is `[flag id][operator][00 00][value]`.

The operators are the engine's own: the cases at `DKII.exe` 0x50ceb5 (score)
and 0x50cf1a (flags) test bit 3 of the operator byte for assign, bit 4 for
add and otherwise subtract, and bit 1 for taking the immediate in
`params[4..7]` instead of the value of the flag `params[4]` names. So `0x0A`
assigns the immediate (1,118 records — the campaign's ordinary "set a flag"),
`0x12` adds it (218), `0x0C` assigns another flag's value (2) and `0x14` adds
another flag's value (2), which is a double when a flag is added to itself.
No shipped record subtracts, though the engine does. An earlier note here
read the rule correctly and then labelled the bytes wrongly as 10 subtract,
12 set, 18 add and 20 double; acting on that inverted every "set a tag"
script in the game, so the bit rule above is the one to trust. The flags are
the 0x80 bytes at `Level+0x2ff0` and work on a byte that wraps. Id `0x80` is
not a flag: it is the level score at `Level+0x6322` ("LevelScore" in the
world dump, with a set marker at `+0x6326`), so the core routes it to the
campaign score instead and moves it in full words.

Condition 1 is `[comparison][flag][1][0][value]`: the id is `params[1]` and the
value is `params[4..7]`, and bit 0 of `params[2]` (0x10000 of the first word)
selects between comparing that value and comparing another flag named by
`params[3]`. One shipped record takes the flag form (`level3`, `flag 3 > flag
4`), so the core reads it. Id `0x80` is the level score rather than a flag:
the base evaluator calls the level's score getter (`vtable+0x33c`) and never
touches `Level+0x2ff0`, and six records in the multiplayer maps compare it
(`>= 78928`, `>= 80080` and similar). The comparisons are signed 32-bit, so
the core compares released values with `compare`.

The action that opens content is `MAKE` (6), with payload
`[player][class][id][flag]`. `DKII.exe` 0x50c980 case 6 switches on the
class byte to one of five routines and passes `1` when the flag byte is zero
and `3` otherwise — the hidden and available states the realm's availability
table stores. The class byte is **not** the availability variable's kind,
where traps are 3 and doors 4: the shipped realms ask class 3 for ids 1..6
and class 4 for ids 1..11, and only doors (six buildable `Doors.kwd` rows)
before traps (eleven buildable `Traps.kwd` rows) fits those ranges. So the
class byte reads 1 room, 2 creature, 3 door, 4 trap, 5 spell, and `id` is the
1-based record in that table. Condition 53's GUI button kinds use the same
order, which is a second witness to it. The campaign's human Keeper is player 3, and
the action names it in `params[0]`; FreeDKII asks its own `keeper_id`, which
`Players.kld` supplies.

For rooms, `id` is a 1-based `Rooms.kwd` record: 1 Treasury, 2 Lair,
3 Portal, 4 Hatchery, 5 Dungeon Heart, 6 Library, 7 Training Room, 8 Wooden
Bridge, 9 Guard Room, 10 Workshop, 11 Prison, 12 Torture Chamber, 13 Temple,
14 Graveyard, 15 Casino, 16 Combat Pit and 17 Stone Bridge, so the portal,
heart and bridges arrive here too; the portal and heart have no room, while
the bridges are always buildable. The multiplayer maps
open all seventeen at the start; the campaign uses `Make` sparingly (for
example Temple in level 15a). FreeDKII performs all five classes: an object
joins its palette, or leaves it when the flag byte is zero (the shipped maps
hide creatures 5, 7 and 12 in a few realms that way).

## Verified: trigger timers are stopwatches

`Level+0xc1c` (byte `Level+0x3070`) holds sixteen 32-bit timers, and the world
dump prints them as `TriggerTimer %d = %d`. `Initialize Timer` (action 8)
stores the level clock there: `DKII.exe` 0x50cfb0 calls the clock getter
`FUN_0050b3c0`, 0x50cfbf writes it to `Level+0x3070 + 4 * params[0]`, and the
action's other seven bytes are never read — a timer has no duration.

The `Timer` condition therefore asks how long a timer has run: `params[1]` is
the 0-based slot, a zero slot is not running and the condition is false, and
with bit 0 of `params[2]` set it compares the level clock with `slot +
params[4..7]`. With the bit clear it compares the slot with the timer named by
`params[3]` instead. Condition 34 (`Level Time`) reads the same clock, and the
map values confirm seconds: level times reach 3,600 and timer values 2,400.

The core used to keep eight countdown timers, add one to the action's slot and
subtract one from the condition's. Both are wrong: the campaign addresses
slots 0–15 in both places, and level 1 opens with `Timer 15 >= 8` after
starting timer 15. Timer `0x10` is not a slot either: the
evaluator calls `vtable+0x348`, and that slot holds `FUN_004fe0a0`, a plain
`return Level+0x632a` — the **time limit** (`LevelTimeLimit` in the world
dump). The six shipped records that use it all ask `== 0`, so the secret
levels gate on having no time limit; the core compares the remaining seconds
of its own limit and treats an unset one as 0.

One quirk is the original's: the clock starts at zero and a zero slot means
not running, so a timer started in the level's first second never runs. The
core keeps that rather than papering over it.

## Verified: availability comes from the level variables

A level's `Variables.kld` `AVAILABILITY` rows (variable id 2) name an object
and a state: `[kind i16][player u16][type_id i32][state i32]`. The kinds are
1 room, 2 creature, 3 trap, 4 door and 5 spell, `type_id` is the 1-based
record in that table, and the states are 1 hidden, 2 researchable, 3
available and 4 locked; only 3 opens the object. Rows with player 0 are the
base state and the human Keeper's own rows (player 3 in the campaign;
`Players.kld` names the human when it is not `Player`) override them in file
order. An object neither names is not offered.

The base rows are in `GlobalVariables.kwd`, not in the level files: all 56
shipped `*Variables.kld` carry rows for players 3 to 7 only. The global
table's player-0 rows open exactly Treasury, Lair, Portal, Hatchery and
Library — the Portal is a room record but not buildable — and leave ten
traps, five doors and twelve spells researchable; every realm inherits that,
and its own rows then add, hide or lock on top. Level 1 is
the clearest: its rows hide the Treasury and the Library and lock the Portal,
leaving the Lair and the Hatchery, and its script teaches exactly that pair
("Your Goblins need a Lair", "It is time to build a Hatchery"). It also
grants the Goblin as its only creature. Level 2 adds the Training Room;
level 5 adds the Training, Guard and Workshop rooms and marks the Prison
locked; level 8 opens the Prison, Torture Chamber, Casino and both bridges
and grants eight creatures. FreeDKII merges the rows that way when it builds
the world, restricts portal arrivals to the creatures the rows grant,
performs later `Make` actions, saves the resulting lists and greys out rooms
the realm has not opened.

Trap, door and spell rows use the same merge: the global rows leave them
researchable and level 1's own rows hide every one, so its workshop and spell
book start empty, while level 8 grants some of each. FreeDKII keeps the
workshop's traps and doors and the spell book to the granted records, through
the same menu, `place_trap`, `place_door` and `cast` paths.

The core used to start from every room, from its own hardcoded portal pool
and from every trap, door and spell, which offered level 1 a Torture Chamber,
Bile Demons and the whole spell book.

## Verified: the library researches the realm's order

State 2 does not mean "never offered": it is the library's shortlist.
`RESEARCH_ORDER` (variable id 17) stores 12-byte rows `[type i32][id i32]`
`[points i32]`, with type 1 room, 2 creature, 3 trap and 4 spell — its 4 is a
spell even though the availability table numbers doors 4. The shipped global
table lists 44 steps of 1000 points each: twelve spells, fifteen rooms, six
creatures and eleven traps. No level file overrides the order.

The original keeps one current step per player (`player+0x213`, zero when
none), a point counter (`player+0x20f`) and a completed count
(`player+0xb4d`). `FUN_004b9080` banks a library's rate once per second and,
when the points reach the current step's requirement, grants the object, resets
the counter and scans from the first entry for the next one whose availability
is 2 (`FUN_004b9450`); entries already granted or hidden are passed over for
free. Granting is the research book's own act: `FUN_004d6460` sets the record's
availability to 3 (`FUN_004b15c0` room, `FUN_004b1770` creature,
`FUN_004b18d0` trap, `FUN_004b1a30` spell), and a book removed before it
finishes sets it back to 2 (`FUN_004d6710`). The rate is the researcher's own skill, not the room's. The tick (`0x475ce0`)
reads the 0x897-byte creature definition at `thing+0x36f`, field `+0x6bb`:
`FUN_0055f170` copies `Creatures.kwd` record `+0xF08` into settings block
`+0x12f8` and `FUN_0048a150` copies it into the definition, divided by
`game+0x40` and raised to 1 when a nonzero value divides to zero. `game` is
the static object at `0x6dd5d8` (stored into `DAT_006cf048` at `0x4fe595`), so
`game+0x40` is `DAT_006dd618`, the level's cadence word: `FUN_005123a0` loads
it from block `+0x12b6`, which `FUN_00562440` copies from the level record's
`+0x1182`. All 56 shipped level files carry 4 there. The shipped `+0xF08`
values are Skeleton 1, Warlock 5, Vampire 5, Dark Angel 3 and 0 for every
other Keeper kind, so at divisor 4 exactly those four kinds research, at one
point a second each.

The tick also multiplies the skill by the researcher's level percentage: the
`+0x402` level byte is compared with 1 (which uses the definition value as
is), otherwise `game+0x201+2*level` is read from grid row 17 and the product is
divided by 100 and clamped to `0xFFFE`. That row climbs 125..700, so a
level-10 researcher banks seven times the level-1 rate.

FreeDKII therefore makes those four kinds take `Job::Research`, walk to a free
library tile and bank one point per researcher per second at level 1, scaled by
row 17 (`LevelCurves::research_percent`); a library with no researcher banks
nothing. The percentage bonuses below are not modelled.

Banking keeps the fraction in `player+0x20f`; only the bonuses are gated by
the clock. `FUN_004b9080` adds a percentage bonus while `player+0x20d` is set
and another while `FUN_004e6ee0(*(player+0x28))` holds, on frames where
`FUN_0050b3c0()` is an exact multiple of `DAT_006dd618`, and completes a step
when `FUN_004fbae0(progress, player+0x213)` passes, which increments the
level's completed count at `+0x17b` and picks the next target. The 0x1939-byte
block is the creature settings block applied by `0x512ea0` to the 0x897-byte
creature definitions at `this+0x15c4` (count `+0x15c8`); it is not a room
template.

On the shipped campaign the queue is mostly spells: level 1's rows hide all
twelve, level 2 leaves Thunderbolt, level 7 Sight of Evil and Call to Arms,
level 10 Tremor, level 13 Turncoat, level 16 One Shot Reaper and level 18
Inferno. The secret levels also leave traps researchable. Spell records 2 and
4 have no `Spell` in FreeDKII, so the loader skips those order rows.

## Verified: what the campaign's triggers actually use

Parsing all 56 campaign `Triggers.kld` files in `Data/editor/maps` gives the
whole demand a 1:1 replacement has to meet. In records per condition kind:

| condition | records | core |
| --- | --- | --- |
| 1 `Flag` | 1,314 | flag |
| 2 `Timer` | 298 | stopwatch |
| 3 `Creature Created` | 22 | event hook |
| 4 `Creature Killed` | 33 | event hook |
| 6 `Creature Attacked` | 158 | event hook |
| 8 `Creature Tortured` | 88 | event hook |
| 16 `Creature Dying` | 32 | event hook |
| 10 `Creature Claimed` | 2 | the original returns 0 |
| 12 `Creature Afraid` | 2 | raised at the sample; counter kept for saves |
| 13 `Creature Steals` | 4 | the original returns 0 |
| 19 `Player Creatures` | 183 | modelled: the Keeper's own creatures, optionally of one kind |
| 20 `Player Happy Creatures` | 2 | morale 70, the Keeper's own |
| 22 `Player Creatures Killed` | 32 | modelled |
| 23 `Player Kills Creatures` | 1 | heroes slain |
| 24 `Player Room Slabs` | 23 | the player's room tiles of one kind |
| 25 `Player Rooms` | 76 | the player's rooms, Portal and Heart included |
| 27 `Player Doors` | 3 | modelled |
| 28 `Player Traps` | 7 | modelled |
| 29 `Player Keeper Spell` | 69 | event hook |
| 30 `Player Gold` | 11 | modelled |
| 31 `Player Gold Mined` | 9 | modelled |
| 32 `Player Mana` | 1 | modelled |
| 34 `Level Time` | 278 | seconds |
| 36 `Creature Health` | 40 | worst percentage on a level chain; the subject's own percentage in a creature tree |
| 37 `Creature Gold Held` | 0 | carried gold as a percentage of the shipped capacity, scaled by the level's gold row |
| 39 `AP Creature Count` | 181 | action point walk: owner, kind, category |
| 40 `AP Claim Part Of` | 77 | action point walk: owned tiles |
| 41 `AP Claim All Of` | 53 | action point walk: owned == area |
| 42 `AP Slab Types` | 87 | same routine as 40, by terrain code |
| 44 `Party Members Killed` | 13 | event total |
| 46 `Level Pay Day` | 1 | periodic tick |
| 47 `Player Killed` | 72 | defeat |
| 52 `Player Creatures At Level` | 3 | modelled: the Keeper's own, level `params[3]`, count `params[4..7]` |
| 53 `GUI Button Pressed` | 139 | modelled |
| 56 `Player Dungeon Breached` | 1 | modelled |
| 58 `Player Creature Picked Up` | 1 | modelled |
| 60 `Player Creature Slapped` | 1 | modelled |
| 62 `AP Tag Part Of` | 32 | action point walk: tagged count |
| 64 `Party Members Incapacitated` | 35 | authored roster minus survivors |
| 65 `Creature Picked Up` | 1 | modelled |
| 68 `Player Room Furniture` | 5 | `room+0x64` per kind |
| 69 `AP Tag All Of` | 5 | action point walk: tagged >= taggable |
| 70 `Possessed Creature Enters` | 6 | action point walk: possession |
| 71 `Player Slaps` | 2 | modelled |
| 72 `GUI Transition Ends` | 137 | front-end briefing screen |
| 73 `Player Creatures Grouped` | 1 | living Keeper creatures in the port's group; capped by variable 223 (shipped 8) |

Every use of 3, 4, 5, 6, 8, 16, 29, 47, 58..60 and 65 leaves its parameters
at zero: those are bare event hooks that return a value instead of resolving
a comparison, exactly like the original's `case 0x2f` for `Player Killed`,
which returns a bare 1/0 rather than calling `FUN_0050d7c0`. The core latches
them (`> 0`) instead of counting the event, so a hook fires on the tick
after the first one rather than on the event's own tick.

The campaign performs 38 of the 51 action kinds, each with hundreds of uses
(`Flag` 1,340, `Play Speech` 762, `Set Objective` 554, `Initialize Timer`
286, `Create Creature` 274, `Make` 250, `Create Hero Party` 225, `Reveal
Action Point` 209, `Alter Terrain Type` 166 and so on). The core performs 27
of them, including all five cases of `Make`, the level-score case of `Flag`,
26/27 `Zoom To Action Point`/`Rotate Around Action Point` and 31 `Follow
Camera Path` (it sets the viewport's camera request; see below) and 49 `Change
Room Owner` (it walks the room's contiguous same-kind tiles).

The camera records carry their own operands, which the shipped trees pin. 27
`Rotate Around Action Point` stores the point in the first byte and its turn in
the next three: `[id][0][angle u16][seconds u32]`, where `0x168` is a full
turn, so level 5's `[14, 0, 180, 0, 4, 0, 0, 0]` is a half turn over four
seconds. 31 `Follow Camera Path` stores the path in the first byte, the action
point in the second and the once flag in the third — `[58, 37, 0, …]`,
`[207, 13, 1, …]` — and every shipped record names an action point the same
script carries. The core sets `ScriptState::camera_target`, `camera_rotation`
and `camera_path` from them; the GUI centres on the point and follows the path
at the retail 30 keyframes/s by mixing its positions, while the fixed
isometric angle means the turn, path rotation and lens are reported rather
than rendered. 43 `Zoom To`'s shipped records
are all zero, because its tile comes from the thing the action runs for
(`Level + 4`), so it stays recorded rather than guessed.

`Set Creature Moods`, the system-message toggle and `Set Timer Speech` are not
their own state: they are three bits of one level byte at `Level + 0x6321`, and
`FUN_0050c980` cases 0x2c, 0x2d and 0x33 each write `(params[0] == 1) << bit`
for bits 0, 1 and 2, and the level constructor starts it at 7 (`or cl,7`
before the store at 0x4fe7cf), so all three are on until a script clears one.
The core keeps that byte in `ScriptState::toggles` and
reads it through `creature_moods()`, `messages_enabled()` and
`timer_speech()`; a first parameter other than one clears its bit, which the
earlier `!= 0` test had wrong.

The remaining actions no short list names are all handled by one of the three
walks, so the original never logs them as `Unhandled Trigger Action`; the core
records the ones it cannot act on in `ScriptState::ignored` because what they
change belongs to the front end or to a field it has no entity for. Three carry
requests the port can apply, so it performs them: 26, 27 and 31 are the camera
requests described above. 33 `Alter Speed` is the one with a simulation
effect, so the core performs it: `FUN_00491e30` case 0x21 calls
`FUN_00480ce0(params[0] != 0, 0)`, which stores the mode at `Level + 0x3ba`
and asks the renderer for the level's rate at `+0x5b4`/`+0x5b8`, so a trigger
can only ask for normal or fast. `ScriptState::speed` carries that request and the GUI applies it to its own speed button. 38 `Set Widescreen Mode` is a view request the core performs as well: `FUN_004be6b0` case 0x26 (`0x4be9fd`) acts for the current player, posts the front end message 0x74 with a one, a zero, a zero and the player id, then calls the screen object's (`[[Level+4]+0xc]`) vtable slot 0x38 when `params[0]` is one and slot 0x34 otherwise. The level intro at `0x4b5fbc` sends the same message and calls slot 0x38 to start its fly-in, so the pair switches that view on and off; all 34 campaign records store 0 or 1. `ScriptState::widescreen` carries the flag through saves, and the GUI hides its interface and gives the realm the whole window while it is on — the port's rendering, since what the screen object draws with the flag lives in the renderer and is not recovered. 2 `Create Portal Gem` is performed. The record is
`[object type][player][0][0][x u16][y u16]`; the original resolves the tile
through `FUN_0047e1a0`/`FUN_0044d110` and creates the thing through
`FUN_004ae5f0`, and all five shipped records place `Objects.kwd` 28 for the
Good Player. The core keeps a loose `PortalGem { at, owner }` in
`World::portal_gems`, stages the same object when `Things.kld` already places
one, saves it as `portal_gem x y owner` and draws it as a faceted teal gem. The
five records fire from a Level 15a creature's own kill tree at `(0,0)`, a
Level 19 speech-and-objective chain at `(61,41)`, a Level 20 enemy-breach chain
at `(49,5)`, and two Level 18 flag chains at `(47,53)`. The `(0,0)` pair is the
literal map corner: the thing-layer walk's switch covers only kinds 15 through
43 (`0x491e53`), so action 2 never reaches that subject-aware handler. The
original's pickup/claim path is not recovered, so a placed Gem stays visible
and inert rather than being credited to a Keeper by a guess. 42 `Make
Objective` keeps six slots — a thing's own tree stores that thing's id and
`params[0]` in the first free slot, and a zero first parameter clears the slot
holding that thing (`FUN_00491e30` case 0x2a), which the port performs and
draws a gold marker for. An action point is a thing, so its own chain marks
the point itself; the player walk fills the first free slot with the player's
own id word at `+4` and a zero type (`FUN_004be6b0` case 0x2a), ignoring the
record, the human Keeper's dungeon heart, which the port marks too. The retail
table stores runtime thing ids; the port keys each mark by the thing or point
it stands for, keeps one mark per subject, and saves the type byte beside it;
and 50 `Set
Slaps Limit` is performed: `FUN_004be6b0` case 0x32 (`0x4beace`) pushes the
record's dword at `+4` (`params[1..5]`) through the level's vtable slot
`+0x36c`, whose setter (`0x4fe2d0`) stores it at `Level+0x6338`; the getter
(`0x4fe2c0`) is what the HUD reads at `0x425a64` and `0x426142`, showing
`max - Level+0xec2`, the level's slap count. The field starts as
`0xffffffff` (`0x4fed58`), which is unlimited, and no campaign record sets it.
`ScriptState::slap_limit` saves the value and `slaps_left()` counts the same
slap events the script's conditions read; the GUI shows `SLAPS n` while the
limit is finite. Action 18 `Set Alliance` writes the mode
byte into both players' records — zero allies them and anything else breaks
the pair — and the core stores the symmetric pair and stands allied Keepers'
creatures down. The subject actions are performed too: 20
hands the tree's thing the realm's Gem, 21 possesses it, 43 points the camera
at it, and 30 `Show Health Flower` stores a player-level expiry at
`player+0x4aa`, `now + params[0]*DAT_006dd618`, which
`ScriptState::health_flower` counts down in ticks while the GUI draws the
flower over every creature the Keeper owns. The retail picture ships no flower sprite or model, so the flower's
petals and experience clock are FreeDKII's own shape, with one petal per fifth
of health and twelve dots for progress to the next level, as the Prima guide
describes the original's meaning. The same top layer also has 29 `Make Hungry` (scales
`definition+0x66d` — the creature's hunger step, shipped as `Creatures.kwd`
`+0xF4E` and printed by the Prima guide as `Chickens to Fill` — by level
row 9, 100 at every shipped level, and adds it to the subject's `HungerNeed`
through `FUN_00472a10`) and 36 `Set Fight Flag` (`FUN_00486040`). That action
writes one bit: `params[0] == 1` sets or clears bit 0 of the subject thing's
flags at `+0x462`, a byte the thing constructor starts at `0x09`
(`0x47faf6`). The port performs it on a creature or hero subject, writing
the subject's `brain.flags_462` bit 0; the kind-22 handlers already read that
bit as their fighter flag. The fear/panic routine `FUN_0045df40` also gates
its dread check on it, and the port's `run_dread` stand-in still carries its
own gate. `reversing-dkii-exe.md` records the field.

The level's own walk now starts from the two places the original does.
`Level+0x12b4` is a `Triggers.kld` condition id copied from the level file's
record 223 at `+0x1180` (`<Name>.kwd`); the tick calls `FUN_0050c000` with it
and its repeats byte, and nothing else. The other 24 chains are the player
slots at `Level+0x30b0`, filled from each `Players.kld` record's word at
`stride-39`, and `FUN_0050c000` runs each non-zero one with mode 1. The core
now reads both words (`LoadedLevel::level_entry`, `Player::trigger`), walks
them in `run_script`, and no longer walks every unreferenced root the map
happens to contain. Across the 49 shipped trigger trees, 16 name an entry
and 100 player slots resolve to real condition nodes
(`every_shipped_map_names_chains_that_exist`).
Level 1 proves the entry: its word is 89. mpd3 proves the player path: its
entry is zero, player 3's slot is 2, and node 2's chain is the one that
carries its condition 73, score and win. A map that names neither
(a hand-built script with no level files) still falls back to its graph heads
so test worlds keep working. A root reachable from neither word is dead
editor data, not a missing action: the executable calls `FUN_0050c000` only
from the tick's entry and 24-slot loop, and the other walker only from the
player reset, so the core leaves those roots out.

The port performs 29 from a creature's own tree. `Things.kld`'s keeper-
creature record carries a condition id at +24; the original stores it as the
behaviour's `TriggerRoot` (`+0x418`) and its tick calls `FUN_00491b30` with
it, so the top layer's subject is that creature. The core now loads the word
into `Creature::trigger`, keeps its chain out of the level walk and runs it
per creature. Because the action adds exactly the threshold the hungry check
tests, the port makes the creature hungry at once (its bar reaches
`HUNGER_LIMIT`) rather than modelling the scaled step a second time. The
shipped action-29 chains are unattached, so this changes no retail map's
outcome yet, but it stops unrelated creature chains from firing globally the
way the old every-root walk did.

Heroes carry one too. A placed good creature's record (199) and each 32-byte
member record of a hero party (201) keep a condition id at +24, the same word
and offset, and every non-zero value the campaign ships resolves to a
condition node in its map's `Triggers.kld` (274 good-creature and 159
party-member chains). The core stages those roots in
`Script::thing_triggers`, keeps their nodes out of the level walk and runs
each chain from its own hero; `World::hero_trees` holds the root because
`Hero` is a combat record with no tree of its own, and the save writes it.
Action 35 `Remove From Map` (`FUN_00491e30` case 0x23) clears bit 0x20 and
sets bit 0x40 of `Level+0x3e5` and calls the level's vtable slot 0x20, which
drops the thing from the level's list; the core removes the creature or hero
whose tree fired. The campaign attaches no such chain to a creature, so the
action changes no retail outcome yet.

The same tree's other subject actions are performed too. 20 `Attach Portal
Gem` (`FUN_00491e30` case 0x14, `0x491f22`) calls
`FUN_004ae5f0(0x6cfedc, 0x1c, thing+0x28, thing+0x1a, &out)` to create a thing
of class 0x1c at the subject's fixed-point position, then hands its id to
`FUN_00483860`, which refuses a thing already carrying something
(`+0x3c2 != 0`), stores the object id at `thing+0x3c2` and calls the object's
slot 0x78; the case then sets bit 1 of `thing+0x92`. The core keeps no
carried-object things, so it records the subject in `World::gem_carriers`
and the save writes it (format 38). The shipped good-creature and party trees
use the action on the members that hold each realm's Gem, so a holder's death
now sets `gem_claimed`; the boss path stays for the realms whose scripts do
not attach one. 21 `Force First Person` (case 0x15, `0x491f7c`) refuses a
thing with bit 0x80 of `+0x3e5` already set, calls `FUN_00485fd0(thing, 1)`
and posts message 0xb/0xc from the player's `+0x76` bit 0x80; the core
records the possession (a hero subject stays unperformed). 43 `Zoom To` (case
0x2b, `0x492289`) shifts the thing's 12.12 coordinates at `+0x1a` and `+0x1e`
down to a tile and posts camera message 4 with that tile and the thing id at
`+0x4`; the core stores it as the viewport's camera target, the request
action 26 already makes.

A thing's own walk also runs the top condition layer, `FUN_00491c50`, with the
thing in `ecx`. Its switch reads the thing for exactly three kinds — 36
`Creature Health`, 37 `Creature Gold Held` and 49 `Creature Experience Level`
— and hands the default arm the level pointer at `thing+0x2a`, so every other
condition is the level's. The core answers all three from the creature whose
tree fired: 36 is its health percentage, 49 its experience level and 37 the
carried gold (its treat purse, seeded by an authored record's gold) over the
shipped capacity scaled by the level's gold row. Every other kind is still
the level's.

`Create Creature` (action 1) is the one creator that names a place, and the
core had it wrong. `FUN_0050c980` case 1 reads the record as
`[Creatures.kwd id][player][level][flags][x u16][y u16]`: it takes the
player's record from `params[1]`, raises the new creature once per point in
`params[2]` (`FUN_00483630`), and hands `params[4..7]`'s tile to
`FUN_0050d960(player, creature, tile)`, so the creature appears where the
author drew it rather than at the heart. The shipped records agree: level 8
raises Salamanders at level 2 inside the Keeper's own heart room and
Mistresses and Goblins inside the enemy keepers' rooms, and level 15's records
name heroes (13, 14, 19 and 20) for the Good Player, ids the Keeper creature
table does not map. The core now creates the human's records on their tile and
at their authored level and leaves the other players' records to the keeper AI
it does not have yet. `params[3]` is not an attribute list: case 1 copies
its bits into the creature's behaviour state (`thing+0x462` bits 0, 3, 4, 5,
6 and 7, `thing+0x3e9` bits 7 and 9), bit 1 unread. The core now applies
the eight setters: each named bit stores the parameter bit's value, clearing
the constructor defaults when the parameter leaves them zero (bit 2 clears
bit 9 of `+0x3e9` and drives no `+0x462` bit).
It used to read `params[1]` — the player — as the creature, which turned every
authored army into the same creature, at the heart.

The split realms make `Set Alliance` (action 18) reachable for the first
time: realm 11's `b` and `c` maps carry thirteen of them. Its decompiled
handler (`0x50c980`, `case 0x12`) reads the first four parameter bytes as
player A, player B and a mode byte, and writes the same alliance byte into
both players' manager records (`+0x1ae + other * 0x1029`): mode 0 makes them
allies, any other mode clears it. The shipped records use players 4–7 and
mostly mode 0, with one `7,5,1` that dissolves an alliance. The core now performs it:
`ScriptState::alliances` keeps the ordered pair, and the rival pass treats
another Keeper's creatures as enemies unless the two players are allied. Realm
11's four-way war therefore plays out, and the one `7,5,1` record ends the
pact between Fabian and Faust.

Party ids in conditions 44, 45 and 64 are the authored ones, zero included:
realms 13, 14 and 17 ask about party 0, all three author a roster for it and
realm 17 also asks for its kills. The core used to read zero as "every party",
which made `party_incapacitated(0)` fold the same map back into itself and
overflow the stack as soon as one of those triggers fired; it now looks the
party up directly. The new `every_shipped_realm_steps_cleanly` test steps all
twenty retail maps for a full minute, which is how that crash surfaced; the
minute also reaches the later scripted spawns, hero walks and traps.

Conditions 10 and 13 answer as the original does: the top condition layer
reports zero for claimed and stealing creatures. 73 reads the port's group:
while possessing, 7 selects followers and a click adds the creature under the
cursor, up to variable 223's ceiling (the low byte of `0x6dda58`, shipped 8);
Ctrl+G releases them and leaving possession disbands the party, as the shipped
manual's 15.3.1 says. A grouped creature walks one step per move cooldown
toward its possessed leader until adjacent, unless the Keeper orders the group
somewhere: a right click while possessing gives every member the same
walk-to-a-point objective the script's action 15 uses
(`World::order_group_move`), and a follower resumes following once it arrives.
Left-clicking an enemy while possessing names the group's attack target — the
click handler's other path, `PossessedTargetTag` (`player+0x4c3`) with the
`0x50b3c0` tick (`PossessedTargetAttackTime`, `+0x4c5`) — ported as
`World::order_possessed_attack`: the leader and its group close on the named
hero or rival creature and strike it before any nearer enemy, until the target
dies, leaves, or its thirteen ticks run out: the per-player update
(`FUN_00480e40`) clears the tag once `PossessedTargetAttackTime +
DAT_006dd618 * 3 < FUN_0050b3c0()`, and the cadence word is 4 in every
shipped level. Level (re)init zeroes both fields (`FUN_0047f730`); the click
handler is the only writer and the remaining reader is the debug dump, so
nothing else consumes the tag. Leaving possession clears the order too
(`World::release_possession`).
`World::group_count` is the number of living Keeper creatures still in it, so
mpd3's `>= 5` record is satisfiable.
37 likewise reads the creature's carried gold — the treat purse, seeded from a
placed creature's record gold — against `Creatures.kwd` `+0xF1E` scaled by
the level's gold row (stat 6), which is the top layer's `0x491d09`
calculation. Condition 12's raiser is the sample path at `0x48209c`, where
an over-threshold thing raises 12 on its own tree; `creatures_afraid` stays
as a transition summary for saves and the GUI and is not polled as a
condition. Condition 44's corpse window is now
modelled: a fallen party member leaves a dead body that holds the kill count
back until it rots, matching the original's subtraction of things still in
the level. The six hero-gate terrain rows (28, 29, 33, 34, 36 and 37) are now
rooms too: they join the room list as `Rooms.kwd` records 18..23 under their
authored owner (the Good Player in every shipped map), and generated gates
are assigned to the Good Player so they never count for the human Keeper.
What remains for a 1:1 replacement is the per-event identity of the bare
hooks. Per-creature mana is now
shipped too: every Keeper creature pays 250 a second scaled by row 10, with
the original's 500 cap on that payment, so the port no longer relies on room
income alone. A `Turncoat` convert is now
remembered as still in its authored party's roster, because the original's
converted creature keeps its party byte; 44 and 64 therefore agree on it, and
the roster record is saved as format 33. Rooms themselves now have
identity: 25, 26 and 68 count the connected rooms of a kind rather than
folding a kind into one, so two libraries are two rooms with two `+ 1`s, and
the kind byte each record filters on is honoured. The action point conditions (39..42, 62, 69 and 70) are now
implemented in the point's own walk; the hero-party kind byte of 39 is still
open (see "the action point's own trigger walk" below).

## Recovered event records

Two trigger conditions name an original record directly, and the shipped
levels pin the encoding.

- **Condition 29, Keeper spell cast.** Parameters are
  `[0][1-based KeeperSpells record][?][player]`. The player byte is 0 in most
  scripts and 3 where the human Keeper casts; FreeDKII accepts 0 or 3 and does
  not guess at other players. The authored speech names `Create Imp` for
  record 4 and `Thunderbolt` for record 6, `Sight of Evil` for record 1 and
  `Call to Arms` for record 3, `Turncoat` for record 7 and `OneShotReaper` for
  record 13. `Summon Horny` is record 5 and possession is record 2. All 13
  campaign uses fit.
- **Condition 53, GUI button pressed.** Parameters are
  `[object kind][1-based record]`, where kind 1 is a room, 2 a creature, 3 a
  door, 4 a trap and 5 a spell. This is the same id space as the Flash Button
  action. The authored tutorials call `01 02` a Lair, `01 04` a Hatchery,
  `01 06` a Library, `01 07` Training, `04 04` an Alarm Trap, `03 05` a Secret
  Door, `03 06` a Barricade and `05 03` Call to Arms. All 36 uses name an
  existing record.

## Recovered: tagging an area to dig

`LEVEL1.str` names the verb the trigger conditions use. The tutorial tells
the player to "Tag the flashing area to guide your imps to mine the gold" and
to "Tag all the flashing area by click and drag and then release". Tagging is
therefore the player's dig order, drawn as an area, not a separate claim or
rally mechanic. FreeDKII's Dig tool now tags a dragged rectangle with
`World::dig_area`, queuing every rock, gold, gem and portal tile inside it and
skipping dug ground, rooms, doors, the heart and the hero gate.

Conditions 62 (`Action Point Tag Part Of`) and 69 (`Action Point Tag All Of`)
read that order. Their eight parameter bytes decode as
`[comparison][player][0][0][value u32]` — the same comparison byte and
`param_u32(4)` value every other counted condition uses. All 32 records of type
62 and all 5 of type 69 across the campaign agree with that split: byte 1 is 3
where the human Keeper is player 3 (level 1, level 2) and 4 on `Secret5`, whose
players table has two non-AI keepers; the value is the authored threshold. Level
1 uses `01 03 00 00 0f 00 00 00` (fewer than fifteen) and
`01 03 00 00 09 00 00 00` (fewer than nine), the sizes of its 3x5 and 3x3 lair
caves, and type 69 is authored with no comparison at all
(`00 03 00 00 00 00 00 00`).

The count is measured inside the point that raised the condition: 62 counts
the point's tiles that are in the imp task lists (task types 1 and 2), and 69
compares that count with the point's tiles whose terrain can be tagged. Both
live in the action point's own trigger walk, not the level's (see "the action
point's own trigger walk" below).

The repeats model the core implements was checked against the same code: a
node with repeats 0 is created disabled; the walkers index the nodes by signed
id in two 0x14-byte tables, skip entries whose state bit 0 is clear, and hand
a condition's repeats byte to its child chain as the walk's mode. An action
under mode 1 clears its own state bit after one run, while any other mode
leaves it running for as long as the condition holds. The generic walker's
condition decrement (`0x50c081`) is unreachable because the child walk it
tests answers zero on every path (`0x50c107`), so conditions stay live for the
whole level. That is what lets MPD6's three-second win timer sit under a
`repeats = 1` score condition and still be polled.

## Recovered: the action point's own trigger walk

An action point is not only a place the level's conditions ask about: it runs
its own chain. `UndefinedFunction_004a7150` (the point's per-tick update,
reached through its vtable slot `0x65e750`) reads `AP+0x34` as a `u16` trigger
id and, when it is not zero, calls `FUN_004a7830(id, *(byte *)(AP+0x36))`.
That walk follows positive ids through `FUN_0050bf40` and negative ones through
`FUN_0050bfa0`, evaluates conditions with `FUN_004a78e0` (`in_ECX` = the point's
Thing) and performs actions with the base performer `FUN_0050c980` only, then
clears node state with `FUN_004fd0a0`.

`FUN_004a78e0` switches on the kind byte and falls through to the level's
`FUN_0050c120` for every kind it does not name; its cases are 39, 40, 41, 42,
62, 69 and 70, and they read the point's inclusive rectangle as `u16`s at
`AP+0x38/0x3a` (start) and `AP+0x3c/0x3e` (end). The semantics are in
`docs/reversing-dkii-exe.md`; `FreeDKII` reads the `u16` at `Things.kld`
payload `+20` as the trigger id and gives every point its own walk in
`World::run_script`. The level's walk skips the nodes the point chains reach,
because the original's level evaluators have no case for any of the seven
kinds and would otherwise run their actions twice.

Level 1 pins it: AP 20 is the 15-tile cave the tutorial digs and claims — it
passes Claim All Of only when every tile is the player's, counts its own
tagged tiles (`<15`), and compares the terrains it names (Rock 2, Reinforced
Wall 9, Hatchery 13); AP 21 is its 9-tile neighbour with the same `claim all`
and `tag <9` pair. Every one of the 972 shipped action points names an
existing node. Condition 39's good-creature byte names a hero creature id
(`Secret1Triggers.kld` uses 74 with category 6, which matches no shipped
creature, so those two records count zero as the original does). Placed and
party heroes keep their authored `Things.kld` species id (`hero_species`,
saved in format 66) and condition 39 compares that exact byte; a generated
hero with no authored record falls back to its kind's canonical id. Condition
42 also keeps the terrain the map authors: `Grid` stores the authored
`Terrain.kwd` code beside the tile type, so Reinforced Wall 9 and the bridges
17/26 answer
with their own code; water, lava and bridges are their own tiles now, while
the rock variants still share `Rock`. The loader copies the map's code, a dig, claim or build writes the
canonical code of the tile it makes, and an Alter Terrain action writes the
code it names.

Ownership is stored per tile, as the original stores it. A `Map.kld` tile's
second byte is its owner; the loader copies it for the terrain that can be a
slab (codes 8–26, plus Claimed Vault 32 and Hero Stone Bridge 36) and treats
the editor's neutral slot 2 as no owner, so level 1's heart and reinforced
walls stay player 3's and its Good Player tiles stay player 1's. The Keeper
writes its own id as imps claim path and a portal, rooms go up and a door is
hung; selling returns the tile to floor without dropping the claim. Saves
carry the authored codes and the owners (format 16), and a save written
before owners were stored rebuilds them from the tile types it could have
claimed.

Mana vaults used to be folded into plain floor, which let rooms be built on
them and gave no mana. Both `Mana Vault` 31 and `Claimed Vault` 32 are now
`Tile::ManaVault`: walkable, refused by `World::build` as the manual's "may
not be built upon" (7.8), and counted for the Keeper's mana supply when the
tile's stored owner is the Keeper — the handwritten terrain is the claim
(10.1.1.3). The rate is shipped rather than a stand-in: `Terrain.kwd` record `+0x19c`
reaches the pool through the terrain definition's `+0x254` and the tile-type
entry's `+0x187`, and the shipped rows are 100 for `Claimed Vault`, 1 for
`Claimed Path` and `Reinforced Wall`, and 0 for the other thirty-five —
`Treasury` among them, so no room generates mana and the port no longer gives
one any. Each claimed vault tile pays 100 a second and each claimed path tile
1, in the `ManaGainPerSecond` term the original adds before the cap;
reinforced walls pay nothing in the port because it folds them into rock, and
the bridges, whose rows also ship 0, are worth 1 in the original because
`0x44e630` grants a unit while a bridge thing stands on the tile — which is
the unit the port already pays for its folded bridge floors. Creature income
is
shipped: each of the Keeper's creatures pays the `Creatures.kwd` word at
`+0xF18` (250 in every row) once a second, scaled by mana row 10 and capped
at variable 235's 500. The original clamps its heart, basic and creature
terms together; the port's tile rate stands in for the first two and stays
outside that cap, so only the creature payment is bounded by it. What the
executable calls the pool is player `+0xfe6`: the mana clock at `0x4b7380`
adds it to basic mana `+0xfea` and one-shot gain `+0xff2`, caps the sum at
variable 235's 500 and subtracts maintenance, which `0x4b7a60` sums from
the imp and trap upkeep words `+0xfda`/`+0xfde`. Claiming a tile adds a signed word `+0x187` from the claimed
thing's definition record (the table at `0x6cd1a0`, indexed by the tile's
type byte `+0xa`) to the pool (`0x44e5d7`, `0x44e61f`), and `0x4b7db0` moves a
creature type's `+0x5c` word between imp upkeep and the pool when an imp
comes or goes; the tile payments above are that per-tile term itself, and no
other writer of `+0xfe6` exists, so a room cannot raise it. Variables 166 and 167 are
named "Dungeon Heart max mana increase" and "Dungeon Heart mana generation
increase per second" and hold 32000 and 30, while the clock's gain cap is variable 235's 500 and
the full bar is variable 222's 200000, so an "increase" value is not the
pool itself and 30 is not established as a per-second heart rate. An imp that stands on
an unowned vault claims it (owner written, tile unchanged), which is the
only route the 53 authored unclaimed reservoirs have to a first Keeper;
vaults already owned by a player cannot be taken this way.

Format 17 adds the map's identity: `level_code` (such as `11c`) and
`map_part`. Format 18 adds the owning player beside every saved door and
trap. Format 19 adds a magic door's remaining recharge; older saves load it
as ready. Format 20 adds a trap's remaining recharge beside each saved
trap; older saves load it ready. Format
21 adds a creature's fear timer and a hero's frozen and fear timers. Format
33 adds the party members a `Turncoat` spell converted, beside the roster it
subtracts them from; older saves load that list empty. Format 34 appends row
10 (the mana contribution) to the saved curves; older saves default it to
100 %. Format 44 adds row 6 (the gold-capacity row) to those curves, defaulting
it to 100 % in older saves, and a `group` line of creature ids; older saves
load an empty group. The scale row 29 is now saved as an eleventh curve
row (110 words); older saves load its words as the default 100 %. The
original splits realm 6 over `Level6a`/`Level6b`, realm 11
over `level11A`/`level11B`/`level11C` and realm 15 over
`Level15a`/`level15b`; each map ships its own `_BRIEFING.str`, `LEVEL*.str`
and speech bank, so each is a mission. `parts()` orders them (`a`, `b`, `c`)
and FreeDKII plays every part before the next realm, carrying the surviving
army over as it does between realms. A save reloads the script of
the part it was written in rather than the realm's first map.

## Recovered: room furniture counts the room's furniture objects

Condition 68 (`Player Room Furniture`) is polled by the big evaluator's
`case 0x44`, and it walks the same list condition 26 (`Player Room Size`)
does:

```c
for (room = rooms(Level + 0x36); room; room = rooms(room + 8))
    if (params[1] == 0 || params[1] == *(char *)(room + 0x18))
        sum += *(ushort *)(room + 0x64);
```

Condition 26 takes the maximum of the same rooms' `room+0xa4` with the same
filter, which pins both the list and the filter: `params[1]` is a `Rooms.kwd`
record (zero keeps every room), not a player — the player is the level's own,
whose room list `Level+0x36` is.

`room+0x64` is a furniture count, not a tile count. `Room::Update`
(`FUN_004d9550`) recomputes it through `FUN_004d8fc0` every tick, and the
per-tile change handler `FUN_004e1dc0` and the level update `FUN_00500220`
call the same function, so the field is always current. `FUN_004d8fc0`
switches on `room+0x18 - 3` through the jump table at `0x4d93b0` and stores
one measure per kind:

| `Rooms.kwd` | room | stored value |
| --- | --- | --- |
| 3 | Portal | 0 |
| 6,7,10,15 | Library/Training/Workshop/Casino | 1 + objects (0 if none) |
| 12 | Torture Chamber | furniture objects |
| 11 | Prison | `0xffff` |
| 14 | Graveyard | tiles where the placement gate returns nonzero |
| 13, 16 | Temple, Combat Pit | tiles where it returns zero |
| 4, 5, 8, 9, 17+ | Hatchery, Heart, Wooden Bridge, Guard Room, Stone Bridge, hero gates | the room's tiles (`room+0xa4`) |

A furniture object is an entry in the room's own list at `room+0xe`; entries
link on at `thing+0x129`, carry their type at `thing+0x12b`, and count when
that byte is one of the six at the room definition's `+0x431`. The placement
gate `FUN_0044cc60` explains the counts: it reports a room tile that still
wants furniture. It first requires `tile+0xc == 0xff`, the 8-bit same-room
neighbour mask covering all eight neighbours; things standing on the tile
play no part. Portal, Heart and both bridge kinds never want any; Guard
Rooms, Workshops and Casinos only want alternate tiles
(`(x + y) & 1 == room+0x7d`, the parity of the room's leftmost interior
tile); a Graveyard rejects a tile already holding a crypt; every other kind
accepts any interior tile. Furniture therefore lands on qualifying interior
tiles — the same one-per-tile the level's own lines promise ("Every bookcase
in your Library will attract another Warlock"; build the Training Room four
by four "so that there'll be targets") — while the second auto-list block
adds wall-edge objects.

The five shipped records name rooms 6, 7 and 10 — Library, Training Room and
Workshop — and compare the sum with one, so they only ask whether the room
exists: `>= 1` in level 2 and level 3, `< 1` before the tutorial room is
built.

The core recovers the player's room list from the grid: each room is an
orthogonally connected group of tiles of one kind, so touching rooms merge and
two rooms of one kind with rock between them stay two, and it sums
`FUN_004d8fc0`'s value over every room of the kind, so two separate libraries
report two `+ 1`s. Only interior tiles with all eight neighbours in the room
pass the gate; the second auto-list block adds more objects against aligned
rock walls.

A tile joins the list only when it is the human Keeper's (`owner ==
keeper_id`) or carries no owner byte at all — the levels FreeDKII generates
and a save written before owners were stored have none. The maps author the
other players' rooms: level 3 ships a Good Player treasury (owner 1) and
level 8 a Neutral Player casino (owner 2), and the scripts gate on
`Treasury = 0` and `Casino = 0` through condition 25, so counting every room
tile would satisfy the tutorial before the player built anything. The
Neutral Player is a real `Players.kld` row (`level1Players.kld` names it), so
a room on the editor's neutral slot keeps owner 2 in the grid; neutral path
and wall tiles still report no owner, the reading the action point conditions
were verified against.

The Portal and the Dungeon Heart are rooms of the list too, though the build
menu offers neither: `FUN_004d8fc0` has a case for both, and shipped scripts
test them — `Portal = 0` in level 1 holds only until the Keeper's imp claims
the portal, levels 2, 3 and 8 ask `Portal >= 1`, and levels 1, 2 and 3 ask
`Heart = 0`. A claimed portal is the player's room and an unclaimed one is
nobody's; a map's heart is a 5x5 room thing, so it reports 25 tiles, the value
`room+0xa4` holds.

Condition 24 (`Player Room Slabs`) is the same list counted as tiles: case
`0x18` sums `room+0xa4` over the rooms whose kind byte matches `params[1]`
through `FUN_004bcf50(kind)`, or over every room when the byte is zero. Level
1's script uses both forms — `Lair < 15`, `Hatchery >= 9` and a zero kind at
`<= 10`.

The neighbour-mask gate is modelled, including the Graveyard's crypt exclusion
and the parity of the room's leftmost interior tile. Structural handlers run
before the two auto-list blocks: Guard Room posts (70) and Workshop pillars
(80) sit on corner masks with exact sin/cos offsets; Hatchery coops (35) use
`min(tiles/6, 36)` attempts and squared spacing of at least 3; Temple
candlesticks (111) spawn four per matching corner plus an altar (66) on a
fully interior qualifying tile; Prison places door 109 and bar 116 and Casino
places adjuster 95 on the first gate tile whose north three fail the gate.
The first block places from the handwritten auto list on gate tiles (with the
Torture Wheel's angle from the clock), and the second places wall-edge objects
from `FUN_0044cd80`'s aligned-rock rule with the recovered cardinal facing and
offsets, including the kind-62/63 wheel child and kind-29 map-RNG step. The
Library, Training Room, Workshop, Casino and Torture Chamber furniture counts
come from those objects; Graveyard crypts are excluded from free capacity.

All of these objects are rebuilt every tick in global scan order, consuming
the persistent map RNG (`state*0x19660d+0x3c6ef35f`, draw `ror 13`) for
Hatchery coops, Graveyard crypts (`tiles/10` rolls over qualifying interior
tiles) and kind-29 placements. A raised Vampire picks a rolled crypt tile when
one exists and otherwise takes a free tile. Save format 63 stores `map_rng`
and each room's `crypt <owner> <anchor_x> <anchor_y> <x> <y>` lines, so a
reload restores the same crypts and RNG state.

The Wooden and Stone Bridges
(records 8 and 17) are now rooms too: their `WoodenBridge`/`StoneBridge` tiles
join the room list as connected rooms and report their tile count. No shipped
record reads a bridge room, but conditions 24 and 68 count them like any
other room of the player's list.

## Recovered: flashing an area for the player

`FlashAP` (action 16) names one action point in its first parameter and
`RevealAP` (17) does the same; both fill `ScriptState::revealed`. `FlashButton`
(action 9) shares their byte codes but is not an area: its shipped records are
`[object kind][1-based record][1][0][mode]`, the same pair `GUI Button Pressed`
(condition 53) reports, with kinds 1 room, 2 creature, 3 door, 4 trap and 5
spell. It used to be read as an action point number, which would have outlined
whatever area happened to share the button's record number; it is now logged
and kept out of `revealed`. The viewport pulses the perimeter of every flashed
action point in gold, which is what the tutorial means by "the flashing area".
Only the perimeter is drawn because an authored point can cover thousands of
tiles. A flashed palette button pulses the same way on the command bar: its
object kind picks the tab (rooms, creatures, workshop doors, workshop traps or
spells) and its record picks the entry, so a `GUI Button Pressed` objective
points at the button itself.

## Recovered: the player's slap count

Condition 71 (`Player Slaps`) is a running count, not a bare event. Secret
level 1 records `03 00 01 00 0b` — equal to eleven — and its child plays a
speech and loses the realm, and the melee map `mpd1` records
`05 00 01 00 32` — at least fifty — then sets a flag and runs `SlapLimit`. The
first parameter is the comparison, the second the player (zero for the local
player, as in `Keeper Spell` casts, which the campaign encodes as player 3),
and the fifth the count; byte 2 is a mode the shipped records always leave at
one. `World::slap` already counted slaps for conditions 5 and 60, so condition
71 compares that number with the authored value.

## Recovered: three trigger walks over chained layers

The trigger tree is walked by three near-identical routines, each entering the
same pair of layer chains at a different depth:

```text
conditions:  FUN_00491c50 -> FUN_004bdbb0 -> FUN_0050c120
actions:     FUN_00491e30 -> FUN_004be6b0 -> FUN_0050c980

FUN_00491b30(id, once)  called from 0x4829ab             enters at the top
FUN_004bda30(id, once)  player tick, player+0xfe2         enters at the middle
                        (0x4b0a92)
FUN_0050c000(id, once)  level tick (0x4ff3d7)             enters at the base
```

Each layer handles its own types and delegates the rest down the chain, so a
type is performed if any layer on the walk's chain claims it. All three walks
look a negative id up in the action array, test state bit 0, perform the row,
clear the bit when asked and recurse into the row's `child`; an id that is not
in the array falls back to the array's first row.

Every layer's `default` is the next layer down (`FUN_00491c50` calls
`FUN_004bdbb0`, which calls `FUN_0050c120`; likewise for actions), so the base
pair is the schema and the upper pairs are the extra cases.

The middle action layer is what gives the table its remaining entries: 10
`Win Game` (`FUN_004b5020(2)`), 11 `Lose Game` (`FUN_004b5020(3)`), 24
`Play Speech` (`FUN_004ba8e0(0x14, player, params[0], 0, params[1] == 0)`), 25
`Display Text String` (a recovered no-op, now recorded as performed), 26
`Zoom To Action Point`, 37 `Set Portal Status`, 38 `Set Widescreen Mode`
and 50 `Set Slaps Limit` (both performed, described above), 42 `Make
Objective`. The base performer it wraps covers
22 `Alter Terrain Type` and the rest of the visible-state actions, and logs
`Unhandled Trigger Action` for everything no layer claims. The top layer
`FUN_00491e30` adds ten: 15 `Set Objective`, 20 `Attach Portal Gem`, 21 `Force
First Person`, 29 `Make Hungry`, 30 `Show Health Flower`, 33 `Alter Speed`, 35
`Remove From Map`, 36 `Set Fight Flag`, 42 `Make Objective` and 43 `Zoom To`.
Of these the port performs 29, 35, 36, 20, 21, 30, 42 and 43: a creature's
or hero's own tree makes that creature hungry at once, takes it off the map,
sets or clears its fight flag, gives it the realm's Portal Gem, possesses it,
marks it as an objective (or clears that mark), or looks at it, and 30 raises
the health flower over the Keeper's creatures for its authored seconds. The
six-slot objective table is
`ScriptState::objective_marks`, saved with the game and drawn as a gold marker
over the thing, the action point or the Keeper's heart; the player walk's own
form fills a slot with the player's id at `+4` and type zero, which the port
marks over the human Keeper's dungeon heart.
No action kind the campaign performs is unhandled by all three.

Action 15 (`Set Objective`) is used 554 times in the campaign and is handled
only by the top layer: `FUN_00491e30` case 0xf takes a creature kind from
`params[1]` and a player index from `params[0]` for the local player and calls
`FUN_00484360(kind, value, kind)`. That is the shape FreeDKII already acts on,
so the creature-order behaviour stays; the earlier plan to delete it came from
seeing only the base performer.

The campaign uses 38 of the 51 action types — 3, 5, 12, 13, 19, 25, 29, 36, 39,
40, 41, 46 and 48 never appear — and 45 of the 75 numbered condition targets,
so the editor-only surface that no shipped map exercises is small.

That last point corrects an earlier note: speech, win and lose are unhandled
only by the **base** performer, which is what the level/global walk calls. They
are real actions, so FreeDKII keeps performing them and its `compare` matches
the shared comparison helper `FUN_0050d7c0` (`1 <`, `2 <=`, `3 ==`, `4 >`,
`5 >=`, `6 !=`, otherwise false) instruction for instruction.

## Recovered: the terrain action writes one tile

Action 22 (`Alter Terrain Type`) is `[terrain][player][0][0][x u16][y u16]`,
one tile per record. The handler is the case the action dispatcher jumps to for
type 22 (`DKII.exe` 0x50d278): it reads the tile at `(x - 1, y - 1)`, compares
that tile's terrain byte with the **first** parameter and returns when they
already match; otherwise it writes the terrain to the tile. The **second**
parameter indexes the player array 1-based — the handler scales it by the
0x1029-byte player record before the write — so the earlier reading of that byte
as a mode is wrong.

The shipped records confirm both fields without needing the decompiler: the
campaign uses terrain 2 (*Rock*) in level 1 and terrain 3 (*Water*) along
level 15a/15b's corridor, the secret maps use 5 (*Lava*), 8 (*Claimed Path*),
9 (*Reinforced Wall*) and 17 (*Wooden Bridge*), and the player byte is 2, 3 or 4.
The record count (166) and the exact tiles match the authored maps.

Earlier code read the first byte as a mode and the second as an action point and
filled that whole area with dirt; it now writes the one tile through the same
`tile_for` mapping the level loader uses (`freedkii_core::tile_for`, re-exported
by `freedkii-level`).

## Recovered: the install's high-score table

The frontend keeps `Data/Settings/HiScores.dat`, and the retail file pins the
whole layout: ten fixed records of 76 bytes, ordered from the highest score
down, with the unused slots left zero.

```
+00  score  u32, little endian
+04  name   UTF-16LE, 31 characters, NUL terminated
+42  level  UTF-16LE, 5 characters, NUL terminated
+4c  the next record
```

The level field is the map's own code, written lower case without the `level`
prefix. The shipped rows hold `20`, `19`, `18`, `17`, `14`, `11c`, `8`, `6a`
and `2`, which name `Level20`, `level19`, `level18`, `Level17`, `Level14`,
`level11C`, `level8`, `Level6a` and `level2` in `Data/editor/maps`. So the
original records the split missions as `11c` and `6a`, not `11` and `6` — which
is why FreeDKII takes the code from the map file it actually loaded rather than
from the level number.

The shipped table round-trips byte for byte, which is the test that pins the
layout. FreeDKII lists it with `freedkii hiscores`, and a won realm is offered
to a table of the port's own: the row enters above the first lower score, equal
scores keep the older row first, and the list is cut back to ten rows.

The name written is `Player`, the campaign's own name for the human Keeper in
`Players.kld`; the original asks for one in the frontend instead.

The install's file is never written. A rebuilt table goes to
`$FREE_DKII_SCORES`, else `$XDG_DATA_HOME/freedkii/hiscores.dat`, else
`~/.local/share/freedkii/hiscores.dat`, seeded from the shipped rows so the
list reads the same. That is a change from the port's first behaviour, which
rewrote `Data/Settings/HiScores.dat` in place: a playthrough then edits the
player's install, and this one overwrote two of the original's rows (51205 and
49785 in place of 40000 and 20000) before it was caught. The install is the
player's; the port keeps its own records.

## Recovered: the temple's sacrifice recipes

`GlobalVariables.kwd` variable id 43 (`SACRIFICES_ID`) ships the Temple's
sixteen recipes; the Temple itself is room kind 13 in `Rooms.kwd`.

Each table record is `[type1][id1][type2][id2][type3][id3][reward][speech]`
followed by an `i32` reward value. The executable copies the table into the
world at `world+0x2e00`, one 31-byte entry per recipe (`world+0x639b` holds the
count; dump loop `FUN_0050be80`, `FUN_0050b54`), laid out as

```
+00  item[0]   u32 type, u8 id at +04
+05  item[1]   u32 type, u8 id at +09
+0a  item[2]   u32 type, u8 id at +0e
+0f  item count  u8
+13  reward       u8   1 creature, 2 object
+17  reward data  i32  Creatures.kwd / Objects.kwd record
+1b  four spare bytes to +1f
```

A Temple keeps the victims in three item slots at `room+0x49`, `+0x4e` and
`+0x53` (the same `(type u32, id u8)` pairs), a FIFO at `room+0x58` (head,
`0xff` when empty), `+0x59` (tail) and `+0x5a` (length), and effect counters at
`+0x5b` (mist), `+0x5c` (idle hand) and `+0x5d` (last splash tick); its
initializer zeroes those, and `FUN_004e6020` gives the creatures in the slots
job `0x6b` (107).

The shipped sixteen, with `Creatures.kwd`/`Objects.kwd` names:

| ingredients | reward |
| --- | --- |
| 2 Vampire | Bile Demon |
| 2 Troll | Warlock |
| Black Knight + Warlock + Firefly | Imp |
| 2 Salamander | Mistress |
| 2 Dark Elf | Troll |
| 2 Warlock | Goblin |
| 2 Rogue | Salamander |
| 2 Skeleton | Dark Elf |
| 2 Black Knight | Vampire |
| 2 Bile Demon | Rogue |
| Dark Angel + Firefly + Knight | Reveal Map |
| 3 Monk | Mana Boost |
| Bile Demon + Dark Elf + Warlock | Receive Imps |
| 2 Dwarf + Mistress | Make Safe |
| Dark Elf + Bile Demon + Warlock | Receive Imps |
| 2 Mistress | Skeleton |

FreeDKII plays the ten recipes whose every ingredient and reward is a Keeper
creature, matching the waiting creatures as a multiset (the slots are a set;
the queue only fixes arrival order) on the first two, then the first three. A
captured hero fills a slot too: lift a prisoner out of a prison with the Hand
and put it on a temple tile, and the matcher counts creatures and captives
together; a captive waiting there is not turned into a skeleton. That makes
all five object recipes payable — Mana Boost (3 Monk), Make Safe (2 Dwarf +
Mistress) and Reveal Map (Firefly + Dark Angel + Knight) join the two Receive
Imps recipes. Firefly (record 12) and Rogue (24) are modelled as their own
hero kinds, with health and damage read from their `Creatures.kwd` records;
their range, pacing and bounty follow the fairy and thief they used to be
folded into.

The effects are the recovered bodies of `FUN_0049aee0`. Mana Boost adds the
shipped 50000 (variable 28, `DAT_006dd640`) clamped to the bar; Receive Imps brings ten level-5 imps (variable 188 ships 10; the
four recovered level-ups are the body's); Reveal Map is logged but
changes nothing, because FreeDKII draws no fog of war, while Make Safe repairs
the walls beside the Keeper's ground through the same wall health the map
specials use. The other recovered specials run only from the map-placed
pickups described in the Things section, because no shipped recipe grants
them. The waiting creatures are the creatures themselves, flagged
`sacrificing`, so lifting one back out of the temple is always possible; save
format 48 writes the flag, the recipe table, the staged specials and the
staged spell books.

## Wall health and creature spells

Every map tile carries the wall health the original keeps in the word at tile
`+6`. The terrain loader `0x565020` copies the `Terrain.kwd` word at `+0x1FF`
into the terrain definition's `+0x2B7` (`0x56504f`), and the map seeds each tile
from its authored code: Rock, Gold, Dirt and the claimed path 660, Gems 100,
Reinforced Wall 900, room floors 10,000, both bridges and both mana vaults
2,000, hero lairs 660, hero stone bridges 208, the three 2x2/3x1/first hero
gates 100, the front-end gate 144, and the sealed scenery and claim scan 1.
`FUN_0044bab0` subtracts damage from the word, clamps it at zero and collapses
the tile through the terrain row's collapse byte at `+0x1DA`, a 1-based
terrain code: Rock (2), Gold (6) and the claimed path (8) name Dirt Path (3),
Reinforced Wall (9) names Rock (2), and Gems (7) names Gems. Both digging
paths use that table, so a dug reinforced wall leaves rock behind and its
order stays queued for a second layer, while a mined gem seam is removed as
Dirt — the row's self-collapse would otherwise leave the seam standing, so
removing it is port policy.

An ordered imp dig now uses that health. Each action swing subtracts the
recovered ownership power scaled by the creature's work factor — -104 own,
-4000 neutral, -7 enemy, -624 non-Imp — through `dig_work_for_creature`,
and the wall opens only when the word reaches zero. The dispatcher clears
its action block on the same call and the AI reissues it, so one swing
lands per tick rather than waiting on `CREATURE_MOVE_COOLDOWN` or an
animation stand-in; breach awards still happen only on the collapse. Seam
payouts follow the recovered mine handler described above instead.

An imp travelling to a distant order digs the same way (`burrow_step`). Rock
in its path is worn down at the same per-turn rate and only opens when its
word reaches zero, so a wall is never crossed in a single step; walking onto
a gold or gem seam leaves it for a dig order rather than mining it in
passing. A tile opened this way that borders another player's ground raises
the "Player Enemy Breached" count exactly like an ordered dig. The pace is
therefore the same minutes of work the original spends: on the retail level 1
layout, a gold seam nine tiles from the heart opens at tick 7,073 and a rock
tile in the far corner at tick 12,329, both counted at the twelve ticks the
engine runs per game second.

Creature magic now takes each caster's list from its three shipped spell slots:
Warlock Fireball, Heal Creature and Firebomb (levels 1, 2 and 8); Dark Elf
Arrow and Guided Bolt (1 and 8); Mistress Lightning, Freeze and Hail Storm (4,
8 and 10); Salamander Spit and Fireball (4 and 8); Dark Angel Hail Storm (8).
The slots name 1-based rows of `CreatureSpells.kwd`, and each row's power
(`+0xC8`) is what its shot delivers: the cast copies it over the spawned shot's
`Data1` (`0x490777`), and the generic impact subtracts `Data1`, so the
`Shots.kwd` row's own `+0x98` never reaches a creature spell. The shipped powers
are Fireball 300, Firebomb 600, Lightning 300, Guided Bolt 300, Arrow 300,
Salamander Fireball 225, Salamander Spit 150, Disruption 990, Reaper Fireball
300, Drain 25 and Heal Creature 1000. The two Hail Storm rows are the exception:
their `+0xC8` is 10 and 12 while the cloud they spawn fires 25-damage instant
hits, so the port keeps 25 and records the ambiguity. A creature heal adds its
1000, clamped at the target's maximum, rather than filling the bar, and a
creature Freeze holds its target for `power × cadence` turns: the Mistress's 10
is 40 turns, ten game seconds, instead of a flat port value. The freeze *trap*
lasts its own shipped 12 the same way — the trap fire routine stamps the
definition's value into the shot's `Data1`, which the freeze impact multiplies
by the cadence — so the trap holds an intruder for twelve game seconds. The Dark Angel no longer gets a Firebomb: its shipped
slots are Disruption, Hail Storm and Skeleton Army, and all three are now
modelled. Skeleton Army (record 22, level 10, power 9) fires
`Skeleton Army Shot` (record 54), whose impact slot 34 (`0x4A6BC0`) marks the
shot and spawns follow-up shot 2 `Create Creature` with the caster's `Data1`
(9, the Skeleton species) and `Data2` (record `+0xCC`, 3). Slot 1 (`0x4A46E0`)
loops that count and places one level-1 Skeleton per step on the shot owner's
side near the target; the port spawns three such Skeletons using its nearest
free tiles rather than reproducing the engine's trigonometric arc offsets.
Three generically named rows are modelled because the creature slot
tables themselves name them: the Vampire's Drain (record 10, slot level 8,
power 25), the Dark Angel's Disruption (19, level 4, power 990) and Horny's
Reaper Fireball (38, level 1, power 300, 8 ticks from 2539 in 12.12). Drain is
the one recovered effect: slot 35 of the shot-impact table moves `Data1`
percent of the caster's level-scaled health out of the target and into the
caster, clamped to what the target still has, so its shipped 25 is a
percentage, not damage. Disruption and Reaper Fireball are solid shots whose
`+0xc5` byte is 7, so the collision handler applies their power as damage.
The Vampire's Slow (record 8, level 4) is recovered too: slot 4 of the impact
table (`0x4A4F40`) calls `0x485010`, which reads the shot's `Data1` as a
percentage of current speed (`speed * Data1 / 100`) and `Data2` as the timer
in engine turns (`Data2 * cadence`), clamps the result up to a quarter of the
definition's base speed (`def+0x5B4 >> 2`) and down to four tiles, and stores
it in `SpeedChangeTimer` (`+0x458`); that timer counts down once a tick and
restores the base speed at zero (`0x48625D`). The shipped row carries power 20
and `+0xCC` 15, so the target walks at a quarter pace for fifteen seconds, and
a second cast landing while the timer is still running does nothing. The port
moves at one tick in four while the timer runs. The Monk's Haste Creature
(record 13, level 4) and Imp Haste (record 37, level 4) use the same handler
with `Data1` 150 and `Data2` 15: 150 percent speed for fifteen seconds, stored
in the shared SpeedChangeTimer slot and distinguished by a high bit in the
port. One shipped
row is still modelled as port policy, because its kind is
shipped but its size is not: the Bile Demon's Gas Cloud and Gas Missile
(records 5 and 6, levels 4 and 8) put the target to sleep for `SLEEP_DURATION`
(ten seconds). The gas is shipped as a sleep: the Gas Missile's effect word is
row 66 of `Effects.kwd`, `Snorring z's`, and a sleeping target neither moves
nor fights. That duration ships nowhere, so the constant is FreeDKII's own
scale, like the freeze and fear traps'. A creature's gas sleep rides the
existing stun clock. The Vampire's Raise Dead (record 20, level 10) is
recovered from slot 18 of the shot-impact table (`0x4A57A0`): it walks the
impact tile's thing list for class-6 dead bodies, calls `0x4AE430` with the
spell's power 9 (the `Creatures.kwd` Skeleton row) and the shot owner to spawn
a level-1 Skeleton on the caster's side for each corpse, and destroys every
corpse whether or not a spawn succeeded. The port models the rise, consumes
all corpses on the impact tile, and treats the dead bodies' neutral owner as
hostile in the Raise Dead picker; its own creature pool has no 448-slot cap,
so it does not model a failed spawn. The Dark Elf's level-4 `Knives` (record
18, power 450) is now cast: the cast overwrites the shot's `Data1` with the
spell's power (`0x490777`), so the row's zero in `Shots.kwd +0x98` does not
make it a 0-damage cast. Imp Haste (record 37, level 4) and Imp Teleport
(record 36, level 8) are modelled from the flag `0x40`/`0x20` immediate
branches: Haste calls the speed handler on the imp and Teleport moves it to
its owner's Heart, and both stamp the slot's repeat clock without starting a
shot. The possession click handler (`0x5083e0`, command `0x1a`) now has
its spell-slot path too: the click word's top nibble selects row 0, 1 or
2, while slot 3 without bit 27 adds to the group and bit 27 runs the
already-ported attack order. `World::cast_possessed_spell` applies that
explicit row through the same repeat gate, immediate branches, self
override and picker as the automatic walk; unlike the automatic walk it
does not test the row's minimum level, because `0x484d40` tests only the
row id and clock. The click handler's no-target branch (`0x508e2d`) is
modelled too: it stamps `+0x41a` and, unless the spell's shot type is
`0x1e` (Mistress Lightning and Fairy Lightning), starts action 15 aimed
along the click ray, waits the row's cooldown and launches a physical shot.
The shot starts at the caster's tile centre and travels in 12.12 fixed-point
substeps at the speed from `Shots.kwd` record `+0x94` (`shot_speed`; rows
whose speed is zero use 2 tiles a tick). It collides with
undug rock, doors, heroes, creatures and dead bodies; friendly casts mend or
apply status, hostile casts deal damage (doubled by Sniper Mode) and apply
status, and raise/summon casts consume a body or spawn at the impact tile.
Shots fade after ten tiles. The trajectory is tile-grid based rather than
a per-pixel hull, doors block even when open, and shots are transient. The
`shot_type` table is the shipped `CreatureSpells.kwd` byte at record `+0xE7`.
The automatic AI path still spends nothing when its picker is empty because
it starts action 16 directly (`0x459f17`). The possessed primary and
secondary commands are now ported for the Keeper kinds that reach them:
command `0x27` toggles the Dark Elf's Sniper Mode (doubling a shot's damage),
`0x1e` toggles the Vampire's bat form, `0x1b` runs Vampire Hypnotise,
which takes the nearest enemy creature in the facing cone whose definition
carries bit 16 of `+0x686`, changes its owner, and restores the previous
owner on a second press, release, or the caster's death, and `0x1c` runs the
Bile Demon's Dwarf Chucking. Dwarf Chucking picks a nearby owned Imp on the
first click and launches it along the click ray on the second. The Imp is
a `ThrownCreature` with 12.12 fixed-point position and velocity, launched at
`{cos, -sin, 0x4000}` scaled by `0x20000`; each tick runs the brain's
`f4`/`f5` velocity, wall-axis flips, the `LCG % 2000 - 1000` flip roll,
`DamageFromWallHit` health addition, `velocity >> 6` contact damage and
`50 + DamageFromWallHit` grounding damage, with a short hit cooldown and
a sub-tile carve against walls. The port uses eight substeps per tick and
`-8 << 8` per turn for gravity; the original's gravity constant and exact
box overlap are not recovered. Command `0x21` sets the run/walk mode in
`+0x3ba`; the GUI maps held `Shift` to it and `Ctrl` to the Creeping bit.
Direct possessed steps now load the shipped speed word for the mode:
`+0x5b4` for walk and `+0x5b8` for run, pacing the next step from
`ticks_per_tile` of that word. The third word `+0x5bc` is selected by
movement mode two, which the prey and fight AI use; command `0x22` only
toggles the Creeping bit and no shipped instruction reads that bit for
speed, so Ctrl does not select `+0x5bc`. While possessing, `Space` fires the
selected attack or spell and `Insert` toggles zoomed sniper view. Command
`0x1f` praying and `0x22` creeping are modelled as fields but those kinds
are not Keeper creature rows in this port, and command `0x1d`
(Rogue/Thief disguise target) and `NUM 0` lockpick/disarm/jailbreak are
likewise unreachable here. The flags, held word and charm record are
transient and not saved.
The Fairy's Wind is now cast through the recovered Cyclone impact at its
target tile: radius 3, facing turn, `0xcf` post and bit 27, with its
shipped Data2 0 damage branch. Heroes now carry a transient facing vector
(updated on every step and turned by the Cyclone like creatures), and the
`0xcf`/`0x104`/`0x105` chain now runs through the creature and hero think
paths with actions `0x40` and `0x35` and the same-call clear for
handler-less untimed actions. The `0x47beb0` vtable update to
`creature+0x2e` is still unported, and the port still has no shot layer.
The executable's own choice is recovered
(`docs/reversing-dkii-exe.md`): it walks
the creature's three-slot table at `player+0x5e1`, skips an empty row, a row whose
minimum creature level is above the caster's, and a row whose spell bit 0 of
`(+0xe8(spell id))+0x27` is clear, and keeps the **last** row that passes.
What fills that table is now traced (`docs/reversing-dkii-exe.md`):
`0x48a150` runs once per `Creatures.kwd` record (`0x512ea0` calls it), copies
three 24-byte records from that creature's settings block (`+0x11b4`, gated by
the presence dwords at `+0x26c`) into the 19-byte rows, so the rows are per
creature definition and all creatures of a species share them. The shipped
source of those 72 bytes is `Data/editor/Creatures.kwd` at record offset
`+0xDC4`: three entries of 24 bytes, spell id at `+0x16` (a 1-based
`CreatureSpells.kwd` record number), minimum level at `+0x17`, cooldown at
`+0x10`. The Warlock's `[1,14,2]`/`[1,2,8]` and the Mistress's
`[4,3,11]`/`[4,8,10]` match their Fireball/Heal/Firebomb and
Lightning/Freeze/Hail Storm lists. The port now implements that choice
literally: it walks the three slots in table order, drops a slot whose minimum
level is above the caster's, and casts the last slot that passes. The engine's
third test (bit 0 of the spell definition's `+0x27`) is bit 0 of the
`CreatureSpells.kwd` record dword at `+0xD4`; every shipped row carries it
(`0x101`, `0x109`, `0x104`, `0x84`, `0x102`, `0x122`, `0x142`), so it filters
no shipped spell. A level-1 Warlock therefore throws Fireball only, a level-2
Warlock always chooses Heal when it casts (at full health too), and a level-8
Warlock casts Firebomb instead of Fireball. The chosen slot's own `+0x10`
cooldown paces the action-16 release; the loader floors it into engine turns
(`source * 4 >> 12`) before the port converts turns to ticks: Warlock 33 ticks
(11345 -> 11 turns), Mistress 6, Dark Elf 15, Salamander 12, Dark Angel 12.
The Dark Angel's second row is its own `Dark Angel Hail Storm` (record 31),
not the Mistress's record 11, and its rows 2 and 3 ship a 0 cooldown word; the
port gives them the species' 4505 pace instead of casting every tick. A
separate per-slot repeat gate `0x484d40` compares the clock with
`TimeLastFiredSpell`
(`+0x41a+4*slot`) and refuses while `now <= last + (cast_turns << 12) / work`,
where `cast_turns` is row `+0xEA * 4 >> 12` and `work` is the live
`WorkModifier + WorkEnhancement` (`0x436980`). Warlock Fireball's 20 cast
turns at `0xCCC` give 25 turns, or 75 ticks; the timestamp is stamped when a
cast is issued and by both immediate Imp branches. The `Cast Armour` skill
(record 15, power 80) sets the target's armour timer to 80 turns; record 16
`Invulnerable` sets the invulnerability timer to 5 seconds, though no shipped
creature or hero slot selects it. The save carries each creature's spell
timer, the three per-slot cast stamps, the four status timers,
`lightning_timer`, and the slow
and sleep timers (format 73 appends the three cast stamps after
`lightning_timer`; older saves start them at zero).

The executable's cast handler has no target preference of its own: creature
action ids 16 and 31 both run `0x490550`, which fires at `creature+0x39c`. That
target is now traced to the caster's own spell routine (`0x508e07`, in
`docs/reversing-dkii-exe.md`), which starts action 16 with the thing id the
spell system's picker returned (`[edx+0x334]`) and the slot index, or with the
caster's own id when the spell record's flag bit `0x80` marks it self-targeted.
That picker is now traced (`docs/reversing-dkii-exe.md`) and the port follows
it. `0x509080` scores every candidate by how nearly straight ahead of the
caster's facing it lies, `0x1000 - dot`, and keeps the lowest score, earlier
thing first on a tie. Its third argument is the pair of facing angles the
routine fetched through `[+0x338]`, not a position. A candidate must beat a
cone seed of `cone * 0x800 / 0x168`; `cone` is `GlobalVariables.kwd` record 187
and the shipped value is 45, so the seed is 256 of 4096 and the cone reaches
about twenty degrees either side of the facing. Friend or foe comes from
`0x4b58c0` and is **inverted** for beneficial casts (bit 2 of the record's
`+0x27`), so a heal walks the caster's own side. The port keeps that rule in
`pick_along_facing`, with the score in 12.12 fixed point like the original, and
drops the old most-wounded-healer and strongest-hero policies.

The hostile arm is not a hero list. `0x509080` scans every thing and keeps
whichever the side test admits, so a rival Keeper's creatures are candidates
alongside heroes, and the cast routine is no part of the hero-sighting branch:
a creature with no hero in sight still casts at an enemy Keeper's creature or
mends an ally. Both were long-standing gaps in the port - it only ever aimed a
creature spell at a hero and only when a hero was in sight - and the two tests
`a_creature_spell_can_strike_an_enemy_keeper_creature` and
`a_creature_spell_spares_an_allied_keepers_creature` pin the new behaviour.

The creature clocks have one owner. A computer Keeper's creature used to take
the early rival branch in `run_creatures` before any of its timers moved, and
then had its attack, move, stun and freeze timers decremented in its own
`run_rivals` pass, so a frozen rival still ate, trained and worked until the
later pass ran. `tick_creature_clock` now runs once for every creature before
the rival branch, and `run_rivals` no longer carries a second copy of the
clock. A rival caster now issues its shipped `Creatures.kwd` spell rows
through the same picker when it sees an intruder out of melee reach, and it
runs the same rows out of combat so a wounded ally in front of it draws Heal.
Facing an intruder is the port's field AI, not a recovered priority; the
spell, its damage and its cooldown are the shipped table's. The rest of the rival's
field policy (target choice) is still the AI work listed under M4.

Melee cadence is no longer an open read of shipped data. The original's gate
`0x484EF0` compares the world clock with `Creatures +0x426` (`TimeLastUsedMelee`,
stamped at `0x45F43A`) plus a delay from `0x48CC60`, and that delay's base
`+0x5C6` comes from a definition field `+0x12E8` that is zero in all 44 shipped
rows. The original therefore has no table-driven melee cooldown: the pacing
comes from the untimed attack action and its animation. The port's 14-tick
`CREATURE_ATTACK_COOLDOWN` is the stand-in for that action cycle, now labelled
as such rather than as a guess at a shipped number; setting it to zero would
let every creature strike every tick.

The cone is read per level. `GlobalVariables.kwd` record 187 is the global (the
shipped 45), and a level's own `Variables.kld` overrides it like every other
rule: the shipped `Sec` and `Secret2` maps set it to **0**, which makes the seed
zero and refuses every target. `World::spell_cone` carries the merged value,
`configure_spell_cone` clamps it to a full circle, and a save stores it so a
reload cannot drift from the level.

The port also stores the facing, as the original does. `Creature::facing` turns
to each step the creature takes and to the hero it engages, a cast aims along
that vector, and the save carries it, so a reloaded creature aims the same way.
The picker reads a direction rather than a freshly looked-up hero.

The map authors no facing. The engine's facing word at `+0xf3` is an angle on a
2048-step circle - `0x200` is a quarter turn - and `0x509080` builds the look
direction as `(sin yaw, -cos yaw)`, so angle 0 is north and `0x200` east. The
creature constructor `0x49bf10` seeds `+0xf3` with `0x200` when its flag byte
is zero and with 0 for any other value, and the `Things.kld` spawn path
`0x4ad3e8` passes `1`, so a map-placed creature starts on angle 0. `Things.kld`
has no angle column to read: a Keeper creature's 28 bytes are position, gold,
level, flags, health, objective player, trigger and ids. `Creature::new`
therefore starts at `(0, -1)`, the tile step that angle names; the quarter-turn
seed is what the original gives the spawns that do not come from a map record.

Storing that step instead of the angle word loses nothing either gate reads,
because both are homogeneous in the facing: `0x50a480` compares `cross^2` with
`3 * dot^2`, and `0x509080` divides by the normalised length. Any positive
multiple of a step therefore names the same ray as the unit vector the angle's
sine and cosine tables build, so the port keeps the grid-resolution step and
turns the angle into it only where the code reads a direction.

Two more of the engine's eligibility tests are modelled. `0x50a480` is a
bearing gate before the scoring: the direction to a candidate is folded into
the facing and must lie within `facing - 0x155 .. facing + 0x155` of the
2048-unit circle, about sixty degrees either side, which the port compares as
`|cross|^2 < 3 * dot^2` with `dot > 0`. `0x449e70(from, to, 0, 1)` walks the
cells between caster and target and asks `0x449d20` about each.

That per-cell query reads a second, byte-per-cell map the level keeps beside
its 16-byte cell table, at `[level+0x18] + 4` (width `+4`, height `+8`, the
bytes `+0xc`). Two fields of the byte are now pinned. Bit `0x8` of the low
nibble is the cell's "blocks the walk" flag: `0x449d20` refuses the cell on it
(`test byte[cell],0x8`, `0x449d43`) before it looks at any thing. The high
nibble is a separate field, and it is nonzero on every cell that can hold a
creature - `0x4c7b60` returns `(byte & 0xf0) != 0`, and both `0x44b430` (the
"creature at (x, y)" lookup) and the area scan `0x4490c0` answer "nothing
here" without touching the thing chain when it is zero. Neither field comes
from the `.kld`: the shipped maps write only 1..7 into the tile's flag byte, so
bit `0x8` is never set in the file and this map is runtime state.

The map is written through two setters on that object: `0x4c7a70` stores and
then notifies `0x4c4970`, so the pathing map can follow, and `0x4c7ab0` stores
silently; `0x4c7980` allocates the byte array and zeroes it. Three callers
supply every byte. The level constructor `0x447fa0` writes `8` into every cell
(`0x447ffa`) before anything is carved, so "blocks the walk" is the resting
state. Placing a map thing rewrites the byte from the thing's `+0x17b` bits
(`0x448a40`..`0x448a83`): bit 0 gives `8`, bit `0x80` gives `1`, bit `0x100`
gives `3`, and the level flag `[level+0x62b9] & 0x40` picks the silent setter.
A creature owns its cell on spawn and despawn (`0x49d590`, called from the
constructor at `0x49c077` and the `Things.kld` path at `0x49d4c7`): with a
nonzero argument it stores `[[creature+0x2a]+0x1000] << 4`, ors `0x4` when
`[class+0x8b] & 0x40` or `[creature+0x110]` is set, and ors `0x2` when
`0x449b50` answers yes; with a zero argument it writes `0` over a cell whose
high nibble is set, and `0x49d660` later toggles just bit `0x4` as
`[creature+0x110]` comes and goes. That high nibble is the owner number, not a
footprint: `0x4a75f0` compares `[[thing+0x2a]+0x1000]` with a player index
(`0x4a760a`..`0x4a7617`), and `+0x2a` is the owner pointer kept beside the
owner id at `+0x28` (`0x4ab7a0` stores both from a 16-bit id in the table at
`0x6d95c8`, `0x4ab8b0` clears both). The id resolves to one of the seven
player records the manager allocates in `0x4b80f0` (7 x `0x1029` bytes at
`[manager+0xa]`), and that constructor writes the 1-based number into each
record's `+0x1000` (`0x4b8192`). Because the value is shifted up four bits, an
unowned cell's nibble stays zero, which is why the resting `8` reads as empty
and `0x4c7b60` tests `(byte & 0xf0) != 0` for "a creature is here".

The low nibble is a small code, not a set of flags: the tile writer `0x448a40`
stores 0, `8`, `1` or `3` from `[thing+0x17b]` bits 0, 7 and 8, and the
creature hook `0x49d590` ors on `0x4` (class trait `0x40` or
`[creature+0x110]`) and `0x2` (the tile cell's `+0xb` bit 0, read by
`0x449b50`). Nothing tests `0x1`..`0x4` for a walk decision: every indexed byte
test in the image masks `0x8`, the occupancy accessor masks `0xf0`, and the
pathing notification `0x4c4970` applies no mask. The two tile-writer codes are
the liquids - `Terrain.kwd` row 4, Water, is the only row with bit 7 set and
row 5, Lava, the only one with bit 8 - and the sole whole-byte reader is the
magic-shot line walker `FUN_004a8c00`, which compares a cell with `4`. The walk
depends on `0x8` alone, so the port keeps ignoring the rest of the nibble.

The nibble is not unused, though. `0x4bec70`, called through `[0x6935c0]` from
the per-tile lighting pass at `0x4c7c00`..`0x4caeff`, takes two cell bytes and
returns 0 when the edge between them is blocked, else `(b & 3) + 1`. It is a
visibility test, not a walk test: it rejects a cell with `0x8` set, rejects one
whose owner nibble is another player and whose `0x2` is set, and uses the `0x4`
bit together with the viewed creature's medium flags to reject other edges.
The port has no viewed-creature state, so it documents these bits and does not
model them.


Past the cell flag the query walks the thing chain on the cell (`0x44b430`
asks the level's `[+0x1d8](x, y)` for the 16-byte cell record, takes the word at
its `+0` as the handle, then follows the `+0xc` link through the table at
`0x6d95c8`) and stops the line on a class-4 thing
(`[thing+0x12]`) whose class record byte `[thing+0xf6]+0x8b` carries `0x40`.
That byte is a per-class trait byte, with `0x20` and `0x80` tested elsewhere,
and `0x40` is pinned to the behaviour rather than to a name: `0x44b4f0` drops
its per-shape footprint test for a plain `<= 0x1800` (1.5-tile) radius when the
bit is set, `0x4ac370` refuses to treat such a creature as an ordinary critter,
and the constructor branches on it (`0x49bffb`) to pick the `+0x36` or `+0x6c`
footprint block. No shipped creature can carry it: the class record is built
with the byte cleared, inside the `0x8a`..`0x96` block the loader zeroes
(`0x4ed0b5`), and nothing in the image sets bit `0x40` on a `+0x8b` byte - no
instruction ors it, and the only other stores to that offset belong to path
records, which keep coordinates there (`0x4f0fa2`..`0x4f658f`). `line_is_clear`
therefore ignores creatures entirely, as the original does for shipped data,
and blocks undug rock and closed doors. Distance uses the engine's own gates:
`squared_distance < 0x5b000 / 4096` (91 tile-squared, just under 9.55 tiles) for
the hostile scan and `< 0x31000 / 4096` (49, exactly 7 tiles) for the
beneficial one, with the engine's `jae` refusal spelled as `<`. The old
`range + 2` filter is gone: a creature starts a cast whenever it is fighting
and the picker decides.

One mapping stays approximate and is stated rather than hidden. The engine
walks five lists (the map's per-thing list, three side lists and a `'^'`-marked
one) and applies the two gates to particular lists; the port has two flat
lists, so the wide gate covers hero candidates and the tight one ally
candidates. A thing the engine would have found on an inner list at nine tiles
is therefore out of the port's ally scan, and one on a wide list at seven is
still in the hero scan.

The engine's picker can never return the caster itself: the direction to its
own tile has zero length, so `0x509080` leaves the normalised facing at zero and
scores it `0x1000`, outside the cone. A hurt caster therefore no longer mends
itself. The original's no-target branch (`0x508e2d`) starts action 15 and
still stamps the repeat clock at `0x508f19`; the port models both for an
explicit
possessed click through `CastTarget::Direction`. Shot type `0x1e` skips the
action start but still stamps the clock, so Lightning spends its repeat
gate without a wind-up. For automatic casting a picker with no answer still
starts no action and spends no cooldown, because the AI starts action 16
directly rather than through the click handler.

A cast is not instant. `0x490550` spawns nothing before
`now > creature+0x3a4 + row[+2]`, where the action starter `0x48e430` stamped
`+0x3a4` when the action was issued and `row[+2]` is the slot's 12.12 cooldown;
a waiting caster keeps its action (the handler returns 1) and a spawned shot
ends it (returns 0), so one action is one shot. The port models that wind-up:
choosing a slot records the slot and its target in `Creature::casting` and sets
`spell_cooldown` to `slot.cooldown_ticks()`, and the shot - or a heal's impact -
lands on the tick that countdown reaches zero. In the automatic path a picker
that finds no target starts no action, so it spends no cooldown either; the
possessed click path's action-15 exception above is the one divergence. A
target that has died in the
meantime ends the cast with no shot, as the handler's existence check does. The
engine's test is strict (`ja`), so its shot leaves one tick after the port's
countdown reaches zero. Bit `0x80` of `creature+0x3e5` skips the wait
altogether; the initialiser never sets it as a constant (the whole dword is
copied from the definition), the port has no state for it, and it is left out
rather than given a stand-in meaning. The save carries the countdown but not
the cast in flight, so a save taken during a wind-up costs the caster that one
shot.

The wind-up changed how the campaign gate is measured. A caster with the
Warlock's 34-tick slot needs its orders renewed sooner than once per 20 ticks,
so `every_campaign_level_is_winnable` now plays in 10-tick passes; with the
older blind pass the last defenders were re-targeted after their shot had
already left and level 14 fell.

Two holes in the harness left the late levels winning on their last fighter.
The summons of Vampire and Dark Angel - the only kinds with a room requirement -
always failed, because the harness never built their Graveyard or Temple, and
the mana left over each pass went into imps, which dig and never fight: level 13
finished with 124 imps and no fighting creature at all. The harness now builds
one Temple and two Graveyards and stops summoning imps past twelve. Every level
then wins with 30 to 55 fighting creatures left and an untouched heart (level 1
is the thinnest at 30, level 13 has 51 where it used to have none), so the gate
no longer turns on a single survivor. The test now asserts both: at least 25
fighters alive and `heart_hp == heart_max` on every level.

The executable levels creatures only through work and training (`0x4501b0`
has no combat caller), so the port's `COMBAT_XP` award of one level for a
killing blow is FreeDKII policy, not shipped behaviour. It exists so campaign
creatures can reach their shipped spell slots without a training room, and
`every_campaign_level_is_winnable` now relies on it at the early levels whose
only casters start at level 1.

### What the shipped realms do under that same player

`every_campaign_level_is_winnable` plays the port's generated campaign. The
twenty maps in a retail install are a different set, so `retail_sweep` in the
level crate's install tests plays those too with the same adaptive player:
dig every seam, build the rooms as rectangular blocks near the heart (including
the Training and Guard Rooms the older one-tile harness left out), buy a mixed
army, heal the worst-wounded creature, hold the army at the heart and strike
intruders only when they come within reach, and keep casting Keeper spells at
the first hero. The test is `#[ignore]`d because it runs about a
minute in release mode (about twenty-five minutes in debug); set `DK2_DATA`
and run it with `--release -- --ignored`.

Its latest recorded baseline (seed 23, Normal) is seventeen victories — levels
1 through 14, 18, 19 and 20 — and three defeats — levels 15, 16 and 17 —
every one decided inside 20 000 ticks (the longest, level 7, at 16 516).
Levels 13, 19 and 20, defeats in the earlier run, now win after matching the
sweep's scans and block builder to each realm's grid, accepting `Dirt` or
`Floor`, digging the seams nearest the heart first, and holding gold for the
earlier rooms in the plan.

Two victories arrive before their last wave: levels 6 and 10 at wave 0 of 10.
In level 6 the Gem's scripted carrier is the placed boss, and the `Attach
Portal Gem` action names it at realm start; the boss sits behind hero gates
and rock, so the army never reaches the chamber. The early win comes from
the Keeper's global damage spells: FreeDKII intentionally draws no fog of
war. Its Inferno lands on the clicked tile and sears heroes within its
recovered radius — the tier amount in tiles (100 bare, 125 when the click
names a thing), which covers the whole realm map, so enough mana still kills
the guardian through the wall; its Tremor deals no health damage at all, as
shipped (see `docs/TREMOR_INFERNO_NOTES.md`). Level 10 is a different case:
its map script declares victory when the human's creatures destroy rival
Keeper Asmodeus's heart (at tick 891 here), so the sweep wins that realm
before its first wave.

The defeats are a record of what one generic strategy can do on the shipped
maps, not a claim that those realms are unwinnable. The sweep now uses the
grid's own dimensions for both seams and room blocks, accepts either `Floor`
or `Dirt`, sorts seams nearest-heart-first, stops spending lower-priority
room gold when the next planned room is unaffordable, keeps the mixed army
summon plan (without buying imps past the authored workers), and aims Keeper
damage spells at the living hero nearest the heart. Levels 15 and 16 still
fall on waves 5 and 7, and level 17 on wave 8: level 15 starts poor and its
heart falls before its Guard Room and defenses mature; level 16 reaches the
higher research tiers but keeps spending its mana on the cheaper tier-0
creatures and runs out of army during wave 7; level 17 has no mined gold in
this run and its starting creatures are gone before its rooms can hold the
heart. Its printed `creatures` column counts every creature in
`world.creatures`, while `own` and `rival` count the player's and rival
sides separately.

The validation rule is now recovered: the original's validation callbacks
test target kind and ownership but never distance or sight, so a spell may
name anything the Hand can click, and the handlers' area walk starting at the
shot's landing point is now modelled: an aimed cast centres on the clicked
tile, Inferno at the recovered radius, Tremor with no health damage. Two
stand-ins remain stated port policy, not recovered rules: a bare cast (no
tile) centres on the nearest hero, and Inferno's filter reads every living
hero at that radius. The world-wide damage those levels relied on is gone for
Tremor and deliberately kept, now as a recovered radius, for Inferno.

## Open questions

1. Meaning of the `0x4C` header word and of entry `group`/`hash`.
2. `PSFB` palette. The frame table and RLE are decoded; the retail install does
   not ship the palette used by these legacy sheets, so exported colours are an
   approximation. `DKII.exe`'s loader (`0x5ac780`) neither reads nor receives
   one: it only rewrites the frame table into pointers plus packed
   height/width, so the colour table belongs to whatever draws the sheet, and
   that draw path is still unfound.
3. `.kmf` semantics: the chunk tree, vertex formats, index tables and keyframe
   lookup are decoded and every retail mesh parses, but the `HEAD` "one", the
   `CTRL` records, the mm factor and the frame-factor function are unread. Each
   geometry entry records the frame its key starts on, so a frame between two
   keys is drawn as a straight blend; whether the original eased rather than
   blended linearly is unproven. The `MAT2` texture stems (`impback`, ...) name
   no shipped PNG in this install, so meshes are drawn flat-shaded.
4. `.kwd` binary record layout (fixed-size strings visible; creature
   health/damage/pay and room/spell costs mapped). The `Rooms.kwd` record tail
   is now mapped field by field through the copier at `0x5642d0` — name, the
   eleven 84-byte art resources, the tile cost at `+0x378`, the script type
   name at `+0x3a2` and the torch mesh at `+0x3c7` — and pinned by a real-data
   test over all 23 rows; the fields the copy leaves unidentified are listed in
   the reversing notes, and room effects are exe handlers rather than record
   fields, so they stay the port's own. The `.kld` terrain, `Things`, `Players`, `Variables` and `Triggers`
   layers are decoded; the variables drive the economy and the trigger tree is
   interpreted (flags, timers, objectives, speeches, hero parties, creature
   orders, portals, terrain and win/lose). The bare `Creature Attacked` and
   `Creature Killed` hooks now read combat: a hit on a Keeper creature and a
   Keeper creature leaving cleanup, both saved in the script state. They are
   authored with no comparison or value, so the interpreter treats them as
   "has this happened yet" rather than inventing a threshold. Room
   availability is read from the level's `AVAILABILITY` rows and updated by
   `Make` actions. Keeper spell casts and palette presses are emitted with the
   records above. A prison conversion raises 9 `Creature Converted` on the new
   creature, a thief's theft raises 13 `Creature Steals` on the thief, a fear
   trap raises 12 `Creature Afraid`, and a dig through a rock, gold or gem tile
   that borders another player's owned ground counts for 57 `Player Enemy
   Breached`; that last definition is the port's, since the original's event
   source is not recovered. The camera actions 26, 27 and 31 are applied as
   viewport requests; the effect actions are recorded but ignored.
5. `.map` sound mapping files, which carry a 16-byte GUID
   (`{E9612C01-31D0-11D2-B409-00A0C993F203}`). The `.sdt` banks themselves
   are decoded; the mapping from game events to individual entries is curated
   because the original event tables are not in the level files. What a
   `*SFX.map` does carry is a 0x34-byte header (the GUID, then `1`, the record
   count at `+0x1c`, and three floats) and one array of 20-byte records. Each
   record is five dwords: an id, a word that is `1` on nearly every record
   (`21` on the single ambience record, `0` on two front-end ones), a zero, a
   value that behaves like a re-trigger interval in milliseconds (`3999` on
   every GUI and effect record, `6000` on the ambience record, `5..3300` on
   creature records), and a flag word (`0`, `1`, `0x200` and their sums). There
   is no sample index, so the id itself must name the sample the loader
   registered: the 179 ids collected from all 333 files form one shared space,
   and the imp's 34 include `195..246`, the block every creature's map also
   lists. They nevertheless match no shipped table — `Objects.kwd` has 137
   rows, `ImpHD.sdt`/`ImpHW.sdt` have 73 entries each — and no id-to-name list
   exists anywhere in the install, so which cue an id names is still unproven.
   The file is a memory image rather than a self-describing table: each array
   entry is preceded by a seven-byte prefix carrying a `.rdata`-shaped pointer
   (`0x0066f318`) and the bytes after the array are process addresses
   (`0x044741a0`, `0x001b f074`). The companion `*BANK.map` is the same shape
   around a short list of registered bank names — `creature_impBANK.map` names
   `Global\Imp`, `Global\Gui`, `Global\Terrain` and `Global\MiscCreatures`,
   and `ambienceBANK.map` names `Global\Track_Zero`, a music bank — none of
   which appears inside any shipped `.sdt`, so they too name runtime
   registrations.
6. `DKII.exe` import table and subsystem layout — the import table is read (12
   DLLs, 229 imports: DirectPlay through `weanetr.dll`, FMOD's `QMIXER` and
   DirectSound, no Miles), and the executable now opens in Ghidra; the recipe
   and what it has settled are in `docs/reversing-dkii-exe.md`. The trigger
   dispatchers are decoded, which settled action 22 and the action point
   conditions 39..42, 62, 69 and 70. The real simulation constants are still
   unrecovered.
7. Whether the original used Miles Sound System for `.sdt` playback; the
   install ships `SFMAN32.DLL`, `QMIXER.DLL` and `dplayerx.dll`.
8. How much experience the original grants, and when. Settled for the training
   path: the base threshold is 3000 (`Creatures.kwd` row word `0x0F00`
   through the copier `FUN_0048a150`), multiplied by the level's row-13
   percentage (130 % at level 2 up to 1000 % at level 10, see question 9), and
   the per-tick grant is **8**, because
   `GlobalVariables.kwd` variable 179 is 8 and that variable's setter
   (`0x511147`) stores into `0x6dd9e6`, the word `0x48eb10` passes to the
   experience function. The penalty variable, 132, is 0, so the removal path
   never subtracts. The level-up's WorkModifier gain is shipped data too and it
   is zero: `FUN_00483840` reads `def+0x797`, which the copier fills from
   settings `+0x10e2` and the row filler from `Creatures.kwd` row `0x0cf2`, and
   all 44 rows carry 0 there. Damaging and killing add nothing — `0x4501b0` has
   one writer and its positive callers are the nine work handlers — so the port
      dropped its damage- and kill-based grants. The cadence is settled too: all
   nine granters are entries **1, 2, 4, 5, 7, 8, 10, 11 and 12** of the per-action
   table at `0x6cf088` (29-byte entries, handler at `+0x00`, this-offset at
   `+0x04`), reached from the per-creature dispatcher `0x48e7d0`. Each grants,
   re-tests `FUN_0044c860` and returns 0, which makes the dispatcher clear the
   creature's action block at `+0x38c..+0x3ad` — so the original pays **once per
   action cycle** — and the initialiser at `0x48ce30` writes a duration of **0**
   into `+0x1b` for all nine, against 8 for action 20 and 4 for action 25, so
   those cycles are untimed and the AI re-issues one every update. The port now
   pays every tick a creature works, instead of its old ten-tick interval.

   Which rooms pay is settled, and the answer is **none of them**. The gate is
   not a room attribute: `FUN_0044c860` is a **tile** predicate that tests
   `DAT_006cd1a0[tile+0x0a] + 0x17b` bit 0 set / bit 1 clear, and the work
   handlers fetch the tile from the creature's action block (`creature+0x38c`)
   through the level object's vtable `+0x1d4` (`0x48eb2d..0x48eb4b`), so the bit
   describes the tile being worked, not the floor the creature stands on and not
   the room. `0x44e7e0` (called from `0x4476e4`) fills the array from the terrain
   manager (`0x6cd19c` vtable `+0x60` kind, `+0x70` the 0x1cc-byte definition).

   The shipped value is in `Terrain.kwd`, at row `+0x190`. That file's own loader
   `0x511d70` installs the tag-110 reader `0x565390` (`0x511ebb` passes callback
   `0x512820` and the level object as its data), which reads each entry into
   `0x736d20`, expands it with `0x565020`, and calls the applier `0x4eb330`.
   `0x565020` is the exact row-to-record map: `row+0x1d6` goes to `record+0x28e`
   (the kind), `row+0x190` goes to `record+0x248`, and `record+0xb0` is always
   set, so the applier's guarded store writes the row's `+0x190` dword into
   `def+0x17b`. That the callback's record is 736 bytes is therefore no
   coincidence: `0x565020` builds it from a 552-byte row. `0x512820` then reads
   bits 7 and 8 of the same dword into `level+0x8c2e/0x8c2f`.

   Across the 38 shipped rows, bit 0 set with bit 1 clear holds for exactly three
   terrains: **Rock (kind 2, `0x00840009`), Gold (6, `0x11840009`) and Reinforced
   Wall (9, `0x1003286d`)**. Every room floor has bit 0 clear: most room rows
   carry `0x30000034` (Treasury, Lair, Hatchery, Dungeon Heart and the rest),
   Library, Training Room and Prison carry `0x10000034`, and Portal
   `0x20000034`. So the work gate pays nothing in any room; it reads as "this
   tile can be dug", which is what the nine handlers do.

   Rooms pay through their own path instead, and only one of them does. The
   training room's award is a creature AI state, not a room object: `0x475f90`
   reads the creature at `this+8`, stops at the cap in `0x6dd984`, scales
   definition `+0x6b9` by level row 16 (`0x6cf048+0x1ef`), and hands the result
   to `0x457650`, which calls `0x4501b0`. Nothing on this path reads `0x44c860`.

   The second XP path, recorded earlier as an object tick, `0x4a5550`, is a
   **shot** effect, not a room. It is slot 7 of the shot-impact handler table at
   `0x690ee0` (0x11-byte records filled by `0x4a4150`, handler at `+0x00`, a
   `this` offset at `+0x04`, id byte at `+0x10`). The dispatcher `0x4a4670`
   tests the shot definition's mask dword `+0x3f` (record `+0xa0`) and calls
   the slot named by definition `+0x6c`, which the copier `0x564990` fills from
   record `+0xc7`; both are shipped `Shots.kwd` columns, and the shot call
   sites pass the masks 0x2, 0x4, 0x8, 0x40 and 0x80 that the rows carry.
   `0x4a5550` grants one level's experience when the shot's `Data1`
   (`thing+0x13c`) is above 1 and removes one when it is not, scaling the
   level-up threshold `def+0x6b5` by row 13 (`0x6cf048+0x1b9`) — exactly the
   amount `0x4501b0` compares against. But no shipped shot selects slot 7: the
   60 rows' `+0xc7` bytes are 0-6, 9-13, 15, 17, 18, 20-31 and 33-36, and every
   used slot resolves to a named effect with its own mask (3 Modify Health,
   6 Modify Mana, 11 Freeze, 13 Turncoat, 17 Cyclone, 18 Raise Dead,
   26 Possess Creature, 27 Tremor, 31 the gas clouds, 34 Heal/Hail
   Storm/Skeleton Army, 35 Drain, 36 Create Single Creature), with 0 meaning no
   handler. So the effect ships unexercised, and the port has nothing to model
   for it. The `freedkii-kwd` test `the_impact_handler_slot_names_the_effect`
   pins those `+0xc7` slots and the `+0xa0` masks.

   A level file can still override `+0x17b` through the `0x512820` callback, but
   this install's `DK2.vol` is a 0-byte stub, so no level override is observable
   here. The retail exe now reaches and holds its front end on this machine,
   and level 1 has been driven from it (started with `-NOINTMOUSE`, which the
   front end needs before it accepts synthetic input); see "Running the retail
   executable" in `docs/reversing-dkii-exe.md`. The shipped defaults above are what the port
   models; it keeps its training-room (plus combat-pit)
   grant because those two room objects are real XP sources, not because of the
   terrain gate.
9. Whether the per-level tables carry a real curve. Settled: they do, and the
   loader applies them. Health reads `word[DAT_006cf048 + 0xe1 + level*2]`,
   damage `+0x129` and experience `+0x1b9` out of the same 0x6dd5d8 block, rows
   1, 5 and 13 of the grid at `+0xcf` (`0x6dd6a7`, indexed `stat + 9*level`).
   The initialiser fills every cell with 100 (`0x4fe566`), but the grid's only
   writer is the handler for **global variable 65**, `0x511960`, which stores
   `record[+0x18]` at `[0x6dd6a7 + 2*(record[+0x14] + 9*record[+0x1c])]`. It is
   reached through `FUN_00515170`, the variables-file record callback installed
   at `0x511ea7` (parse driven by `0x562ca0`): that callback bounds the record
   id at 241 and calls `*(Level + 0x1ed4 + id*16)` for **every** record it
   reads. Shipped `GlobalVariables.kwd` tag 231 names 608 cells of 16 bytes
   (`[id][stat][value][level]`) in its tag-232 block; 288 carry id 65 and give
   rows 1, 5 and 13 at levels 2..10. Health rises 125, 150, 175, 200, 225, 250,
   300, 400, 600, damage 105, 110, 115, 120, 130, 140, 150, 180, 250 and the
   threshold 130, 180, 250, 350, 470, 600, 720, 850, 1000. FreeDKII applies all
   four rows (`LevelCurves`), carried in the world and in each creature, and in
   the text save (format 29; a format 28 save loads with the research default),
   together with manufacturing row 18 (format 32; older saves default it to
   100) and the mana-contribution row 10 (format 34; older saves default it to
   100; the shipped cells are 100 everywhere but level 4's 25).
   Four more rows are read the same way and scale other
   statistics: row 2 (fear, definition `+0x696`), row 3 (threat, `+0x698`), row
   4 (creature `+0x5c4`) and row 6 (`+0x69c`, used by a gold check at
   `0x462b10`). Rows 16 and 18 scale the training and manufacturing rates
   (`+0x6b9` at `0x475f90`, `+0x6bd` at `0x475e50`); row 16 holds 100 at every
   level, while row 18 repeats row 17's 125..700. The cap test is shared with
   the other work handlers, not training-specific: `0x456fb0`, `0x457080`
   and `0x475f90` all compare the level with `0x6dd984` and `-ds:0x6dd9a5`
   with `[creature+0x2a]+0x7e`, and neither global has a default in `.data`
   (both sit past its `0x41200` raw bytes), so their values come from the
   variable loader.

   How often the training handler runs is now known structurally. `0x475f90`
   is not called directly: the creature's job/utility descriptor table at
   `0x689c10` holds 0x40-byte entries whose initialiser is `0x4745b0`, and
   entry 13 keeps `0x475ef0` at `+0x04`, `0x475f90` at `+0x14` and `0x4765d0`
   at `+0x24` (the writes land on `0x689f54`, `0x689f64` and `0x689f74`). The
   index is the byte at `0x6cd5bf + state*0x19`: `FUN_00471e90` calls entry
   `+0x14` on each AI think, while `FUN_00471c10` calls `+0x04` when the state
   is entered and `+0x24` when it is left. `FUN_00471e90` has one call site,
   `0x482545` in the creature update `FUN_00480e40`, gated only by bit 7 of
   `creature+0x3e5`; `FUN_00480e40` is referenced only by the code pointer at
   `0x65e4b0` in its class vtable. So the award lands once per creature update
   while the creature's state byte maps to entry 13. That table is written by
   the start-up constructor at `0x476850`, and the five ids whose `+0x17` byte
   is 13 are `0x6c`..`0x70`, so those are the states that pay the award. The
   update runs once per **game turn**: `FUN_00480e40` is slot `+0x14` of the
   creature vtable at `0x65e49c` (RTTI `0x66fad0`), and that is the slot the
   level's per-turn thing walk `0x4ae390` calls for every entry of the eight
   lists headed at `level+8`; the turn `0x4ff140` calls the walk at `0x4ff453`.
   The turn itself is slot `+0x18` of the level vtable at `0x65f31c`, run once
   for each game packet the session loop `FUN_0051a0d0` takes at `0x51a5b3`.
   The session pumps `session+0x18` with `[peer+0x14]` (`0x5169b0`, the
   `CNetworkCommunication` at `0x6e71c8`, vtable `0x65fb04`) and only runs a
   turn when that returns 1, which it does after `FUN_00515920` applies a
   received packet; the host side (`0x516110`, `CLocalCommunication`, vtable
   `0x65fab4`) asks the pacer `0x515540` before packing one (`0x516140`) and
   advancing the turn clock (`0x515660`). The pacer computes
   `ms = 1000 / session[+8]` and, when `session[+4] < 2` (the ctor `0x519b50`
   writes 1), applies **no time test**: it back-dates both clocks to
   `now - ms` and returns the in-sync check `[peer+0x18]()` (`0x516840`), so
   one packet is built per session pass. Only with two or more players does it
   rate-limit sends to one per `ms`, using the counter at `peer+0x10`.

   So the exe gates turns by time solely in multiplayer. `session[+8]` = 4 is
   that multiplayer period; it is also the step of the smoothed turn clock
   (`+ms` per applied packet), the divisor of the interpolation written to
   `session+0x27c` at `0x51a7d4`, and the resync horizon (`30 * rate` turns,
   `session+0x288`, initially 120). In single player a turn follows the
   component frame loop `FUN_005190c0`, which has no wait or accumulator and
   calls neither `Sleep` nor `WaitForSingleObject` (it drains the message queue
   through `0x5a7c90`, a `PeekMessageA` loop capped at 2000 messages), so
   nothing in the exe paces it. The loop draws nothing: `0x74b100` is the
   `CSoundSystem` (COL `0x6607c8` -> `.?AVCSoundSystem@@`, vtable `0x6607cc`,
   ctor `0x55d590`), and the passes through it (`0x55d6b0` before the pump,
   `0x55d910` after each turn) set the listener rect and refresh sound handles;
   `0x51ac80` only drains the input ring, and the last call `0x55e5f0` starts
   queued sounds from the object at `0x74b580`. Presentation lives in the
   player interface (`level+0x10`) and the turn, not the loop. The loop times the turn
   with the millisecond clock `0x5aad80` only for statistics: it counts turns
   slower than 25 ms in `0x6f74e0` and keeps running averages in
   `0x6f74d8`/`0x6f74e4`/`0x6f74f4`. `GameSpeed` is not an input to any of
   this: the option (`0x74ab6e`, settings `0x74aa36+0x138`, registry
   `Dungeon Keeper II\Configuration\Game`) has six readers only - the front-end
   controls (`0x428d39`, `0x428dae`), a packed settings byte (`0x5407c9`), two
   widget values (`0x5408c4`, `0x542353`) and the per-update apply `0x501300`,
   which pushes it through `0x501730` (clamped 2..16) into `[[CWorld+4]+8]` -
   and none reaches the pacer `0x515540` or the turn `0x4ff140`. The object the
   option reaches is a different one from the session the pacer divides by:
   its `+0x18` is the communication (`0x6e71c8` in mode 3, `0x6e6f68`
   otherwise), constructed by `0x518ef0`, which runs the session ctor
   `0x519b50` on `comm+0x10`, the same `comm+0x10` the session loop `0x51abe0`
   runs on. The two sites that follow `CWorld+4` (`0x500128`, `0x5044c7`) never
   read `+8`, so the clamped option is write-only as far as the file shows.
   The guide columns supply none either: the Imp's 7
   award against a printed 3 implies about 0.4 calls a second, the Warlock's 1
   against a printed 5 implies 5. Rows 9 and
   10 are read at `0x4540fb` and `0x47678c`: row 9
   scales the definition byte `+0x66d`, the creature's hunger step, into the
   `HungerNeed` at which it wants food (`+0x66d` is `Creatures.kwd` `+0x0F4E`,
   0 for the Imp, the undead and the Stone Knight and 1 to 5 for the rest, and
   matches the Prima guide's `Chickens to Fill` column on all 31 named
   creatures),
   and row 10 scales the word `+0x6a2` into the mana its owner gains (`+0x6a2`
   is `Creatures.kwd` `+0x0F18`, 250 in every shipped row). Row 10 is applied
   (the per-creature mana payment above). The port has no per-creature
   `HungerNeed` counter, so row 9's counter and level scaling remain its own
   0..100 clock, but it uses the shipped byte for who eats and how many
   chickens a full meal takes. The port applies the row-2 fear and row-3
   threat curves through `LevelCurves`; its `fear` field remains the fear-trap
   clock.
10. Which creature stat is which. The file's `stat` field is the grid row:
   1 health (`+0xe1`, `0x407bb5`), 5 damage (`+0x129`, `FUN_00483bc0`) and 13
   experience (`+0x1b9`, `FUN_004501b0`). The setter's base `0x6dd6a7 +
   2*(stat + 9*level)` and the readers' `+0xe1`, `+0x129`, `+0x1b9` plus
   `2*level` address the same words, so the row mapping is arithmetic, not
   inferred. All three rows grow as above. Level 1 is special-cased to the
   definition's own value by each reader, so the port treats level 1 as 100 %
   regardless of the cell. A level's own
   `Variables.kld` may override cells, and `VariablesFile::over` already merges
   those rows over the globals before the world is built.
11. Creature-event conditions are raised on a thing's own tree, not polled.
    No evaluator answers kinds 3..16: the thing layer `FUN_00491c50` maps them
    to its `return 0` arm (`0x491c78`, shared with 50, 54, 55, 63 and 65), the
    middle layer `FUN_004bdbb0` starts at 19, and the base evaluator
    `FUN_0050c120`'s jump table (`0x50c82c`) sends 3..16 to the unhandled arm
    `0x50c7d9`, which logs through `0x697468` and answers zero. A level chain
    that polls one is therefore false for the whole level.
    The raiser is `FUN_00491be0(thing, kind, 0, 0)`. It reads the thing's
    trigger root (`thing+0x418`), resolves ids through `FUN_0050bf40`, and
    walks the root's sibling chain (`next` at `+0xa`): for every node whose
    kind byte `+0xe` equals `kind` and whose state word `+0x10` has bit 0 set
    (`0x4fd060` sets it whenever the repeats byte is non-zero), it runs the
    node's child chain with `FUN_00491b30(thing, child, node.repeats)`.
    Nested conditions are evaluated with the thing as subject, so the event's
    actions run as if the condition held. The `0x4fd0a0` decrement after that
    walk never runs, because `FUN_00491b30` answers zero on every path
    (`0x491bd1`), so the node stays armed for the next raise.
    The shipped call sites fix the numbers: 3 created (`0x500a0c`,
    `0x50e39c`), 4 killed (`0x480285`), 5 slapped (`0x4841ec`, `0x48423f`), 6
    attacked (`0x45993b`), 7 imprisoned (`0x476464`), 8 tortured (`0x455ffe`),
    9 converted (`0x4e744e`), 10 claimed (`0x4855e9`), 11 angry (`0x4738a3`,
    `0x483d95`), 12 afraid (`0x48209c`), 13 steals (`0x47d2a6`, `0x47d676`),
    15 stunned (`0x489792`), 16 dying (`0x483d4d`), 54 hunger sated
    (`0x4729fc`), 63 sacked (`0x450dcc`, `0x4510f1`) and 65 picked up
    (`0x4b61ee`). Kind 14 has no raiser in this build.
    The shipped trees agree with that split: creature and party records point
    their +24 word at chains rooted at kinds 1, 2, 3, 4, 6, 8, 13, 16, 34, 36
    and 65 (208, 3, 15, 12, 93, 70, 1, 8, 13, 16 and 1 roots). Kind 12 appears
    once as a level root and kind 16 nine times, chains the original leaves
    false; 11, 14 and 15 do not appear at all.
    The port now has `World::script_raise(subject, kind)`: it scans the
    subject's own chain and runs the matching node's children with the same
    mode rule. Installing a level's script raises 3 once for every authored
    creature and party member, the tile-placement push at `0x500a0c`; a
    creature's death raises 16 and then 4; a slap raises 5 on the creature it
    lands on; a hero's blow raises 6; the dread sample raises 12
    unconditionally on each over-threshold thing at `0x48209c`, before its
    source-flee tail.
    Conditions 3..16 no longer answer from the level's counters, so a level
    chain that polls one is false, as in the executable. The remaining
    simulation transitions now raise their events: an imp's portal, dirt or
    mana-vault claim raises 10 on the imp; a meal that empties the hunger bar
    raises 54; a payday shortfall that first takes a creature across
    `ANGRY_MORALE` (30) raises 11, as does the Make Unhappy special (126);
    the Stun Imps special (123) raises 15 on each imp it freezes; a creature
    that walks into the portal raises 63, as does a rival's creature
    abandoned for unpaid wages; and a hero dragged into the prison raises 7
    on its own tree. A prisoner that breaks raises 9 on the skeleton it
    becomes, and a thief that lifts gold raises 13 on its own tree. Kinds 8
    and 14 stay unraised: the torture chamber acts on a prisoner record with
    no thing to raise on, and the port has no leaving route other than the
    sacked 63. `0x50d860`
    is a different mechanism: it enables the node a map tile names when the
    tile is placed or cleared (`0x50dff5`, `0x50e38e`, `0x500f02`,
    `0x500f1d`), not an event push.
12. (Settled.) The `0x6974c8` descriptor list is the **global-variable setter
    registry**, not a trigger action table. `0x515170`, a section callback of
    the trigger-file loader, reads the record id at `+0x10`, bounds it at 241
    and calls `*(code **)(Level + 0x1ed4 + id*16)`; variable 65 has its own
    writer (`0x511960`, the percentage grid) and 18..50 share the generic
    setter `0x510af0`, which jumps on the same id through `0x511478` and stores
    into the settings block (43 is the exception: it registers `0x511860`).
    Shipped actions 20, 21, 30, 31, 35, 38, 42, 43 and 50 are therefore *not*
    handled there; they belong to the player
    performer and the top layer, which the level/global walk never reaches for
    them. The core keeps ignoring those types and records them in
    `ScriptState::ignored`, matching the base performer's `Unhandled Trigger
    Action` path.

13. Action 37 (`Set Portal Status`) is `FUN_004be6b0` case 0x25: it sets or
    clears bit 0x400 of the player word at `+0x76` and touches no tile. It is
    the portal switch. `FUN_004d1de0`, which creates the creature arriving at
    the portal (the attraction tick calls it at `0x4d1a28`), begins by reading
    that bit and returns zero when it is clear (`0x4d1deb-0x4d1e00`).
    `FUN_004d1d30` (action 28) forces the bit on for its own spawn and restores
    the previous state, so a scripted `Generate Creature` still arrives through
    a closed portal. The core now gates `run_portal` on
    `ScriptState::portal_status`. That flag starts open in the port: only nine
    shipped maps (levels 1-4, 7-9, 11A and 11B) issue action 37 at all, each
    sets it to one before it ever clears it, and the player reset at `0x4af170`
    clears a dozen other `+0x76` bits without touching 0x400; the original's
    literal initial value is not directly observable. Action 34 (`Set Music
    Level`) is case 0x22 (`0x4be9bd`): it calls the game's vtable slot `+0x264`
    — `0x4fd680`, which only returns the current-player word at `+0x62c3` —
    discards that result and returns success, reading no parameter at all. It
    is a no-op in this build; its two shipped records (level 2 and level 19)
    both store 1. The core used to keep the first parameter as `music_level`;
    that field is gone and the action is recorded as ignored instead. The same
    `+0x264` getter guards action 31 (`Follow Camera Path`), which compares it
    with its first parameter — camera paths are per player.
14. Portal attraction is per creature type, not per portal or per player.
    The state lives in the 18-byte slot table at `player_thing + 0xb57` (44
    slots); byte 0 is the `TypeId`, and each slot carries a flag dword plus
    `+0xb5d` (attraction scale) and `+0xb65` (pending-arrival charge), both
    1/4096 fixed point (`0x1000` = 1.0, `0xa000` = 10.0). The reset at
    `0x4af6f9` clears 0xc6 dwords there, then fills each definition index
    below vtable `+0xc4` with its effective type byte from vtable `+0xb8`;
    `0x4d1683` and `0x4d1a69` match slots by that `TypeId`.
    `FUN_004d1080` clears the portal room thing's admission counter `+0x4d`
    and stores the game clock (`0x50b3c0`) at `+0x49`; the room tick
    `FUN_004d10a0` runs on that same object, whose owner word is `+0x1d`
    (`0x4da430` maps it to the owning player), whose tile is `+0x2d`/`+0x2e`
    and whose `0x4d` grows by one at `0x4d1a31` each time `0x4d1de0` builds an
    arriving creature. The walk therefore throttles each portal on its own
    admissions, and two portals     of one side run independent schedules. The
    port keeps that state per room: `World::portal_walks` and each
    `RivalKeeper::portal_walks` hold a `PortalWalk { stamp, admitted }` per
    connected portal group, a room that disappears drops its record, and the
    save writes the records as `portal_walks` / `rival_portal_walks` lines
    (`portal_walk_at` from older saves seeds every room of its side). The
    original also skips a room whose owner word equals `0x6dd5d0` — player
    slot 1's id, since player things are `0x1029` bytes apart and the level
    load reads `[local player thing+0x102d]`, which lands on the next
    record's `+0x4`. That slot is the level's hero side: the reset gives it
    the `Herowall_LevelDefault` party, and the spawns at `0x514cf0` and
    `0x4804b4` hand its id out as the owner of creatures no Keeper paid for.
    The dig step charges that slot's ground as rock and Make Safe accepts it
    beside the player's own, so the port reads it as the neutral word and
    holds no such rooms — and a room whose owner has a
    nonzero `+0x132`. That word is the player's `KilledByPlayerId` (the
    player dump at `0x4b3d31` prints it under that name, format `0x6920e4`;
    trigger kind 47 at `0x4bdbdb` resolves it through the thing table),
    so the gate is "a killed player's portals stop walking". Its only writer
    is the Dungeon Heart's type-change cleanup (`0x49290b` in `0x4927b0`,
    type `0x0d`), which stamps the heart's owner from the heart's `+0x36`.
    That field is the side the health entrance `0x4a98b0` was last called
    with: the callers read it off the attacking thing's `+0x28` (its owner
    player id), and self-damage sites pass the target's own, so the word is
    the side that damaged the thing last — for a heart, the side that felled
    it. The port's `outcome` stops the Keeper's walk and each
    `RivalKeeper::alive()` stops its own, which is the same gate, and each
    rival carries that side as `RivalKeeper::killed_by`, written to the save
    as a `rival_killed_by` line (format 58). The Keeper's own heart follows
    the same rule in the other direction: a rival's or a wild creature's blow
    lands on it (the rival pass strikes it before looking for guards, and an
    alliance stands the side down), the heroes' own blows land there too, and
    the side that took its last point is `World::heart_killed_by`, which the
    defeat line names. That field is not saved, because a fallen Keeper's
    heart ends the game. A rival's creatures strike another rival's heart     on the same rule, so two computer Keepers at war can end each other's
    realms, and the felled side's `RivalKeeper::killed_by` records the winner.
    The fall is logged with that side named — your creatures, the heroes, or
    the rival whose creature struck — so the message is a reading of the same
    word the trigger sees; the original has no shipped sentence for it and
    the wording is the port's. Trigger kind 47 now reads that word the way
    `0x4bdbdb` does. Each
    `Players.kld` chain keeps its player id (`Script::player_triggers` is a
    `(player, chain)` pair) and walks with that player as its subject, the
    thing the evaluator is handed, so a rival's chain fires when the rival's
    heart falls and stays quiet when another player's does; the level chain
    asks about the local Keeper. A nonzero first parameter selects the
    killer's 1-based player number, which is why level 18's `killed by
    player 3` records match the Keeper's own blows, and zero matches any
    killer. A realm lost to the time limit leaves the word unset, so it is no
    longer read as "a player was killed".
    The tick `FUN_004d10a0` runs the due path (`0x4d1400(player, 1)`, then
    restamps `+0x49`) from the tick where the clock reaches `last +
    (count^2 + slot 3) * slot 19` engine turns and on every later one,
    where `count` is `+0x4d` and slots 3/19 are game settings (variable 3,
    shipped 25, and level cadence slot 19, 4; file record 19 has no setter
    and ships nowhere). The `je 0x4d1114` after `cmp`/`sbb ecx,ecx`/`inc
    ecx` reads "still early", so the deadline tick charges. The port counts
    twelve ticks a second to the engine's four, so it multiplies that wait
    by three (`TICKS_PER_ENGINE_TURN`). The fall-through reaches a second
    block that fires only on exact equality twelve ticks earlier (`now ==
    last + (count^2 + base - 3) * interval`), calls `0x4d1400(player, 0)`
    without `0x4d1220`, and gates the spawn on `[room+0x19]+0x425 != 0`
    with virtual calls at `+0x1d8`/`+0x388` that stay unrecovered. The early
    branch tests `[0x749814] >= 3` at `0x4d11d5`; an image-wide scan finds
    only reads of that global, so it stays zero and the branch cannot run
    in the shipped single-player executable. The port runs the past-deadline
    schedule and leaves that dead branch and the `-12` early spawn
    unmodelled.
    `FUN_004d1400(room, refresh)` first runs the allowance cap and, only when
    `refresh != 0`, calls `0x4d1220`. The refresh visits each type slot
    whose activation flag `+0xb59` is clear, whose definition index is in
    range, whose pool count at `+0x100d` is positive, whose availability
    rows all pass `0x4d1c50`, whose flagged army count is below the
    allowance, and whose unshifted base weight is positive. It sets `+0xb59`
    to 1 and, only when `0x50b3c0() > 1` and row0 low byte is not 2, sets
    `+0xb5d` to `0xa000` (10.0); it never clears the flag. The walk then
    rebuilds one 9-byte record per qualifying type in the runtime table at
    `0x736d18`: a flat row (`row0[0] == 2`) gets `0x1000`, or `0x3000` when
    definition byte `+0x771` is `0x16`, skipping rooms and owned creatures;
    otherwise the weight starts at zero, adds `FUN_004d2250(room) << 12`
    per owned room whose `+0x18` kind byte matches row0's low byte, and
    subtracts `0x1000` per owned creature whose `TypeId` (`+0x36e`)
    matches while positive. An attraction word exactly `0xa000` multiplies
    the weight by `0xc8000` in 12.12 (200x); otherwise `max(0x1000,
    +0xb5d)` scales it in 12.12. A block word exactly `0xa000` zeroes the
    record (`0x4d17b9`); otherwise `max(0x1000, +0xb65)` divides it.

    Positive weights are normalised to `0x64000` by truncating
    `(weight * 0x64000) / total` (`0x42f650`, `0x43ab00`); a cumulative pass
    (`0x4d1968`) makes the wheel. The original picks with its global LCG at
    `game+0x15a0` (`* 0x19660d + 0x3c6ef35f`, rotate right 13, remainder
    modulo the last cumulative value, identity rounding) and takes the first
    record whose cumulative value is `>=` the pick (`0x4d19fe`; a pick of
    zero can take a zero-weight first record).     The port follows the same
    normalization, advances the level LCG at `game+0x15a0` once, takes the
    draw modulo the last cumulative value, and keeps first-`<=` selection.
    A successful spawn calls `0x4d1de0` at the portal and decrements
    only the chosen type's count (`0x4faf50`, `0x4d1ead`); the draw tail
    subtracts `0x1000` from `+0xb5d` and `+0xb65` for every type whenever
    at least one record was built, whether or not a spawn succeeded and
    whether or not a record was zeroed. With no records the function
    returns before the tail.

    `0x4d1c20` is the departure writer: it stores the departing `TypeId` at
    `+0xb47` and writes `0xa000` to `+0xb65` of every slot with that
    `TypeId`; its only caller is `0x4510e0` from the departure test
    `0x450d80` (accepts a portal room through `0x44c500(room,3,player,0)`
    and object byte `+0xc == 4`, raises 63, calls the effect). Other types
    are untouched. That type's next record is zeroed, then its following
    nine wheel-building passes divide its weight by 9 down to 1 as the tail
    decays the word; a pass with no records leaves it waiting. Action 37 is
    *not* a caller: case 0x25 (`0x4be9d5`) only sets or clears the `+0x76`
    bit 0x400 that `FUN_004d1de0` tests.
    The port now models this per type for both Keeper and rivals: `PortalPool`
    slots hold active/attraction/block state, a creature whose morale reaches
    zero takes the `Leaving` job, walks to its owner's nearest claimed portal
    and disappears there, and the departure writes `0xa000` to that type's
    own slot. A rival's departure updates its own pool. There is no global
    `World::portal_block` or
    `PORTAL_DEPARTURE_BLOCK`; a departure blocks only its own type. The two
    state words really are per creature type, not per player colour, and the
    9-byte `0x736d18` table is rebuilt scratch, not one record per portal.
    `FUN_004d2250` returns the furniture word at `+0x64`, except Prison (11)
    and Combat Pit (16), which count tiles through the level vtable, and
    Temple (13), which returns 2 only while it holds the thing with
    `+0x12b == 0x42`; the port counts all tiles for the first two and checks
    for the Temple Hand altar object the Temple placement creates. The
    availability filter `0x4d1c50` checks every row of the two-row table at
    `+0x788` and fails if any row fails; only Bile Demon has a nonzero
    threshold among Keeper definitions, `(room 4, 25)`, so the port requires
    25 owned Hatchery tiles.

    The port paces each player's walk on the shipped `FUN_004d10a0`
    schedule (past `last + (count^2 + 25) * 4` engine turns, three port ticks
    each,
    both settings pinned by the shipped globals), restamping on every
    past-deadline walk the way `+0x49` does. The cap in front of the weight
    is `A + (N-1) × B`: `0x4d2210(player_thing, 3)` counts kind-3 Portal
    things, `A`/`B` are bytes at `0x6dd93c` set as variables 73 and 177
    (`0x510d26`, `0x510d33`), and `GlobalVariables.kwd` ships 15 and 5, so
    the allowance is `15 + 5 × (portals - 1)`. The original counts things
    whose `+0x3e5` bit 2 is set; the port counts every non-rival creature
    (human) or living rival-owned creature (rival). The port's portal groups
    match `World::portal_allowance` / `rival_portal_allowance`; the older
    caps (`8 + level*2` lifetime and `10 + level` army) are gone.

    `CREATURE_POOL` rows (id 1, payload `creature`/`count`/`player` as three
    `i32`) are the portal counts. The `0x510720` applier calls
    `0x4faf00(player_thing+0x100d, creature, count)`, incrementing the
    existing entry in the 44-slot table at `player_thing+0x100d`; the slot
    table `0x4fabf0` maps each definition in index order to its effective
    id (`vtable+0xb8`) with stride-5 entries `{u8 id; u32 count}`. `0x4faea0`
    tests positive counts, `0x4faf50` decrements on spawn, and `0x4fafc0`
    clears a slot. A second path at `0x501442`–`0x501493` resets the local
    player pool and re-adds rows from the global array at `0x74aba6` with
    count at `0x74abba`; its population is not located (BSS, no absolute
    writes found, likely indexed), and no shipped `GlobalVariables.kwd`
    carries such rows. Scanning the shipped maps finds 57 `Variables.kld`
    files, 47 with pool rows and 942 rows total; ids are only `{3, 4, 5, 6,
    7, 10, 11, 12, 22, 23, 24}` and players 3–7. The level loader fills the
    human's and every rival's `PortalPool` with those counts; ids with no
    Keeper `CreatureKind` (12 Firefly, 24 Rogue) are dropped, while a level
    with any row for that player still suppresses the old generated-level
    room fallback. The executable itself keeps all 44 type slots.

    The free-list pool `0x4ac580(game + 8, game)`, called by the level loader
    at `0x4fe652` and `0x50782c`, allocates 448 entries of `0x532` bytes,
    stores the vector at `+0x18`, and links each entry's handle (`+0x4`)
    into the free list at `+0x1c` through `+0x249`/`+0x24b` and thing table
    `0x6d95c8`. `0x4ae460` pops the head, `0x4ae580` pushes a removed thing
    back, and live count `+0x1e` caps at 448. `0x4ae430` is the allocator;
    the selected `TypeId` is its first stack argument, `0x4ae460` resolves
    it through vtable `+0x1c8` and stamps `+0x36e`. The slot initialiser
    `0x47f730` writes definition pointer `+0x36f`, links the thing into the
    owner's list, and sets coords, level and health; it never touches
    `+0x12b`.
    The pool behind it is now recovered: `0x4ac580(game + 8, game)`, called by
    the level loader at `0x4fe652` and `0x50782c`, allocates 448 entries of
    `0x532` bytes, stores the vector at `+0x18`, and links each entry's own
    handle (at `+0x4`) into the free list at `+0x1c` through `+0x249`/`+0x24b`
    and the thing table at `0x6d95c8`. `0x4ae460` pops the head, `0x4ae580`
    pushes a removed thing back, and the live count at `+0x1e` is capped at
    the same 448. The slot initialiser `0x47f730` writes the definition
    pointer at `+0x36f`, links the thing into the owner's list from the owner
    word, and sets coords, level and health; the `TypeId` was already
    written at `+0x36e` by `0x4ae460`, and `0x47f730` never touches the
    separate `+0x12b` byte. Generated campaign levels with no
    `CREATURE_POOL` rows keep the port's old room-to-creature fallback. Save
    format 59 writes `portal_pool`/`portal_slots` for the human Keeper and
    `rival_portal_pool`/`rival_portal_slots` for rivals; legacy
    `portal_roster`/`rival_roster` lines load as counts and the old
    `portal_block` word is ignored. Format 60 wrote `decompose <owner>
    <points>` for each side's pooled graveyard meter; format 61 writes
    `decompose <owner> <x> <y> <points>` keyed by the room's first tile and
    seeds a format 60 line into the first owned graveyard room on load. Format
    62 writes each live dead body as `dead_body <x> <y> <side> <kind> <level>
    <health> <party>`; older saves start with none. Format 63 writes
    `map_rng <state>` and one `crypt <owner> <anchor_x> <anchor_y> <x> <y>`
    line per rolled Graveyard crypt; older saves default to zero and no
    crypts. Older saves start every meter empty.

15. The player's command interface. The port has selection only where the
    shipped manual describes it — the possessed group (7 and clicks, Ctrl+G) —
    and it has no attack-move, patrol, stance or formation orders. The Keeper
    reaches its creatures through the Hand (pick up, drop, slap), through dig
    orders (`World::dig_area`, the tutorial's "tag"), through possession
    (`World::move_creature` moves the possessed creature one tile), through
    `World::order_group_move` (a right click while possessing walks every
    follower to the clicked tile) and through the per-creature spell and attack
    paths. The group order is a port policy, not a recovered one: the shipped
    data exposes only the script's per-creature destination (action 15, ported
    as `script::set_objective`), so the order reuses that walk and keeps its
    cadence, letting enemies it passes interrupt the march. A rival's heart is
    struck when a Keeper creature stands on or beside one of its heart tiles
    and its attack comes round, the same path that breaks a blocking door, so a
    skirmish map is won by taking creatures to the heart. The strike runs
    before the guard and creature picks, and that ordering is the port's: the
    original's target search is a family of five, dispatched on definition
    `+0x67e` (`0x45b180` for 0, `0x45ab90` for 1, `0x45a4b0` for 2, `0x45ae60`
    for 3, `0x45a880` for 4), that walks every registered player's creature
    list (each player points back to the level's player list at `+0x1001`, and
    the seeker scans index 0 of the eight owned-thing lists) and returns the
    best hostile thing, and its job
    handlers dispatch through a table built at run time (`0x6cfa04`, the
    5-dword job table in `reversing-dkii-exe.md`), so which candidate wins
    beside a heart and a guard is unrecovered. The hero
    side is one heart too: a placed hero marches on the Keeper's heart and
    strikes it at its door, and whether the original's heroes also attack a
    rival Keeper's heart is unobserved — the port has them pass a rival's
    heart by. A probe that built rooms and recruited on `Bottleneck` for
    20,000 ticks while moving nobody
    left the rival's heart at its full 1,200 and the Keeper broke, which is why
    the order exists; it is also that design's expected consequence rather than
    a fault in the strike. What the original's selection and order interface
    sends, and which field of the AI's action block it writes, is still
    unrecovered. The click handler's attack command is now ported: left-clicking
    an enemy while possessing stores the target (`World::order_possessed_attack`
    on the tag/tick pair above), and the group closes on it and strikes it
    with priority over sighting until it dies, leaves, its thirteen ticks run
    out (`FUN_00480e40` clears the tag past `AttackTime + 4 * 3`), or
    possession ends. Level (re)init zeroes both fields and the debug dump is
    the only other reader, so the tag has no other consumer.
    `PossessedMovementFlags` (`player+0x47f`) is initialised and dumped but
    has no behavioural reader or writer in this build. The
    group move order stays a port policy, not a recovery: the shipped data
    exposes only the script's per-creature destination, and no player field
    names a group destination, so what a ground click on a possessed selection
    does in the original stays unrecovered.

## Milestones

- **M0 (done)** — workspace builds on any Unix; verified WAD reader; verifiable
  install inspection (`freedkii inspect`); deterministic core; tests.
- **M0.5 (done)** — a complete playable game: a twenty-level campaign with a
  guardian-held Portal Gem in every realm, digging and mining, gold and mana
  economies, claimable portals and room-based creature attraction, 13 rooms and
  two buildable bridges, 13 creatures, 13 spells, traps, doors, prisoners, levelling, save/load,
  difficulty, scoring, army carry-over, a native isometric GUI, a PNG renderer,
  truecolour terminal tiles, synthesised audio (now superseded by the shipped
  `.sdt` waves when present), scripted replays, and tests
  that pin the winning, losing and every-level paths.
- **M1.5 (in progress)** — an original art pack and typeface so a shipped
  build needs no retail artwork: `tools/fal_art.py` generates terrain, room
  floors, creature, hero, trap, door and prop sprites, the logo, first screen,
  menu hall, campaign map, twenty realm vignettes and the build-menu icons from
  generic dark-fantasy prompts. Sprites are matted by a segmentation model, a
  tile has its vignetted border cropped, its lighting gradient flattened and
  its opposite edges faded together so repeats have no seam, and every file's
  model, prompt, seed and digest is recorded in `assets/art/manifest.json`. All
  147 assets are generated and committed. `tools/make_font.py` designs the
  port's own 5×8 pixel face and writes it into the crate as data, scaled 1×, 2×
  and 3× for the small, label and heading sizes, so no `.bf4` file is needed
  for printable ASCII; a shipped font is only laid underneath for characters
  outside that. The GUI loads the pack by key and prefers it over the retail
  picture, mesh or texture, falling back to the retail art and then to the
  procedural shapes for anything the pack lacks. Sound and music are original
  too: `freedkii-audio` synthesises each of its nine cues and both loops, the
  front end's and the dungeon's, and plays those by default, so a build with no
  install still has sound; the shipped `.sdt` banks, cues and music segments
  alike, are read only when `FREEDKII_RETAIL_AUDIO` asks for them. What still
  comes from the install is
  the `.tgq` cutscenes and the speech recorded for each level, which need new
  recordings rather than generated sound.
- **M1 (partly done)** — the native isometric GUI (camera pan/zoom, circular
  minimap, four DK2-style tabs, original PNG panel icons, the engine's own
  `MapRock.png`/`Map-BG.PNG` as terrain texture, and `Sprite.WAD`'s own Hand of
  Evil as the pointer, swapping to the gold, held-thing and pickaxe hands by
  state) works; `PSFB` frame tables and
  RLE are decoded by `wad sprites`; `.kmf` meshes decompress, parse and are
  drawn as smooth animated flat-shaded models for creatures and heroes; each
  briefing shows the frontend's own framed picture of the realm (matched to the
  map stem) and the shipped DK2 logo. The interactive front end is in: run
  without `--level` and it opens on the shipped title picture
  (`TitleScreen\Titlescreen.png`, any key or click), then the shipped hall
  backdrop and logo frame a main menu whose buttons use the front end's own
  `Bigbutton.PNG`/`BigBtonSel.PNG` frames
  (New Campaign, Level Select, Skirmish Maps, sound, film and difficulty
  toggles, Quit), a
  twenty-cell level select built from the frontend's own realm pictures, the
  campaign map: `BackdropMap.png` with each realm's painted shape placed by
  the front end's own `2dFEcrop.txt` offsets and sizes, and a map page listing
  every shipped non-campaign map (`freedkii-level`'s `map_names` filtered) as
  a button that opens that map with the same path `--map` takes. In the world,
  the portal is the
  shipped static `PORTAL0.kmf` arch (the higher `PORTALn` files are small
  fragments) and the hero gate tile is `3Tile_Hero_Gate0.kmf`, both projected
  and flat-shaded like the creature meshes; a room tile every third tile also
  carries that room's shipped furniture model (`Gold Chest2.kmf`,
  `Training Dummy.kmf`, `WorkShop Anvil.kmf`, `Library Book2.kmf`,
  `Guard_Post_Weapons.kmf`, `Temple_Hand.kmf`, `Torture_Pendulum.kmf`,
  `TombStone1.kmf` and the rooms' own `*_Pillar.kmf` corner pillars), and every
  trap is its own shipped model (`Trap_spikes(activated).kmf`,
  `TRAP_LIGHTNING.kmf`, `TRAP_GAS.kmf`, `TRAP_FIREBURST.kmf`,
  `TRAP_BOULDER(Rolling).kmf`, `Trap_Alarm.kmf`, `Trap_Sentry(Static).kmf`,
  `Trap_Freeze.kmf`, `fear_trap(idle).kmf`, `Trap_Trigger(static).kmf`,
  `guard_post.kmf`), drawn from the first frame when the model is animated,
  the workshop's doors are drawn shut from the last frame of the `-Close`
  model their own `Doors.kwd` row names (`DoorA` for Wooden, `DoorD` for
  Steel, `DoorB` for Braced, `DoorC` for Magic, `DoorF` for Secret and
  `HeroPort` for the heroes' portcullis; the two barricade rows name no model
  and stay fences), the wall torches are `Torch1.kmf`, piles are `Gold Pile.kmf`, and the heart
  chamber draws its own `DHeart Arches.kmf` arch with `DHeartPlug.kmf` for the
  base the heart stands on (the models ship no heart body — the neighbouring
  `DHeartPiece1..20Exp.kmf` are debris chunks whose footprints all sit within
  ±0.25 around the origin and, drawn together, make a rough ball rather than
  the sculpted heart, so the beating heart stays FreeDKII's own pulsing
  shape); rock, gold
  and gem tiles still
  sample `MapRock.png`/`Map-BG.PNG` with FreeDKII's own grain. Front-end text is set in the
  game's own `FONT_FRONTEND*.bf4` typefaces, decoded in
  `crates/freedkii-gui/src/font.rs` (4-bit coverage, with the format's RLE4 and
  one-bit rows); the in-game HUD still uses the built-in bitmap font. The `PSFB`
  palette, the Setup screen itself and the original's 3D menu scenes are
  still open; the maps that screen offers are playable without it (see M2). A FreeDKII save/load window stands in for the original's: the
  command bar's SAVE and LOAD buttons and the front end's LOAD GAME entry open
  six numbered slots, each labelled with the realm and tick it holds; the
  window pauses the realm until it closes, and a load from the front end
  enters the saved realm.
- **M2 (partly done)** — the `*.kld` terrain, `Things` and `Players` layers are
  decoded and the twenty campaign levels are playable with their authored
  creatures, heroes, gold and mana; every shipped map is startable as well,
  not just the campaign's: `freedkii maps` lists all 55 (`freedkii-level`'s
  `map_names`), and `freedkii play --map NAME` reads one with
  `load_named`/`to_map_world` and runs it as its own game (`World::as_skirmish`)
  — the campaign's wave clock, Portal Gem goal and descent are off, the map's
  own trigger tree runs, and the win is razing every rival Keeper's heart.
  The native window takes the same option (`freedkii gui --map NAME`) and its
  front end's Skirmish Maps page opens any of the thirty-one non-campaign
  maps without a command line; there RESTART rebuilds the named map instead
  of realm one, a loaded `map_name` save reattaches that map's script, and a
  victory offers no next realm.
  The 19 Setup maps and `Secret5` stage one to three rival Keepers; the other
  eleven (`Secret1`–`Secret4`, `Sec`, `mpd1`–`MPD6`) stage none. Their own
  trigger trees end them: `Secret1`, `Secret3` and `Secret4` lose, `Secret2`
  and `Sec` win after the transition, `mpd1`–`mpd5` set a 60-second limit, and
  `MPD6` wins on its level score — two Dark Angels and 25 Temple slabs add
  22,500 each, the score threshold of 50,000 plays speech 12, and a three-second
  timer under that condition then sends `Win Game`. Save format 43 writes the `map_name`
  line those games reload from; older saves have none and stay campaign saves; the global and level variables set the
  mana ceiling and pay period; the trigger tree runs against the simulation
  and the shipped `Data/Text` tables supply its objectives and subtitles. The
  variables' free-imp rule tops a dungeon up to its authored minimum, which
  gives levels such as 18 a worker even though their files place none. A won
  level carries the army into the next retail map, restarts reload it,   and a loaded save reattaches that map's script. Trigger speech seeks the
  level's own line table and plays the matching entry of
  `Sound/Sfx/speech_levelN/speech_levelNHD.SDT`, one recording per line, with
  the subtitle held on screen above the command bar for that entry's length. The
  original tile art and the event edges of the trigger set are still open.
- **M3 (partly done)** — creature health, damage and pay, hero health and
  damage, room costs and Keeper spell mana costs are recovered from the `.kwd`
  records and used by the core; a researcher's rate now comes from the
  record's `+0xF08` skill. Movement speed is now shipped too: the record
  copier `0x48A150` divides `Creatures.kwd` `+0xEB4` by the cadence and stores
  it at definition `+0x5B4`, the pace `0x485010` restores when a speed change
  ends, and every creature and hero kind walks at its row's value through
  `walk_speed`. A tile is 4096 of the same 12.12 units and the simulation runs
  four turns a second (the session pacer's `1000 / session[+8]` with the
  shipped 4), so a turn is three port ticks and the Imp's 1884 is seven ticks
  a tile, a Bile Demon's 409 thirty. Research tiers and room effects are
  still FreeDKII's own. Research tiers are not in the creature
  records at all: scanning every `u16` and `u32` offset of all 44 rows for the
  port's thirteen values finds no match, and no offset carries any monotone
  zero-based sequence for those thirteen kinds, so `CreatureKind::research_tier`
  stays policy.   Heroes fight with their shipped range and damage and now carry
  their shipped `Creatures.kwd +0xDC4` rows through `HeroKind::spell_slots`,
  with modelled Fireball, Firebomb, arrow, Grenade, heal, Cast Armour and
  Lightning effects. A hero now spends its next attack on the shipped row its
  level opens, using the engine's own rule: walk the three rows in table
  order, drop a row whose minimum level is above the caster's, and keep the
  last row that passes. A level-1 Wizard casts Fireball and a level-4 Wizard
  Firebomb; a level-4 Fairy opens Lightning and a level-8 Fairy or Monk opens
  Cast Armour (Haste is modelled at Monk level 4 and Imp level 4; Wind is
  modelled at Fairy level 10 through the recovered `0x4a58b0` Cyclone
  impact, with the limitations in `docs/reversing-dkii-exe.md`). Map-placed
  heroes and hero-party
  records carry
  their authored level (`PlacedHero::level`, `ScriptHero::level`), which the
  save keeps; a generated wave hero enters at level 1. The cast uses the row's
  shipped power and cooldown, at the hero's own attack range, and its cooldown
  is floored by the normal attack clock so a spell replaces a swing rather
  than adding one. Spell power rides the hero's `damage` field, which is the
  shipped level and difficulty scaling for a map-placed hero and the
  generated campaign's own percentage for a wave hero, so both stay on one
  scale. Earlier additive casting of every row wiped out the campaign;
  this replacement rule keeps every campaign level winnable with the same
  margin. Replace every remaining placeholder constant.
- **M4 (partly done)** — creatures have hunger and fatigue, choose eat, sleep
  training and research jobs, can be possessed and moved directly, use their
  recovered primary/secondary abilities, slapped, picked up
  and dropped with the original's drop-stun; portals attract them from built
  rooms, every payday charges the shipped wages, unpaid morale drives creatures
  away, and each realm ends when its guardian's Portal Gem is claimed. The
  computer Keepers a map names now field their authored armies as rival
  factions that defend their hearts, use their shipped gold, pay their own
  wages, draw their own creature pools, work their home gold seams with their
  imps, raise and expand rooms with their own gold, grow Lair and Hatchery
  with the army they hold, and cast Keeper spells from their own mana at the
  shipped costs, keep their own per-player availability rows, and research
  their own `RESEARCH_ORDER` steps in their own libraries. The shipped AI
  policy block and its four policy settings are decoded and carried in
  `Player::ai_settings`, but the original's use of them is unread, so spell
  choice, spell pacing and the army-sized room targets are the port's own.
  Creature dread and panic now run on the recovered arithmetic: the shipped
  fear and threat columns scaled by the level curves, the `Creatures.kwd`
  `+0xF03` group-fear byte (zero only for the Imp), and the 480-engine-turn
  sample of `FUN_0045df40` — 120 seconds, or 1440 port ticks at three ticks
  an engine turn. A creature whose sampled dread exceeds its fear runs the
  recovered source-flee branch: a live boulder or armed trap dread field
  within five tiles is chased through a deterministic point message 6, and a
  creature whose panic reaches 3 runs for its heart on the fallback flight
  branch. Heroes take
  the same source-flee branch through their brain's message 6 and outer
  `0xda` post (kept in `hero_flee_points` until they reach it), carry the
  same panic counter and shipped fear/group-fear bytes,
  and fall back on their gate at panic 3. Triggered traps whose shipped
  duration and amount are nonzero run the recovered lingering dread field
  each tick, splitting the amount over the outer radius and applying the
  share inside the inner radius. Each tick
  rolls `+0x517` into `+0x519` against the owner's heart position and
  broadcasts threat over the combat ring, while the Imp's group fear scans
  only the two lists for a live non-Imp. `CombatRing` stores the two
  eight-slot lists at `+0x4f7`
  and `+0x507` plus the scratch target at `+0x4f5` for every thing id.
  `0x459d10` appends to the first free slot of the selector-0 or nonzero
  list, `0x45d850`/`0x45b820` unlink an id from either of the actor's lists,
  and `0x480772` scans slotwise, taking primary before secondary. The port
  keeps both directions of a pair reciprocal, uses the selector when
  linking, and unsets both sides when a pair is removed. Target choice is
  still decided by the recovered category scorer in `freedkii-core` (the
  `+0x67e == 0` member `0x45b180`, and the range-sized penalties the others
  add for a target's already-engaged category); the hero-facing and hero
  melee picks stay proximity/first-eligible so the deterministic campaign
  harness keeps its pinned outcomes. The `+0x67e == 0` member is not only a
  finder: an Imp far from its owner whose candidate stands in one of the
  owner's Guard Posts claims that ground instead of attacking, and the
  port implements that branch for both human-Keeper and rival-Keeper
  creatures with the `0x45fe30` Guard Post containment test (room kind 9,
  its left/right/top/bottom rectangle widened by variable 35, shipped 5)
  and the `0x4ef960` five-tile ground score. Claim stats live on `Creature`
  and the marked hero is held in the ring's scratch slot. The port uses the
  scorer for rival-side target selection.
  The finders reach players through `+0x1001`, a player record's pointer to
  the level's player list, and scan index 0 — the creature list — of each
  player's eight owned-thing lists. The port keeps both eight-slot lists
  per attacker, fills them with the scored pick when it engages, and then
  follows the recovered scan order: a live linked enemy in aggro wins over
  a fresh pick. Dead, departed, sacrificed and turncoated things are cleared
  from every ring and scratch slot. The kind-0 room-presence handlers `63`,
  `6b`, `71`, `8a` and `97` now post their `61`, `65`, `6c`, `87` and `8e`
  follow-ups after the grace think. The simple kind-0 handlers `cc`, `cd`,
  `d0`..`d2`, `f2`, `f7`, `ff`, `103`, `109` and `e0` now run from the
  creature and hero ticks, `d4` runs through the deterministic room-exit
  search, and `ff`/`103` queue the target's `+0xf0` bit 3 for the world
  pass. `f2` recomputes the transient scale from the definition value and
  level row 29; `d2` records the `0xcb` sound handle only when zero, and
  its audio is not modelled. Kind-21 alarm reaction `d8` now runs from both
  passes: it posts point message 1 through the `0x46e650` tail with flag
  `0x80` at the centre of the stored `AlarmPosition` words
  (`+0x438`/`+0x43a`); that pair's writer remains unported. The kind-2
  delayed handler `58` now runs from both passes: it returns 1 for an
  active job, starts action `0x2b` with timer argument 1 while elapsed
  time is below the stored `+0xe3` threshold, and otherwise posts the
  saved outer id and forces it to 1; the threshold writer remains
  unported. The idle
  chooser handlers `02`..`05` now run
  from both passes through the shared `brain+0xa7` deadline and map RNG,
  consuming the Bile Demon second roll while the shot spawn stays
  unmodelled, and the room job chains `3c`..`3e`/`44`..`46` cover job
  `0x23`, the Library/Workshop posts and the owned-room checks; `45`
  uses banked manufacturing as a stand-in for the unread `owner+0xa1c`
  byte. The Hero Gate chooser `9c` and occupied-tile handler `108` run
  from both passes with their job starts, using a port occupancy test
  for room tiles, Heart, Portal and hero-gate terrain. The point handlers
  `47`, `de` and `107` also run from both passes: `107` checks full health
  and searches an owned non-solid tile outside the room-object blocking
  set (including the original's second-pass quarantine quirk); `de`
  decrements the shared countdown and tests five random unowned tiles
  against a four-neighbour walkability BFS and blocked-furniture set as
  the `0x4c6fc0` stand-in, recording its flag byte in
  `MessageBrain::reach_flags`; `47` checks Heart room ownership and the
  heart object distance, clears the purse and kills the actor, and grants
  the owner the Create Imp mana cost clamped to the full bar. The
  shipped   `Objects.kwd` blocking word is clear for every loose map object
  the port models, so only room furniture enters the blocking set. The
  level data has one 2D floor and the A* ignores tile height, so
  `path_is_reachable` stays a 2D search; `reach_cell_byte` and
  `reach_transition` model the cell byte and exact `0x4bec70` lighting
  edge test. Dynamic `0x2`/`0x4` bits live on `Grid` through
  `cell_dynamic`, `set_cell_cover` and `write_occupant_marks`, with no
  automatic spawn or movement hook yet, and `World::cleanup` gates
  corpse spawns on `DeadBodyOnDestroy`, `LeaveNoTrace` and definition
  bit `0x8000`, while `47` success clears `DeadBodyOnDestroy`. The
  `0x4c71d0` calls and exact original room-exit order remain open. The
  `0x487db0` scale write also clears `+0x58`/`+0x5c`; the port keeps both
  words in `MessageBrain`. Kind-7 point handler `4b` now stores the
  tile-centre point with z `0x2000` in `MessageBrain::torture_point`
  and clears the scale-skip flag; kind-7 `c3` starts action `0x2b` on
  think 1 and reports whether another job is active; kind-18 `b5`
  posts `0xb6` and now runs its full party-member loop: `MessageBrain`
  carries `party_id` (`thing+0x416`), `spawn_party` writes the id and
  sets `+0x462` bit 2 through the `0x4860a0` path, and both passes
  notify every `script_state.party_members` peer (GoodJob = 0xc plus
  message `0xdf` through `PartyNotificationEffects`). With the
  shared no-op rows `37`, `3a`, `81`, `af`, `c6`, `da` and `fa`, plus
  the simple `4e` job start, `c7` movement-mode clear, the `fb` counter at
  `brain+0x7e` (1 for 30 calls, then movement mode 0 on the 31st), and
  heroes now carry both movement mode and `PrisonOwner`. The
  kind-14 Prison handler `72` now checks the tile, posts `0x73` and
  records the room owner; the kind-15 `7f` torture handler records the room
  owner from an
  occupied kind-8/`0x3d` room object, posts `0x80` and raises creature
  event 8. Handler `80` restores the saved facing, gates on action slot
  `0x11`, reapplies the station point/tail and starts job `0x24`/`0x25`
  for both creatures and heroes. State-15 enter `0x4760f0`, think `0x476230`
  and leave `0x476160` now run for creatures and heroes. A transition into
  kind 15 queues the enter check, run lazily in the world loop on the next
  tick: it validates the room tile, ownership and connected-room capacity,
  then loads the shipped cadence `4` countdown and saves the room owner.
  Think runs once per engine turn: it counts down, adds `4` to
  `TorturedDuration`, applies the record health delta at `+0x107f`, advances
  timer index 5 by the `+0x1081` delta when the saved owner matches, scales
  the `+0xef4` threshold by level row 24, and either converts the owner or
  rolls variable 234 for a kill. Timer `0x473800` queues its room event
  only when the state changed, the delta is positive and the passed room
  event is nonzero, keeping the argument (8 or 9); the world drains that
  into manager event `0x10`/`0x11` (owner side, arg1 8/9, arg2 actor id,
  flag 1) and raises creature event 11 in state 2. Leave clears
  `TortureVoluntary` (bit 12), when it was clear zeroes `brain+0x6e`,
  clears bit 7 of `+0x91` on a species-`0x3d` chair at the actor's fixed
  tile, picks the `0x4e6d60` station in the saved room and sets bit 0 of
  its `+0xf2` (the engine's `(old & 0xfe) ^ 1` is an unconditional set);
  the actor's own `+0xf2` is not touched. `World` keeps those object
  bytes keyed `(species, x, y)` and applies the queued leave effects
  after the pass. State-15 enter/think use the actor's persisted
  fixed-point tile, `7c` sets the same `+0x3e9` bit 12 that leave clears,
  and owner-change choices read and update used-action slots keyed
  `(room owner, actor side)` in `World.owner_change_relations`
  (`0x4b8e20`/`0x4b8e80`) with the Good player skip. After a choice the
  world queues `0x4e6f50` manager event `0x58` for the room owner, plus
  `0x57` for actions 3, 4, 5, 7, 8, 9 and 10, nothing for 6 and `0x35`
  for 11; manager events are gated by `ScriptState::messages_enabled()`
  except `0x14`/`0x0d`. Action 11 reveals the first hidden owned room via
  the `0x44d680` mark behavior and falls back to setting `map_other_count`
  `0x10` and `map_other_player` on the first actor-side thing on a hidden
  tile. Action-11 emits the per-tile type-6 broadcast even when the tile
  was already marked, and all `0x44d680`/`0x44d790`/type-6 events are
  logged on `Grid::map_broadcasts` with the exact 16-byte payload. Port
  room reveal still uses connected BFS tile order and scans actors by
  descending id without tracking re-ownership moves.
  The Torture Chamber cleanup rows `82`
  and `84` clear the creature scratch words at `+0x64`/`+0x66`/`+0x68`,
  with `82` also cancelling an active job other than `0x15`. The kind-0
  torture ally handler `83` runs from both the creature and hero passes: after think
  count 1 it posts `0x82` to an allied kind-15 actor on its own tile, or
  walks to the nearest such actor in its Torture Chamber and posts point
  message `0x83` through the message-6 stand-in. Handler `85` runs from
  both passes with the station, distance, `PrisonOwner`, job and cleanup
  rules; the hero pass advances the think count and its message-6 stand-in
  follows the point tile by tile. Heart handlers `48`, `49` and `4a` run
  from both passes: `4a` starts action `0x1b` on think count 1 when the
  record has action `0x17`, records the Dungeon Heart room cue `14`
  (`Rooms.kwd` row 5 `+0x421`) for a surrogate world log on think count
  4, and posts message 1 when idle. Handlers `a7`..`a9` run from both
  passes through the steal-enemy-gold chain: script alliance pairs mark
  sides as allied and every other known side is at war in ascending id
  order; `a7` selects the
  first side with a nonempty reconciled Treasury and posts message 6 with
  outer `a8` to the room anchor; `a8` debits the enemy room by up to the
  missing purse capacity, adds half to the purse, and posts `a9` to the
  nearest nonempty owned Treasury via a message-7 stand-in (moved like
  message 6) or falls back to message 6 at the owner's heart; its missing
  Gold Pile branch self-posts `a7`, which the same-group zero-kind rule
  rejects, and returns 0, and a successful loot attaches a transient
  `CarriedThing` in `World.carried_things`. `a9` drops 75 percent of the
  purse as a merged `GoldPile` at the actor tile when that slot is
  occupied and clears it; without a carried thing it only shrinks the
  purse. The roamer handlers `56`/`57` and Prison/Torture handlers
  `7a`..`7e` now run from both passes through the actor methods and
  World helpers: `56`/`57` use the roam deadline/anchor/radius and the
  `0x47b3b0` room and perimeter stand-in; `7a` uses
  `World.prison_room_flags` for its two setup steps; `7b` posts `0x72`;
  `7c` records `MessageBrain::room_point`, posts `0x7d` or a free-station
  `0x7f` and sets `+0x3e9` bit 12; `7d`/`7e` turn toward an
  `0x85`/kind-`0xf` victim at `room_point` and post the `1`/`0x7e` and
  `1`/`0x7d` chains, with job `0x3f` started on `0x7e` acceptance. `95`
  runs from both passes. The
  lightning and boulder
  reaction gates test `PrisonOwner` instead of player possession. The
  decoded kind-1 handler `01` runs from both passes through
  `run_kind_one_handler_at_with_map`: it applies the `0x485190`
  map-mark pass (shipped radii 4 and `0x6000`, `Grid` marks, logged
  `0x50b3b0` broadcasts, an unowned actor tile for the local map-query
  skip, and the constant map-word stand-in), clears the
  `+0x103` force vector and Fleeing, runs the possessed-follow helper
  `0x460ca0` with its gate and `0xf3` post, then posts the Combat Pit
  sequence while not dying and clears `CombatPitFighter` if `0x87` is
  refused. It clears `PrisonOwner` and GoodJob, runs the embedded target
  block at `creature+0x4f1` (target tile words and deadline in
  `MessageBrain`, tested against three quarters of maximum health and
  the `+0x1f4` deadline), then sends the owner or definition reply.
  The `0x4604b0` accepted tail is `accept_target_block` on both actors
  (movement mode 1, sound stand-in, own tile/deadline except Imp); its
  selection logic and other `PrisonOwner` writers remain open. Hero
  posts have no room-state enter hook, so the Combat Pit tile update is
    not applied on that path. The simple handlers `f6` (both horizontal force
  components nonzero), `10a` (toggle `+0xf2` bit 0, post `0xcf`, write the
  position point at think count 8), `10b` (return 1) and `10d` (band-table
  job roll with definition-bit0 table selection, `0x48e700` start and
  `0x487db0` scale `0xc00`) run from both passes. The kind-23/28 handlers
  `d7` (hold while `FreezeTimer` is set, then post 1), `ee` (return 1),
  `e4` (think 1 starts job `0x2e` and plays event `0x12c`; idle posts
  `0xe5`), `e8` (clear `+0x3e9` bit 17; post `0xe9` on think 1 and from
  think 12 with event `0x32d`), `e9` (toggle `+0xf2` bit 0, ramp `+0x8f`
  by `0x20` and post `0xea` at `0xff`, clearing `+0x9f` bit 0) and
  `ea` (think 1 starts job `0x2e`; idle sets `+0x462` bits 0 and 3 and
  posts `0xeb`), `e1` (sets `brain+0xa7 = 1`, cancels an active job on
  think 1,
  sets `+0x8f = 0xff` and `+0x9f` bit 0, decays `+0x8f` by `0x40` after one
  period and clears `+0xf2` bit 0 and posts `0xe2` after two), `e2` (posts
  `0xe3` at think four unless the in-level screen is active), `e3` (starts
  job `0x3b` and toggles `+0xf2` bit 0 on think 1; later ramps `+0x8f` by
  `0x10` and, idle, sets it to `0xff`, clears `+0x9f` bit 0 and posts
  `0xe4`) and `ef` (starts job `0x2e` on think 1 unless job `0x2f` runs,
  sets `+0x9f` bit 0 every call, and from six periods decays `+0x8f` by
  `0x20` to map removal and clears `DeadBodyOnDestroy`) run from both
  passes. Handler `eb` (`0x470020`) runs from both passes: it sets
  `+0x462` bits 0 and 3 unconditionally, returns 1 without drawing when a
  job is active, and otherwise rolls the level LCG modulo 3. Remainder 0
  posts `0xec`; otherwise the world pass supplies the nearest enemy thing
  selected by the `0x45d5b0` stand-in and the handler stores it through
  `0x4873a0`, or posts `0xef` flag 0 when none is found. The selector
  walks war sides in ascending id order, requires a live candidate with
  an open attacker ring slot (`+0x3e9` bit `0x40`) and a reachable
  `0x4c6fc0(..., 2)` path, and keeps the smallest fixed-point squared
  distance. Its fallback walks enemy Dungeon Heart rooms (`byte +0x18 ==
  5`, `+0x97` bit 0 clear), scans auto objects for Arch Pillars (`0x5e`)
  and keeps the nearest by `dx^2 + 2*dy^2` in tile units. Dungeon Heart
  rooms generate those three Arch Pillars via `0x4d0bc0`: tile-chain
  counters 7, 16 and 18 spawn at offsets `(0,-0x333)`, `(-0x199,-0x666)`
  and `(+0x199,-0x666)` from the tile centre. The port uses row-major
  counter order and encodes the fallback target as `CombatTarget::Object`.
  `MessageBrain::owner_flags_76`, `level_overlay_dfa` and
  `level_screen_in_play` are headless stand-ins for the owner record
  `+0x76` bit 11 and the `[level+4]+0x10` record `+0xdfa`/`+0xda8` reads;
  the port starts them clear. `portal_remove_now` without `leaving` now
  removes a creature or hero from the map in `World::cleanup`.
  The kind-20 `b9` handler (`0x46f430`) runs from both passes: it probes
  the current tile for an owned Treasury or Heart through the
  `0x44c500` stand-in, returns 1 without turning on a miss, and on a hit
  turns toward the shifted tile-centre point through the shared
  `0x4a96b0` alignment helper, posting `0xba` only when aligned. The
  kind-20 `ba` payment handler (`0x46f4e0`) runs from both passes too:
  a side-owned Treasury/Heart room's reconciled tally pays up to
  `PaymentNeeded` (`MessageBrain`), zero removed increments
  `PaymentAttempts` and returns 0, and a payment adds half the removed
  gold to the capped purse, subtracts the full amount, resets timer slot
  4 via the `0x47f410` helper `MessageBrain::reset_event_timer_slot` when
  the bill reaches zero, and stores cue `0xca` with a combined `0xc3`/
  `0xca` log stand-in. Creature-template job entries are now modelled
  from the shipped `Creatures.kwd` `+0xE14` slots
  (`creature_record_job_entries`/`creature_record_has_job`, pinned by
  `freedkii-kwd`), so both `ba` handlers derive the job-9 match from the
  actor's record instead of a caller flag; only row 29 (Lord Of The Land)
  lists job 9. The `0x44e840` tail runs the nearest-owned-Casino point
  move to `0x8e` directly. The owner `+0xf26` and settings-273 gates use
  the `owner_f26` stand-in and shipped-zero settings value. The other
  seven owned-thing indices and the remaining per-message handler bodies
  remain open. The kind-2 movement
  bodies `06` (`0x46da70`), `07` (`0x46e220`) and `09` (`0x46e1f0`) now
  run from both passes in `run_kind2_motion_handler_at`: state byte 4
  from the runtime-initialized `0x6cf09c` table (action ids `0x13` and
  `0x15` in the parsed constructor writes) accepts `06` early; an Imp
  rebuilds motion endpoints through `0x4cbc20`/`0x4cbad0`/`0x4cbbf0`;
  the `0x200` arrival threshold clears bit 0 of `+0xf0` and sets
  `motion_reached_3da` for `06` or toggles it otherwise; completion posts
  the outer id and clears the point; `07` additionally accepts only when
  the tile has a room whose kind and scan-order anchor id match
  `kind2_thing` (the port stand-in for `room+4`/`+0x18`); `09` decrements
  `kind2_wait` and cancels at zero. Point posts fill `kind2_point`,
  `kind2_thing`, the endpoints and route counters. Handler `08`
  (`0x46dc00`) now runs from both passes with a per-actor
  `Kind2ChaseContext` built from pass snapshots: missing or dead targets
  and changed reacquisitions cancel through the outer post; the
  panic/fear branch fills `kind2_block_34` from the fear delay, dread
  sample and `.data` ram stand-ins (image default zero) and posts
  `0xc8`; the live-target counter, distance/LOS cancellation, countdown
  tail to `06`, category-3 stand-off offset (exact `0x6b59e8`/`0x6b61e8`
  sin/cos tables) and `kind2_point` commit are modelled, with
  `0x45e210`/`0x486cf0` cleanup requests applied to `combat_links` and
  `reach_flags`. `kind2_find_target` now runs the real `0x45bea0` scan:
  live hostile class-0 actors with a free ring slot are scored by
  `target_score`; near candidates need `line_is_clear`, non-Imp far
  candidates fall back to `path_is_reachable`, and the lowest score wins.
  `0x45ff30` ring scan, `0x449e70` tile line and runtime-initialized
  globals remain stand-ins. Hero march/attack selection now shares the
  same `target_score`/`ring_index` rules through `hero_pick_target`:
  hostile-side actors and rival/human hearts compete, creatures need a
  free ring and either range-line-of-sight or a reachable path (hearts
  always pass), the lowest score wins with earlier candidates on ties,
  and a live linked creature within Manhattan 6 is preferred before
  falling back to dig/door goals. All 43 kind-3 handlers `0x0a`..`0x34`
  run from
  both passes through `Kind3Actor`/`Kind3Context`/`kind3_step`, with
  `MessageBrain` slots replacing the job manager, tile/cache/room context
  built per pass, and explicit stand-ins for manager queries; leaving kind
  3 cancels the action and clears carried and dragged ids. Full job
  priorities are now decoded

  as data (`Player::ai_job_order`, `AI_JOB_NAMES`), the complete 20-realm map
  set and real combat pacing are still open.
- **M5 (partly done)** — the `.sdt` sound banks are decoded and the nine game
  cues play the shipped MPEG waves through FFmpeg. The `.tgq` films in
  `Data/Movies` now play too: FFmpeg's `ea` demuxer and `tqi` decoder stream
  the 320x480 frames as raw RGBA, paced against the clock, so every realm
  opens with its `CutSceneLevelN.tgq` (skippable, `--no-movies` disables the
  films). The shipped brand film, `BullfrogIntro.tgq`, is deliberately not
  played: it is the EA logo followed by the Bullfrog mark, not game content. Each film's `adpcm_ea`
  soundtrack is decoded once with `-vn -f wav` and played through the same
  system player as the cues, so the films are no longer silent; the player is
  owned by the film, and a skip or mute stops it; the background loop is
  paused for the film's length and starts again when it ends, so the two
  soundtracks never run together. The install's music banks
  now play too: `Sfx/Global/Track_ZeroHD.sdt` holds 21 audio segments plus 18
  empty slots for the front end and `Track_1_1HD.sdt` 46 for a dungeon, each a
  numbered MPEG piece (`1pt1-001.mp2`, ...; `Zero` runs `basszero1`, `zero_3`,
  ...) that the game streams in order, so one pass over a bank is one loop. They play when `FREEDKII_RETAIL_AUDIO`
  asks for the install's audio, the same switch the cues use; otherwise the
  port's synthesised loops stay the default. Which shipped bank the original
  picks for the menu or a realm is not recovered — the executable builds the
  names at run time (`%sdata\sound\Music\`, and this install ships no
  `Sound/Music` folder) — so the choice of `Zero` for the front end and
  track 1's first part for a dungeon is the port's, and the other eight banks
  stay unplayed. Decoding a segment exposed a deadlock in the shared decoder:
  the input pipe filled while FFmpeg blocked on its full output pipe, so the
  payload is now fed from its own thread and a real-install test decodes one
  185 KB segment. Editor compatibility is still open, as is reading the
  original's saves.

## Remaining handler audit (2026-12-21)

The following decoded handler groups are still open. Priority is by
direct effect on play:

1. **Combat and target state.** The kind-28 `e5`..`e7`, `ec` and `ed`
   rows, plus the kind-22 `c4`, `c5`, `c8`, `f8`, `f9`, `100`, `101`,
   kind-23 `d5`/`d6`, kind-25 `bb`..`bd` and kind-31 `8b`..`8d` rows,
   are now implemented on both actors.
2. **Job and room actions.** Kinds 4 and 5 now run every decoded row
   (`35`..`43`; `37`/`3a` are the recovered no-op) on both actors,
   including the shared `0x46d8a0` handler for `43`/`4d`/`78`. Kind-30
   `f4`/`f5` thrown and wall-hit message bodies now run on both actors
   through `KindThrownContext`/`KindThrownEffects`, alongside the
   existing `f6` test and world `ThrownCreature` simulation. Kinds
   6, 8, 9 and 10 now run their decoded rows (`4f`..`55`, `5b`..`5f`)
   through `KindRecoveryContext`/`KindRecoveryEffects` on both actors,
   and kinds 11, 12 and 13 run `61`..`62`, `64`..`6a` and `6c`..`70`
   through `KindRoomJobContext`/`KindRoomJobEffects` on both actors.
   The decoded room-state handlers are now also backed: kind 14 tail
   `73`..`79` (with shared `78`) and kind 17 `8e`..`94`/`96` (with `95`
   on the steal-gold path) run through `KindRoomStateContext` /
   `KindRoomStateEffects` on both actors. Kind-27 `106`, kind-29
   `f3`/`102`, kind-7
   `f0`/`f1` and kind-24 `c9`..`cb` are now implemented.
3. **Owner, party and manager side effects.** Kind-18 `b5` party loop
   runs the full per-member notification (PartyId modelled on
   `MessageBrain`, `spawn_party` wires the bit-2 gate and
   `PartyNotificationEffects` applies GoodJob = 0xc and message `0xdf`
   to peers), and handlers `b0`..`b4`, `b6`, `b7` now run their
   formation, wall-carve and retry bodies on both actors. `10c`
   palette/vtable writes remain engine stand-ins, but its manager
   notification queues event `0x12`; kind-7/kind-0/room sound and event
   calls queue on `ScriptState::manager_events` and
   `ScriptState::sound_effects` rather than logging surrogate lines.
4. **Non-handler systems.** Original art, setup screens, original save
   compatibility, the shot layer, and full room-effect parity. These
   are larger subsystems rather than single handler bodies.

The latest batch closes the remaining Torture handler gaps: room
objects for all rooms follow the engine head-inserted chain order
(reverse spawn order), so `4e6d60` station ties use chain head order;
`7b` maps a neutral actor to the tile owner via `set_owner_mapped`;
`7c` compares owner-list `0x7e` fixed target points against object cell
centres; and `7d`/`7e` scan the class-0 tile chain and turn toward
fixed target points. Focused tests cover chain order, actor snapshot
fixed points, `7c` target matching, class-0 chain filtering,
fixed-point turning and neutral `7b` ownership. Actor fixed points now
persist across same-tile syncs and follow `kind2_motion` routes while
moving; tile chains persist head insertion and dead/departed unlinking;
state-15 enter/think use the fixed-point tile; and the owner-change
action matrix records used slots keyed `(room owner, actor side)`
(`0x4b8e20` / `0x4b8e80`) with the Good-player skip. The `0x4e6f50`
owner-change manager events (`0x58`, `0x57` or `0x35`), action-11
room reveal with its hidden-tile fallback, `0x473800` timer room events
and condition 11, and leave's chair `+0x91` / station `+0xf2` effects
are now modelled. Action-11 emits its per-tile type-6 broadcast even on
already-marked tiles and logs it with the mark broadcasts on
`Grid::map_broadcasts`. Residual approximations: action-11 tile order
uses connected BFS and the actor fallback scan uses descending id
without tracked re-ownership moves.
The previous batch ported handler `7c`'s exact aiming and fallback:
the 2048-entry cosine/sine tables with the map-LCG indoor angle
(`0x999` radius), outdoor `44cd80` quarter-tile stride, the `4da4f0`
capacity gate, and the exact `4e6d60` connected-room selector. It also
scopes `7c`, `80` and `85` stations and room owner to the tile's
connected Torture Chamber. Focused tests cover the trig table samples,
both aim paths, capacity gating, fallback scoping and disconnected
rooms. The previous batch finished kind-15 handler `7f` on creatures
and heroes: exact `0x4e6d60` busy/nearest station selection scoped to
the connected room and tile owner, the shifted squared distance gate,
wall-facing or station point, indoor/outdoor wheel and chair tails,
job `0x24` start/skip, and the unset chair vtable `+0x20` health clear
(`0x4a96a0` zeroes `creature+0x40`). A Torture audit confirms all
state-15 enter/think/leave and `7f`..`85` bodies are ported. The
previous batch replaced the Casino
`4cd320`/`4cd4b0`
and `44ec60`/`44ee70` manager stand-ins with nearest auto-list slot
selection, slot-priority tile resolution, the species-`0x57`
deterministic jitter and tile-RNG approach points for handler `8e`, with
focused selection, point and fallback tests. The definition half-size
radius source remains a `0x800` stand-in. The previous batch added
`OwnerPermissions` (`World::owner_permissions`)
modelling the 42 `0x48c5d0` entry bits and five special owner flags
from the decoded `0x48c5f0`/`0x48c6bc` mapping, and resolves room-job
and room-state permission gates through it with tests for the map and
special records. The previous batch added persistent `0x495ff0`
object state on
`World::room_object_use` (keyed by species and tile) so Library and
Workshop handlers `38`/`39`/`41`/`42` mark and call `0x495fd0` only when
the object's `+0x139` word is zero, and adds the `0x44e4a0`/`0x4b5900`
owner check plus delayed `0x36` manager event to prison handler `72`
on both actor passes. It also records the decoded `0x48c5d0`
permission-entry mapping and the remaining casino manager searches in
the reversing notes. The previous batch ported the
`0x486cf0`/`0x4c71d0` motion-cancel helper `kind_cancel_path_motion`
(clearing reach bits 17/18, reach flags and the path target) into the
Library/Workshop, recovery, training, casino, Combat Pit and Prison
entry handlers, with a focused reach/path assertion. The prior batch
added the decoded `ImprisonedCreatureAction` policy
(`0x4f5221`) in `run_rival_imprisoned_policy`, plus audits of the kind-30
world context: saved speed now derives from the force-vector magnitude,
the wall-hit probe checks the tile ahead along the velocity, and the wall
damage bonus comes from `MessageBrain::wall_damage_bonus`. The prior batch
added kind-30 thrown/wall-hit handlers `f4`/`f5` on both actors through
`KindThrownContext`/`KindThrownEffects`, wired in both world passes from
the grid and actor snapshots, with `MessageBrain` carrying the thrown
direction, wall flip, old force velocity, wall-hit damage accumulator,
held target id and scratch word. The previous batch
added the room-state handlers for kind 14's tail
`73`..`79` and kind 17's `8e`..`94`/`96` on both actors through
`KindRoomStateContext`/`KindRoomStateEffects`, wired in both world
passes from the grid and owned room objects, with `MessageBrain`
carrying the casino `brain+0xac` channel byte. The previous batch added
the room-job handlers `61`..`62`, `64`..`6a` and `6c`..`70` (kinds 11,
12 and 13) on both actors through
`KindRoomJobContext`/`KindRoomJobEffects`, wired in both world passes
from the grid and owned room objects, with `MessageBrain` carrying the
room-job countdown, word, thing id, cached point and training timer
stamps. The previous batch added the recovery handlers for kinds 6, 8, 9
and 10 (`4f`..`55` and `5b`..`5f`) on both actors through
`KindRecoveryContext`/`KindRecoveryEffects`, wired in both world passes
from the grid and owned room objects, with `MessageBrain` carrying the
recovery scratch byte, countdown, angle, target id and cached point. The
previous batch added the Library and Workshop handler family
`35`..`3b` and `3f`..`42` on both actors through `KindRoomContext` /
`KindRoomEffects`, derived per actor from the grid and every owner's room
objects in both world passes, plus the shared `0x46d8a0` handler for
`43`/`4d`/`78` through `Kind4dContext`. The previous batch finishes the
remaining kind-18 party handlers:
`b0`..`b4`, `b6` and `b7` share `PartyActor`/`party_run_handler` and
`PartyHandlerContext` on both creature and hero passes, with
`MessageBrain` carrying `good_attack_player_id`, `good_job_data`,
`formation_point`, `party_target_point`, `party_retry_a7` and
`party_retry_ab`. Manager and sound effects are no longer log-only
stand-ins: `ScriptState` carries transient `manager_events` and
`sound_effects` queues, and kind-10c `0x12`, kind-22 `c4` event 6,
steal-gold `0x47`/`0xca`, payment `ba` cues and heart-room cues queue
on them. The previous batch added kind-27 `106` attack selection and
route completion plus kind-29 `f3`/`102` possessed-follow bodies on
both actors, with `Kind27AttackContext`, `Kind29Context` and
`Kind29Effects` wired into both passes. It also fixed the busy Rogue
regression by skipping trap solicitation for the rest of a tick in
which the hero kind-22 handler ran, and added pass-wiring tests for
kind-7 `f0`/`f1` and kind-24 `c9`..`cb`. Earlier batches implemented
kind-18 `b5`'s full party-notification loop: `MessageBrain::party_id`
models `thing+0x416`, `spawn_party` sets the party id and the `+0x462`
bit-2 gate, both passes build the member list from
`script_state.party_members` and `PartyNotificationEffects` applies
GoodJob = 0xc and message `0xdf` to each member; one earlier batch created
`Kind10cEffects` (palette_write, vtable_24_player_id, good_job,
good_attack_player_id, good_job_data, manager_notify, log_message) and
wired it into both creature and hero kind-10c handlers, with call sites
and the `kind7_10c_selects_enemy_treasury_and_posts_own_treasury` test
updated with effect assertions. The previous batch added
kind-7 `f0`/`f1` default-terrain spiral and bit-29 handling plus
kind-24 `c9`..`cb` Rogue trap bodies with `Kind7TerrainContext` and
`Kind24Context`/`Kind24Effects`; the hero pass routes Rogue tag work
through the new `c9` point post. Earlier batches added kind-28
`e5`..`e7`, `ec` and
`ed` on both actors with a `Kind28Context`/`Kind28Effects` pair,
pass-wide class-3 removal and class-4 speech clearing, and `e7`'s
`kind2_six_body` tail. Earlier batches added kind-23 `d5`/`d6`, kind-25
`bb`..`bd`, kind-31 `8b`..`8d` and kind-22 `c4`, `c5`, `c8`, `f8`,
`f9`, `100`, `101`, kind-7 `10c` and kind-27 `d9`.

A full behaviour-identical clone is a multi-year project of the scale of
KeeperFX. M0, M0.5 and part of M3 give a verified data foundation and a
playable game to grow the real rules into; the remaining tuning constants,
original art/sound decoding and creature AI are still ahead. Some exact
manager call variants (`0x503460`, `0x4bc410`, `0x4ea480`, `0x44c890`, `0x47e440`,
`0x47ebf0`) remain approximated by port abstractions and documented
stand-ins while the original binary is unavailable.

## Legal

FreeDKII contains no Dungeon Keeper II code or assets and does not
redistribute them. It reads a data directory supplied by the user from their
own licensed copy. Dungeon Keeper is a trademark of Electronic Arts; the
original game remains their copyright.

The art under `assets/art` is generated for this port from generic prompts and
is not derived from the retail artwork; `assets/art/manifest.json` records the
model, prompt, seed and digest of every file so that claim can be checked.
