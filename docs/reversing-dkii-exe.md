# Reading `DKII.exe`

`DKII.exe` is where the original's simulation constants and trigger semantics
live, and it is the one artifact the level files cannot explain on their own.
This note records how to open it on a normal Linux box, because the obvious
route — an agent's Ghidra MCP session — fails for a reason that looks like a
Ghidra problem and is not one.

## The timeout is the client, not Ghidra

A first analysis of the 2.9 MB portable executable takes about **70 seconds**
here, with Ghidra 12.2 on OpenJDK 25. Through an MCP session whose tool-call
deadline is shorter than that, the call fails with `-32001: Request timed out`
while the analyser keeps working in the background, so every later call times
out too and the session looks permanently broken.

Ghidra's own limits are not the problem and can be raised:

```
ghidra.startup_timeout_ms       330000 -> 1800000     waits for auto-analysis
ghidra.decompile_timeout_seconds  (unset) -> 600      per-function decompile
```

(`inspect_analysis_settings` reports both, `update_analysis_settings` sets them.)

### What the host's deadline actually is

Measured through the same MCP connection this note was written from, with the
server's own idle guard raised so nothing but the client could end the call:

| call | result |
| --- | --- |
| `capture_process_scenario` on `sleep 30` | returns, 30 220 ms |
| the same call on `sleep 75` | `MCP error -32001: Request timed out` |

So 30 seconds fits and 75 does not. The mechanism is visible in the host binary
(`~/.config/manicode/freebuff`, a 139 MB Bun single-file executable):

* It embeds `@modelcontextprotocol/sdk`, and `-32001` is that SDK's
  `ErrorCode.RequestTimeout`, raised when a request outlives its deadline.
* The SDK's default is compiled in: `var tk$=60000;` used as
  `let T=$?.timeout??tk$`.
* No call site in the host passes `timeout`, and there is no environment
  variable or settings key for it — `~/.config/manicode/settings.json` holds only
  model, theme and ad flags. The MCP server list is not local either: it is
  injected by the hosted agent template
  (`sessionState/.../agentTemplates/<name>/mcpServers`), which is where `rea`
  comes from.

The budget is therefore **60 seconds per tool call** and cannot be raised from
the outside. Editing `tk$=60000` in that binary is not a fix worth having: the
embedded JavaScript is kept for stack traces while execution uses compiled
bytecode, and any local patch is lost at the next update. The realistic options
are to stay inside the minute (below), or to ask the host to expose a per-server
`timeout` — the SDK already accepts one per request.

### Working inside the minute

The CLI has no such deadline, and a checkpoint directory makes the 70-second
analysis happen **once**; every later command loads the saved program in about a
second, which is also what the MCP server then does:

```sh
export REA_GHIDRA_CHECKPOINT_DIR=/tmp/rea-ckpt
export REA_GHIDRA_STARTUP_TIMEOUT_MS=1800000

cd "/path/to/Dungeon Keeper 2"
rea inspect DKII.exe --json          # ~70 s, writes the checkpoint
rea search DKII.exe "Objective" --json
rea decompile DKII.exe 0x50e540 --json
rea xrefs DKII.exe 0x6964b8 --json
rea read-bytes DKII.exe 0x691e80 --length 512 --json
```

`scripts/warm-ghidra.sh DKII.exe` does the first step and finds `rea` by itself,
so an MCP `open_binary` afterwards is immediate instead of racing the deadline.

The checkpoint is keyed by the executable's SHA-256
(`93e826a142f677ef5120699feddb0572799d93399167ef1d05ec4b48a8b2a342`), so a
different build simply analyses once more. Annotations and C type definitions
written through the CLI persist in that directory too, which is where names for
the recovered structures belong.

## What that already settles

* **The loader.** `FUN_004ffa60` reads the level pair and hands the trigger and
  thing layers to the callbacks set immediately before each load; the path
  templates are `%sMaps\<name>Triggers.kld` at `0x6964b8` and
  `%sMaps\<name>Things.kld` at `0x6964a4`.
* **The trigger record sizes.** `0x5152d0` allocates the trigger tables in
  20-byte rows, and the layer's three callbacks copy 32-byte, 44-byte (`0x515400`)
  and 40-byte (`0x515450`) records — the same shapes FreeDKII reads from
  `Triggers.kld`.
* **`ObjectiveActionPointId`.** The per-level state dump at `0x691f80` names it
  directly after `NumberOfThingsInHand`, reading it as a **byte at `+0x1be`**,
  before `HeartPlugRemoved`, `DungeonHeartIsInvulne[rable]`, `Ally:`,
  `CreaturesKilled:` and `ObjectiveTextId`. So the original keeps **one**
  action point per level state and calls it the objective's. It is not what
  62/69 read: they count tiles of the point whose own chain raises them (see
  "the fourth evaluator" below), and the objective field is only written by
  `Display Objective` and the player method at 0x4af170.
* **Condition 72 `GUI Transition Ends`.** The condition polls the front
  end's screen object rather than the level: its three state words at
  `+0xdd8`, `+0xdfa` and `+0xe20` are zero and the screen id at `+0xda8` is
  not `0x12`, the in-level screen. The front end's last transition is the
  level briefing, whose text is the install's
  `Data/Text/Default/<LEVEL>_BRIEFING.str` table (the same `BFST` format as
  `<LEVEL>.str`). FreeDKII shows that table on a briefing panel before the
  level runs and reports the condition from `ScriptState::transition_ended`;
  a headless run has no front end and is already past it. The original pages
  its briefing table, while the core draws one page, so only the screen's
  timing is approximate, not the condition.
* **Condition 68 `Player Room Furniture`.** `FUN_004bdbb0` case `0x44` walks
  the local player's room list (`Level+0x36`, each room linking to the next at
  `room+8`), keeps the rooms whose kind byte at `room+0x18` matches
  `params[1]` (zero keeps every room) and sums the per-room ushort at
  `room+0x64`. Condition 26 (`Player Room Size`, case `0x1a`) walks the same
  list with the same filter and reads `room+0xa4`, so the two conditions
  differ only in the field they report. `room+0x64` is a furniture count,
  maintained by `FUN_004d8fc0`, which `Room::Update` (`FUN_004d9550`), the
  per-tile handler `FUN_004e1dc0` and the level update `FUN_00500220` all
  call. Its switch on `room+0x18 - 3` (jump table `0x4d93b0`) stores: 0 for
  the Portal; the room's tiles (`room+0xa4`) for Hatchery, Heart, Wooden
  Bridge, Guard Room, Stone Bridge and every kind above Combat Pit; one more
  than the furniture objects in the room's list at `room+0xe` (next at
  `thing+0x129`, type at `thing+0x12b`, matched against the six bytes at
  `room_type+0x431`) for Library, Training Room, Workshop and Casino; the
  objects without the `+1` for the Torture Chamber; `0xffff` for the Prison;
  and counts of tiles passing `FUN_0044cc60` for the Graveyard (nonzero)
  and the Temple and Combat Pit (zero). `FUN_0044cc60` is the placement gate:
  it reports whether a room tile still wants furniture. It first requires
  `tile+0xc == 0xff`, the 8-bit same-room neighbour mask covering all eight
  neighbours; external things do not affect it. Portal (3), Heart (5) and
  both bridges (8, 17) always return zero. Guard Room (9), Workshop (10)
  and Casino (15) require `(x + y) & 1 == room+0x7d`; Graveyard (14)
  rejects a tile already holding a crypt; every other kind accepts any
  interior tile. `room+0x7d` has two writers: the room constructor zeroes
  it, and `FUN_004e43c0` sets it, for kinds 9, 10 and 15 only, to the parity
  of the room's leftmost interior tile — it scans the room's tile chain
  (`room+0x2d`/`room+0x2e`) for the first tile with the full neighbour
  mask, smallest x then y.

  The runtime room definition is built from the loader record by
  `FUN_004dfd50`: it copies the eight auto-list bytes at loader `+0x46e` to
  runtime `+0x431`, sets the `+0x43d`/`+0x43e` flag bits from the raw
  definition and room kind, and copies `+0x466`..`+0x46a` into the runtime
  fields. `FUN_004e2fd0` then runs the per-kind structural handlers and two
  auto-list blocks. The first block runs when list[0] is nonzero and bit 5
  of `+0x43d` is set: it walks the room tiles whose gate accepts, picks an
  object from the list's nonzero prefix (up to four entries, clamped to
  three when bit 8 is set and the prefix has four) with the deterministic
  tile-coordinate LCG hash at `0x4e318c`..`0x4e3204`, spawns it through
  `FUN_004ae5f0`, links it to the room list and sets thing `+0x132 = 1`.
  It places at offset zero with facing zero, except Torture Wheel (kind 8),
  whose facing comes from `FUN_004e7510(tick, x, y)`.

  The second block runs when list[3] is nonzero and bit 8 of `+0x43d` is
  set. Its tile test is `FUN_0044cd80`: a cardinal neighbour must be an
  in-bounds aligned wall (Rock with terrain definition `+0x17b` bit `0x10000`,
  terrain codes 1, 9 and 30), both side cardinals must belong to the room,
  and both diagonals must be wall-aligned; alignment is lazy on the first
  qualifying direction (even sets `align_x = x & 1`, odd sets
  `align_y = 1 - (y & 1)`), and the direction is accepted when even
  `(align_x + x) & 1 == 0` or odd `(align_y + y) & 1 == 1`; the first
  accepted cardinal direction wins. It picks from list[3..6], faces
  `((dir + 2) & 3) * 0x200`, and offsets by `±0x700` along `dir`.
  Kinds 62 and 63 use `±0x480` and spawn a child kind 8 at `±0x7c0` with
  the same facing; a selected kind 8 uses the wheel facing and offset
  `±0x7c0`; kind 29 advances the persistent map RNG once per placement.

  The structural handlers run before those blocks: Guard Room and Workshop
  place corner posts/pillars (kinds 70 and 80) from room tile corner masks
  using sin/cos offsets; Hatchery places `min(tiles/6, 36)` coops (35) with
  squared spacing of at least 3; Temple places four candlesticks (111) per
  corner mask match and an altar (66) on the first interior tile whose
  neighbours all qualify; Prison places door 109 and bar 116 and Casino
  places adjuster 95 on the first gate tile whose north three tiles fail
  the gate; Graveyard rolls `tiles/10` crypts (75) uniformly over eligible
  interior tiles with the persistent map RNG (`state*0x19660d+0x3c6ef35f`,
  draw `ror 13`, `% count`), one step per successful roll.

  A Dungeon Heart room (`0x4d0bc0`) first clears the room auto list via
  `0x4dbd60`, then walks the tile chain from `room+0x2d/+0x2e` (next tile
  coordinates at map cell `+4`, zero pair ending the chain). After each
  tile the zero-based counter increments; counters 7, 16 and 18 spawn an
  Arch Pillar (`0x5e`) at offsets `(0,-0x333)`, `(-0x199,-0x666)` and
  `(+0x199,-0x666)` from the tile centre (facing 0). Counter 12 (`0xc`)
  spawns the heart obstacle `0x64`, the Dungeon Heart `0x0d`, three Big
  Steps `0x58` and Arches `0x56`, then runs the heart setup. Every spawn
  goes through `0x4db390` and sets `thing+0x132 = 1`.

  The port's `World::refresh_room_objects` rebuilds every owner's list each
  tick in global scan order, simulates the same map RNG consumption for
  Hatchery, Graveyard and kind-29 placements, and stores the rolled crypts.
  `World::room_objects` reports structural, first-block and second-block
  objects with facing and offset, including the three Dungeon Heart Arch
  Pillars; furniture counts and Graveyard Vampire placement follow the
  same lists. Save format 63 stores the persistent
  `map_rng` and each room's `crypt` tiles.

  The list is the local player's, and the Portal and the Heart are in it.
  `FUN_004d8fc0`'s cases for kinds 3 and 5 prove both are room objects, and the
  shipped scripts test them: level 1's `Portal = 0` holds only while no imp has
  claimed its portal, levels 2, 3 and 8 ask `Portal >= 1`, and levels 1, 2 and
  3 ask `Heart = 0`. Every authored room carries a `Players.kld` owner — level
  3's treasury is the Good Player's (owner 1), level 8's rooms the Neutral
  Player's (owner 2) — so only tiles owned by the human Keeper, or carrying no
  owner at all, are this player's rooms. Condition 24 (`Player Room Slabs`,
  case `0x18`) reports the same list as a tile total: `FUN_004bcf50(kind)` for
  a `Rooms.kwd` record in `params[1]`, or every room when that byte is zero.
* **Party conditions 44, 45 and 64.** `FUN_004bdbb0` cases `0x2c`, `0x2d` and
  `0x40` start from the same roster: sixteen 8-byte slots at
  `Level + party*0x82 + 0xc35`, a slot counting when its first byte is nonzero,
  and subtract what is still present. Case `0x2c` (44 `Party Members Killed`)
  subtracts every thing in the level's thing list (`Level+2`, next at
  `thing+8`) whose party byte at `thing+0x416` matches. Case `0x2d` (45
  `Party Members Captured`) subtracts that party's things in the list at
  `[Level+0x84]+6` (next at `thing+0x10`). Case `0x40` (64 `Party Members
  Incapacitated`) subtracts both lists, skipping a thing whose word at
  `thing+0x28` equals `DAT_006dd5d4` and every thing with bit `0x200000` of
  `thing+0x3e5` set. All three take the party id from `params[1]`; the shipped
  levels pass `0` alongside real ids, so nothing special-cases it in the
  switch. The roster is the level's sixteen-member hero-party thing (Things
  record 201), so a party reports its missing members even before its spawn
  action runs. The core does the same subtraction for 64, using the roster it
  already loads and the heroes its spawn action recorded, and counts deaths for
  44. Which list holds corpses, prisoners and held creatures is still
  unidentified, so the split between the two conditions is not modelled beyond
  that: a corpse the original still lists, or a `Turncoat` convert that keeps
  its party byte, can disagree.
* **Research.** The player dump `FUN_004b3990` prints two counters that
  `FUN_004b9080` uses: a `u32` at `+0x20f` (dumped as `ResearchCompleted`)
  which that function compares with the current step's requirement, and a
  `u32` at `+0x213` (dumped as `ResearchPoint`) which it uses as the current
  order entry, zero meaning none; the dump's `ResearchProgressionObject` is
  the `u16` at `+0xb4d`. The per-player availability tables the same dump walks are nine
  bytes per record for rooms at `[+0x5a]` (count `+0x56`), doors at `[+0x62]`
  (`+0x5e`) and traps at `[+0x6a]` (`+0x66`) — `[id u8][availability i32]`
  `[upgraded i32]` — and seventeen bytes per spell at `[+0x72]` (`+0x6e`):
  `[id u8][availability i32][last cast i32][last checked i32][upgraded i32]`.
  A missing record reads as availability 1, and the setters
  `FUN_004b1500/15c0/1770/18d0/1a30` are exported by the vtable the dump uses.
  `FUN_004fbb60` dumps `CResearchOrder`: `Opened` at `+4`, `NumberOfItems` at
  `+0x10`, `NumberOfUsedItems` at `+0x14` and an array of 12-byte
  `[ResearchType i32][TypeId i32][ResearchRequired i32]` at `+0xc`, indexed
  from one (`FUN_004fbb40`). `FUN_004b9450` reports an entry researchable when
  its availability is 2; `FUN_004b9390` sets the current entry to the first
  such one, `FUN_004fbae0`/`FUN_004fbb00` test and report the threshold, and
  `FUN_004b9080` banks points and completes a step. Completion picks a
  library with `FUN_004bcd70(6, player, &room)` and calls `FUN_004d5a60`,
  which spawns the research-book thing (`+0x149` type, `+0x14d` id); the
  book's own finish, `FUN_004d6460`, sets availability 3 through the setters,
  and `FUN_004d6710` returns a removed book to 2. The library's tick is
  `0x475ce0`: it reads a `u16` at `thing definition+0x6bb`, and unless the
  thing is level 1, multiplies it by the signed percentage at
  `game+0x201+2*level` and divides by 100, clamping the result to
  `[0, 0xFFFE]`; it then calls `FUN_004b9080(rate, thing)`. The multiplier is
  the creature's own level (`thing+0x402`), not a player index: row 17 of the
  level grid, 100 at level 1 and 125..700 in the shipped tables. That definition is
  the 0x897-byte creature definition: `FUN_0055f170` copies the creature's
  `Creatures.kwd` record into the 0x1939-byte settings block, taking record
  `+0xF08` to block `+0x12f8`, and `FUN_0048a150` copies the block into the
  definition (`+0x12f8` to `+0x6bb`) divided by the game's scale at
  `game+0x40`, raised to 1 when a nonzero source divides to zero. The only
  readers of `definition+0x6bb` are the two loads in `0x475ce0`, and the
  block's filler (`FUN_0055f170`) is called only from the creature-table
  loader `FUN_00560590`, whose records are 5449 bytes — `Creatures.kwd`'s
  stride — so the rate is the researcher's own skill, not a room attribute.

  `game+0x40` is the level's cadence word: `0x4fe595` stores the static
  object `0x6dd5d8` into `DAT_006cf048`, so `game+0x40` is `DAT_006dd618`.
  `FUN_005123a0` loads that global from block `+0x12b6`, which `FUN_00562440`
  copies from the level record's `+0x1182`; all 56 shipped level files carry
  4 there. At divisor 4 the shipped `+0xF08` skills (Skeleton 1, Warlock 5,
  Vampire 5, Dark Angel 3, every other Keeper kind 0) become Skeleton 1,
  Warlock 1, Vampire 1 and Dark Angel 1, so four kinds research and the rest
  cannot.

  The 0x897-byte states at `this+0x15c4` (count at `+0x15c8`, current at
  `+0x15cc`) are those creature definitions; `0x512ea0` walks them and calls
  `FUN_0048a150(settings, this, callback)` with the same block for each, so
  one settings block drives every keeper's definitions. The constructor at
  `0x489eb5..0x489f00` zeroes every rate field (`+0x6b5` through `+0x6cb`)
  before the copier writes them. `FUN_004b9080` keeps the fraction in
  `player+0x20f`, adds a percentage bonus while `player+0x20d` is set and
  another while `FUN_004e6ee0(*(player+0x28))` returns nonzero, only on frames
  where `FUN_0050b3c0()` is an exact multiple of `DAT_006dd618`, and completes
  a step when `FUN_004fbae0(progress, player+0x213)` passes, incrementing the
  level's count at `+0x17b`. The base rate itself is added on every call, so
  the cadence gates only the bonuses; FreeDKII banks the unscaled skill once a
  second and does not model the percentage or the bonuses.

  The record field beside the research skill, the `u16` at `+0xF20`, follows
  the same chain to `definition+0x6a0`: `0x55f2e5` loads it and `0x55f2f2`
  stores it into block `+0x1310` behind flag `+0x14C`, and `0x48a3b6` tests
  that flag, divides by `game+0x40` and stores the quotient at `+0x6a0`, with
  the same floor-of-one (`0x48a3d8`). Its shipped values form a 12-bit
  reciprocal ladder — 4096 imp, firefly and fairy, 2048 goblin, dark elf,
  mistress, salamander and the fast heroes, 1365 warlock, skeleton, vampire and
  most knights, 1024 troll, giant and guard, 682 bile demon and stone knight —
  so it is a rate. `FUN_004a96b0` shows which: it takes the angle from the
  thing to a point with `FUN_006500d4`, clamps `definition+0x6a0 & 0x7ff`
  against the table value for that angle (`FUN_00505a00`), and adds or subtracts
  it from the thing's facing word at `+0xf3` (`FUN_00505a40` selects the sign),
  so `+0x6a0` is a turn rate in 1/2048 turn per tick — an imp turns 1024, a
  bile demon 170. `FUN_004a97e0` is the same routine with a clamped correction,
  the `0x44fxxx`..`0x453xxx` family are its callers, and `0x513483` clones the
  field with the definition. No movement timer reads it, so move pacing is
  unchanged: the port walks in four directions and carries no facing for a
  turn rate to act on.

The walk speed is a separate field. The record copier `0x48A150` loads
`Creatures.kwd` `+0xEB4` from the settings block (`+0x12A4`, presence flag
`+0x104`), divides by the cadence `[0x6CF048]+0x40` (`0x48A304`), masks the low
16 bits and stores the quotient at definition `+0x5B4` (`0x48A30B`), with a
floor of one for a nonzero row (`0x48A31D`). That is the value the speed
handler `0x485010` reads as the creature's base pace and restores when
`SpeedChangeTimer` runs out (`0x486280`), and the Freeze debuff leaves it
alone. The same block fills `+0x5B8` from `+0x12A8` (`0x48A32D`) and `+0x5BC`
from the row's unaligned dword at `+0xD37` (`0x48A35E` reads `+0x1127`).
`0x480CE0` selects all three by movement mode: `+0x5B4` for mode zero,
`+0x5B8` for mode one and `+0x5BC` for mode two. The AI uses mode two in
prey and fight routines (`0x45F2A0`, `0x45FAE0`), while command `0x22` only
toggles the Creeping bit and nothing reads that bit for speed. In 12.12
units a tile is 4096, so a row's quotient is also its turns per tile: the Imp's
1884 is 2.17, the Black Knight's 512 eight. With the session's four turns a
second (`1000 / session[+8]`, constructor `0x519B5F`) that is 0.54 s a tile for
an Imp and 2 s for a Black Knight.
* **The import table** (12 DLLs, 229 imports): `weanetr.dll` (a sealed
  `MLDPlay` DirectPlay wrapper), `KERNEL32`, `USER32`, `ADVAPI32`, `ole32`,
  `DDRAW`, `WINMM`, `QMIXER` (FMOD's mixer), `WSOCK32` (ordinals only),
  `DSOUND`, `GDI32`, `DINPUT`. Audio is FMOD 3 and DirectSound, not Miles;
  playback of the `.sdt` MPEG waves through FFmpeg stays a faithful stand-in.

## The two trigger dispatchers

The per-level trigger tree is two 20-byte row arrays. `Level+0x6388` holds the
conditions and `Level+0x638c` the actions; each row is the 16-byte node payload
packed as four dwords followed by a state word:

```text
+0x00  u32  params[0..3]
+0x04  u32  params[4..7]
+0x08  u16  node id        (conditions positive, actions negative)
+0x0a  u16  next sibling
+0x0c  u16  first child
+0x0e  u8   condition target / action type
+0x0f  u8   repeats        255 = forever
+0x10  u32  state          2 or 3 on load
```

The rows are filled by `FUN_004fd060` (conditions) and `FUN_004fd250` (actions)
from the 44-byte and 40-byte in-memory trigger records the layer callbacks
build.

Three walks each walk the same tree, and each has its own pair of layer
functions. Every layer adds cases and delegates the rest down the chain, so an
id is handled if any layer on the walk's chain claims it:

```text
conditions                       actions
FUN_00491c50  (top)              FUN_00491e30  (top: 15, 20, 21, 29, 30,
                                33, 35, 36, 42, 43)
  default -> FUN_004bdbb0         default -> FUN_004be6b0  (10, 11, 24, 25,
                default -> FUN_0050c120        26, 27, 28, 31, 34, 37, 38,
                                               42, 50)
                                                default -> FUN_0050c980  (base)
```

| walk | caller | enters at |
| --- | --- | --- |
| `FUN_00491b30(id, once)` | 0x4829ab | top |
| `FUN_004bda30(id, once)` | player tick, with `player+0xfe2` (0x4b0a92) | middle |
| `FUN_0050c000(id, once)` | level tick (0x4ff3d7) | base |

The three walks are otherwise identical: look a negative id up in the action
array (falling back to the array's first row when the id is unknown), test state
bit 0 at `+0x10`, perform the row, clear that bit when `once` is 1, and recurse
into the row's `child`; a positive id is evaluated as a condition and its
`child` chain run when it holds. The base evaluator logs
`Unhandled Trigger When` and the base performer logs `Unhandled Trigger Action`
for whatever reaches them unclaimed.

**Conditions.** `FUN_0050c120` (byte table 0x50c82c) handles **1** flag
(`Level+0x2ff0`, 0x80 bytes), **2** timer (`Level+0xc1c`, 16 words), **34**
level time, **35** level creature count, **43**, **44**, **45**, **46** payday,
**64** and **67**; everything else in 3..0x43 and everything above 0x43 jumps to
0x50c7d9, which logs `Unhandled Trigger When [ Type %d, Index %d ]` and returns
false. `FUN_004bdbb0` covers the player-facing half and resolves the
comparison through `FUN_0050d7c0(value, op, target)`, which is `1 <`, `2 <=`,
`3 ==`, `4 >`, `5 >=`, `6 !=`, anything else false. FreeDKII's `compare`
matches it exactly. Its dispatch is a second two-table switch, `kind - 19`
against `0x37` (`0x4bdbc0`), byte table `0x4be66c` and pointer table
`0x4be604`:

| kinds | target | meaning |
| --- | --- | --- |
| 19..33 | `0x4bdc2d`..`0x4be574` | the player-facing counts, one case each, over the subject player's own thing list |
| 34..46 | `0x4be5ed` | the base evaluator `FUN_0050c120` |
| 47 | `0x4bdbdb` | a player was killed: the player's `KilledByPlayerId` (`+0x132`, the name the player dump at `0x4b3d31` prints), filtered by `params[0]` |
| 48 | `0x4be581` | shared false arm |
| 49..51 | `0x4be5ed` | base (49 also has the creature-tree case in `FUN_00491c50`) |
| 52 | `0x4bdecf` | level `params[3]`, count `params[4..7]` |
| 53 | `0x4be581` | shared false arm |
| 54, 55 | `0x4be5ed` | base |
| 56..61 | `0x4be581` | shared false arm |
| 62..67 | `0x4be5ed` | base (64 and 67 answer there) |
| 68 | `0x4be0f4` | `Player Room Furniture`: sums `room+0x64` over the kind at `params[1]` |
| 69, 70 | `0x4be5ed` | base |
| 71 | `0x4be512` | `Level+0xec2`, the slap count |
| 72 | `0x4be539` | the front end's screen words |
| 73 | `0x4be58b` | the dword at `player+0x47b`, the grouped-creature count |
| 74 | `0x4bde09` | creatures carrying dying bit `0x200000` of `+0x3e5` |

`0x4be581` is `xor eax,eax; ret 4`, so 48, 53 and 56..61 answer zero when
polled. They are action hooks raised by their own sites (the palette press,
the breach, the hand and the sack) rather than state read back out of the
player; a chain that merely polls one is dead, and FreeDKII's latches stand in
for the raise. The two comparison cases this table settles are 52 and 73:

* **52 `Player Creatures At Level`.** `0x4bdecf` keeps `params[0]` as the
  operator, `shr edx,0x18` as the level (`params[3]`) and `[record+4]` as the
  count, so mpd4's `05 00 01 04 14` is `20 creatures at level 4`, mpd3's is
  `1 at level 8` and level 2's is `1 at level 2`. It reads no creature-kind
  byte, and skips a creature whose definition sets bit 0 of `+0x686` (the
  good-creature bit). The port had taken `params[4..7]` as the level, which
  made mpd4's twenty unreachable.
* **73 `Player Creatures Grouped`.** `0x4be58b` reads the player record's
  dword at `+0x47b`; the grouping code increments it at `0x508c0c` and
  `0x50acce` (capped by `0x6dda58 & 0xff`), clears it at `0x48601f` and
  decrements it at `0x50ad3d` when a member leaves the set at `player+0x24d`.
  mpd3's `05 00 01 00 05` asks for five. FreeDKII has no grouping, so it
  compares zero.

Cases 19, 20, 21 and 52 all begin from the same player object in `esi` and
walk its own thing list (`[player+0x6]` through the `+0x10` links). The
subject is the owner player: a creature's tree reaches the middle layer with
the player at `thing+0x2a`, and the player tick passes its player directly.
A rival Keeper's army and the map's wild creatures are other players' lists,
so no count condition includes them. The zero-kind branch of case 19 also
skips a creature whose definition sets bit 0 of `+0x686` (the good-creature
bit).

Neither evaluator has a case for **62** or **69**: both fall through to the
false default. They are raised (state bit set, id queued) by the tagging code
rather than polled, and that site is still unfound.

**Actions.** The base performer `FUN_0050c980` (byte table 0x50d76c) covers
types 1..51; its cases are 1, 2, 4, 5, 6, 7, 8, 9, 14, 16, 17, 18, 22, 23, 25,
32, 39, 40, 41, 44, 45, 46, 47, 48, 49 and 51, and the rest reach 0x50d6d0 and
log `Unhandled Trigger Action`. Types 3, 10..13, 15, 19..21, 24, 26..31, 33..38,
42, 43 and 50 have no case there. Type 3 `Send To Action Point` is not merely
unclaimed by this layer: none of the 56 shipped `Triggers.kld` files contains an
action of that type, so the missing case is only reachable from a hand-authored
script. Before that, the player performer `FUN_004be6b0` handles:

| type | action | evidence in `FUN_004be6b0` |
| --- | --- | --- |
| 10 | Win Game | `FUN_004b5020(2)` |
| 11 | Lose Game | `FUN_004b5020(3)` |
| 24 | Play Speech | `FUN_004ba8e0(0x14, player, params[0], 0, params[1] == 0)` |
| 25 | Display Text String | calls the current-player getter and returns |
| 26 | Zoom To Action Point | centres the camera on the AP rect at `+0x38..0x3e` |
| 27 | Rotate Around Action Point | same AP rect; angle is the word at `params[2..3] * 0x800 / 0x168`, duration `params[4..7] * 1000` |
| 28 | Generate Creature | `FUN_004d1d30(params[0], params[1])`: one creature from the player's type-3 thing, levelled to `params[1]` |
| 31 | Follow Camera Path | acts only when the game's current-player word (`0x4fd680`, `game+0x62c3`) equals `params[0]`, then posts message 0x73 with the AP centre and `params[0]`, bit 31 set when `params[2]` is nonzero |
| 34 | Set Music Level | no-op: calls the game vtable at `+0x264` (`0x4fd680`, which only reads the current-player word at `+0x62c3`), discards the result and reads no parameter |
| 37 | Set Portal Status | sets or clears bit 0x400 at player `+0x76`; `FUN_004d1de0` refuses to create an arriving creature while it is clear (`0x4d1deb`), and `FUN_004d1d30` restores it after action 28's own spawn |
| 38 | Set Widescreen Mode | case 0x26 at `0x4be9fd`: current-player check, message 0x74 `[1,0,0,player]`, then the screen object's vtable slot 0x38 (on) or 0x34 (off) |
| 42 | Make Objective | six slots; the first free gets the word at the player's `+4` (its id) and type 0, the player's dungeon heart |
| 50 | Set Slaps Limit | case 0x32 at `0x4beace` pushes `[record+4]` through vtable `+0x36c`; setter `0x4fe2d0` stores at `Level+0x6338`, initialised to `0xffffffff` at `0x4fed58`; HUD reads it at `0x425a64`/`0x426142` as `max - Level+0xec2` |

The middle performer's own switch is a second two-table pair: it subtracts 10
from the type and rejects anything above 0x28 (`0x4be6d4`..`0x4be6dd`), then
indexes the byte table `0x4beb40` and the pointer table `0x4beb08`, so only
types 10..50 reach its cases; everything else is handed to the base performer
at `0x4beae7`, which loads the game object from `[0x6cfee4]` into `ecx` and
calls `0x50c980`. The base performer is the only layer that logs an unhandled
action, so an id no layer claims is reported once, from the bottom of the
chain.

**38 Set Widescreen Mode.** Case 0x26 (`0x4be9fd`) is the switch for the view
the level intro uses. After the current-player check it builds a message with
id 0x74 and the words one, zero, zero and the player id, hands it to
`FUN_00503000`, then reads the screen object at `[[Level+4]+0xc]` and calls its
vtable slot 0x38 when `params[0]` is one, slot 0x34 otherwise. The intro path at
`0x4b5fbc` sends the same message and calls slot 0x38 before its fly-in, so
0x38 starts that view and 0x34 ends it. All 34 records in the campaign store 0
or 1 in the first parameter; the rest of the record is zero.

The camera rows' operands are settled by the shipped trees, which spell them
out consistently across the campaign:

* **26 and 27** name their action point in `params[0]`; 27 then stores its turn
  in the next three bytes, `[id][0][angle u16][seconds u32]`, with `0x168` a
  full turn. Level 5 alone carries fifteen rotations, most `[id, 0, 180, 0, 4,
  0, 0, 0]` (a half turn over four seconds) or `[id, 0, 0x68, 1, 14, 0, 0,
  0]` (a full turn over fourteen); level 10 turns 30 degrees in three seconds
  and level 19 does the same twice. Every angle is a multiple of 30.
* **31** is `[path id][action point][once]`; the path id is the first byte and
  the once flag is `params[2] != 0`, matching the message's bit 31. The shipped
  records run `[58, 37, 0]`, `[207, 13, 1]` through `[234, 16, 1]`, and every
  action point they name exists in the same script, which is what the level's
  own `real_install` test checks.
* **43** `Zoom To` carries all-zero parameters in both level 14 records, because
  the tile it zooms to is the thing the action runs for (`Level + 4`), not a
  record field.

### The global-variable setter registry

The 20-byte descriptors registered from `0x50e860` are keyed by **global
variable id**, not by trigger action type. `0x515170` is one of the section
callbacks the level installs in the trigger-file loader at `0x511d9d`; it reads
the record's id from `+0x10`, requires it to be below 241, indexes the level's
241-entry table at `+0x1ed4` with a 16-byte stride and calls the first dword:

```text
FUN_00515170(record, level)
  id = *(u32 *)(record + 0x10)
  if (id < 0xf1 && *(code **)(level + 0x1ed4 + id*0x10) != 0)
      (*(code **)(level + 0x1ed4 + id*0x10))(record)
```

`0x507640` builds that table on level reset by copying the descriptor lists
headed by `0x696d48` (into `+0x5a1*4`) and `0x6974c8` (into `+0x1ed4`). The
registration block gives special variables their own setter — variable 65 is
the per-level percentage-grid writer at `0x511960` — while variables 18..50
share `0x510af0`, which switches on the same id (`-3`, 237 entries at
`0x511478`) and stores the value into the matching settings word (`0x6dd5d8`,
`0x6dd614`, ...). Ids outside the table reach `0x51146e` and do nothing. The
callback is the variables-file section reader, not a trigger path, so the
id-65 cells of `GlobalVariables.kwd` and of a level's own `Variables.kld` are
each applied once as the file is loaded.

So `0x510af0` is not a trigger action dispatcher. The absence of shipped
actions 20, 21, 30, 31, 35, 38, 42, 43 and 50 from `FUN_0050c980` is not
explained by this registry: those types live in the player performer
(`FUN_004be6b0`) and the top layer (`FUN_00491e30`), as the tables above show,
and the level/global walk simply never reaches that layer for them.

That table is why the earlier note that "speech and win/lose are unhandled" was
wrong: those types are unhandled only by the **base** performer that the
level/global walk calls. `FUN_00491e30`, the top layer, has ten cases on top of
`FUN_004be6b0`:

| type | action | evidence in `FUN_00491e30` |
| --- | --- | --- |
| 15 | Set Objective | `FUN_00484360(kind, value, params[1])`, then `FUN_00483240(1)` |
| 20 | Attach Portal Gem | creates class 0x1c at `thing+0x1a` (`FUN_004ae5f0`), attaches it with `FUN_00483860` (object id to `thing+0x3c2`), then bit 2 at `thing+0x92` |
| 21 | Force First Person | `FUN_00485fd0(1)`, possession bit at `player+0x76`, `FUN_004b4a80` 1/0, message 0xb/0xc |
| 29 | Make Hungry | `definition+0x66d` scaled by level row 9 (`0x4540fb`), added to the subject's `HungerNeed` (`+0x299`) by `FUN_00472a10`; only reachable from a creature's own tree |
| 30 | Show Health Flower | `player+0x4aa = now + params[0]*DAT_006dd618` |
| 33 | Alter Speed | `FUN_00480ce0(params[0] != 0, 0)` |
| 35 | Remove From Map | clears 0x20 and sets 0x40 at `Level+0x3e5` and calls vtable slot 0x20, or `FUN_00458ec0()` |
| 36 | Set Fight Flag | `FUN_00486040(params[0] == 1)` |
| 42 | Make Objective | six slots; add the subject's id (`thing+0x4`) and `params[0]` to the first free slot; `params[0]` zero clears the slot holding the subject's id; an action point is a thing, so its chain marks the point |
| 43 | Zoom To | `FUN_00503000` message 4 carrying the tile from `thing+0x1a`/`+0x1e` (12.12, shifted) and the id at `thing+0x4` |

Four of the ten act on the thing whose tree fired: 29 makes that creature
hungry, 35 takes it off the map, 20 hands it the realm's Gem and 43 looks at
it, so the port performs those with the tree's subject; 21 possesses the
subject creature. The rest are HUD-facing: the offset creator (15), the
level rate (33), the fight attribute (36) and the six objective slots (42),
which mark the thing whose tree fired so the front end can point at it.
30's health-flower timer is performed too: `ScriptState::health_flower`
counts its player-level expiry down in ticks and the GUI draws the flowers
while it runs. The HUD actions the port has no state for stay ignored and
recorded in `ScriptState::ignored` rather than inventing state nobody reads.

`FUN_00480ce0(mode, 0)` itself stores the mode at `Level + 0x3ba` and asks the
renderer for the rate at `definition + 0x5b4/0x5b8/0x5bc`, so the level's
definition carries three rates while action 33 only ever selects the first
two.

Three of the base cases settle shipped behaviour:

* **Type 4** (`Display Objective`) is the handler at 0x50cdb6: it reads a text
  id from `params[0..1]` and an action-point byte from `params[4]`, then writes
  them to the local player's `ObjectiveTextId` (`+0x19e`) and
  `ObjectiveActionPointId` (`+0x1be`). That is the only writer of the objective
  action point other than the player method at 0x4af170, and the field is read
  only by the player dump at 0x4b3990 — so it is not what conditions 62/69
  consult.
* **Types 44, 45 and 51** (`Set Creature Moods`, the system-message toggle and
  `Set Timer Speech`) are three bits of one level byte at `+0x6321`: cases
  0x2c, 0x2d and 0x33 each write `(params[0] == 1) << bit` for bits 0, 1 and 2,
  so a first parameter other than one clears its bit. The level constructor
  starts the byte at 7 (`mov cl,[esi+0x6321]; or cl,7; mov [esi+0x6321],cl`
  at 0x4fe7cf), so all three toggles are on by default. The core keeps the
  same byte in `ScriptState::toggles`.
* **Type 2** (`Create Portal Gem`) is a thing creator too, at 0x50c9e4-ish in
  the same switch: the record is `[object type][player][0][0][x u16][y u16]`,
  it converts the tile to a centre with `+0x800`, resolves it through
  `FUN_0047e1a0`/`FUN_0044d110`, and calls
  `FUN_004ae5f0(type, player record, tile, …)`. All five shipped records place
  `Objects.kwd` 28 (Portal Gem) for the Good Player. The core performs the
  action as a loose `PortalGem { at, owner }` (and stages authored object 28
  rows the same way); no shipped pickup path was recovered, so a placed Gem is
  deliberately not claimed or removed.
* **Type 1** (`Create Creature`) is the case at 0x50c9c0: the record is
  `[Creatures.kwd id][player][level][flags][x u16][y u16]`. It looks the
  player's record up at `Level + (params[1] - 1) * 0x1029` and passes that
  record's `+4` id to `FUN_0050d960(player id, params[0], tile, &out)`, the
  tile coming from `params[4..7]` as `x * 0x1000 + 0x800` through
  `FUN_0044d110`; `params[2]` levels the creature with `FUN_00483630` once per
  point past the first, and the `params[3]` bits drive the attribute setters
  at 0x486040..0x486200. The shipped maps confirm the roles: level 8's records
  `[11][3][2][43][35][45]` place a Salamander at level 2 on the Keeper's own
  heart tiles (tile 32,40 one down is rock), and level 15's name hero ids for
  player 1.
* **Types 39, 40 and 41** are labelled `Unknown 39`/`40`/`41` by the editor's
  name table, but Ghidra's switch for this function has explicit `case 0x27`,
  `case 0x28` and `case 0x29` bodies. 39 and 40 create a level thing the same
  way type 2 does — thing type in `params[0]`, player in `params[1]`, tile from
  `params[4..7]` — through `FUN_004ae6b0` (39) and `FUN_004ae770` (40); 41
  resolves the tile and forwards to the level's vtable at `+0x364`. No shipped
  map uses any of the three, so the core keeps recording them as ignored, but
  the names are stale. The default branch is still the
  `Unhandled Trigger Action` log at `0x50d6d0`.
* **Type 28** (`Generate Creature`) is not a case in this switch because the
  player performer claims it (see the `FUN_004be6b0` table): case `0x1c` calls
  `FUN_004d1d30(params[0], params[1])`. That function finds the player's thing
  of type 3 (walking the thing list hung off `player + 0x36`), spawns one
  creature from `params[0]`, counts it at `thing + 0x4d`, and raises it with
  `FUN_00483630` until it reaches `params[1]`. So `params[1]` is an experience
  level, not a player: the ten shipped records name `Creatures.kwd` 3, 5, 7,
  10, 12 and 24 with level 1 or 3. The thing is the portal: `FUN_004d1de0`
  reads its tile from `+0x2d/+0x2e`, its owner word from `+0x1d` and posts
  the creature-arrived messages 0xc/0xd. `FUN_004d1de0` starts with the
  player's `+0x76` bit 0x400 (`0x4d1deb`) and returns zero when it is clear,
  so the attraction tick at `0x4d1a28` draws nothing from a portal action 37
  closed; `FUN_004d1d30` sets the bit itself and restores the previous state,
  which is why this action still works through a closed portal. The core
  spawns at the claimed portal nearest the heart instead of the hero gate,
  falling back to the gate only when a map has no claimed portal. The
  attraction walk is per creature type, in the 18-byte slot table at
  `player_thing + 0xb57` (44 slots): byte 0 is the `TypeId`, `+0xb59` the
  activation flag, `+0xb5d` the 1/4096 attraction scale and `+0xb65` the
  1/4096 arrival block. `FUN_004d1400` rebuilds one 9-byte scratch record
  per type in `0x736d18`: a flat row (`row0[0] == 2`) gets `0x1000`, or
  `0x3000` when definition byte `+0x771` is `0x16`, and skips rooms and
  owned creatures; otherwise the weight starts at zero, adds
  `FUN_004d2250(room) << 12` per matching owned room, and subtracts
  `0x1000` per owned creature of that type while the weight is positive.
  An attraction word of exactly `0xa000` multiplies the weight by
  `0xc8000` in 12.12 (200x); otherwise `max(0x1000, +0xb5d)` scales it in
  12.12. A block word of exactly `0xa000` zeroes the record; otherwise
  `max(0x1000, +0xb65)` divides it. Whenever at least one record was
  built, the tail subtracts `0x1000` from both words of every type,
  whether or not a spawn succeeded.
  The update `FUN_004d10a0` is the portal room's tick and fires that
  room's walk from `last (+0x49) + (count (+0x4d)^2 + slot 3) * slot 19`,
  restamping `+0x49` with the level clock on the due path; slots 3 and 19
  ship as 25 and 4 (variables 3 and 21; file record 19 ships nowhere, so
  its stubs never fire).   Decoded with
  capstone from the unanalysed gap at `0x4d10a0` (fastcall, room in
  `ecx`/`edi`; both `0x4d10b3` and `0x4d114e` jump to the epilogue at
  `0x4d120f`, `pop edi; pop esi; mov eax, 1; ...`, confirming the exit):
  the walk runs only while the room's owner word at `+0x1d` differs from
  slot 1 (`0x6dd5d0`, cached once at `0x5079d9` from `[game+0x84]+0x102d`,
  beside `0x6dd5d4` from `[game+0x84]+0x4`; `game+0x84` is the local
  player thing and player things sit 0x1029 bytes apart, so the second
  word is that player's own id and the first reads the next record's
  `+0x4` — player slot 1's id), and bails unless
  `0x4da430()`'s `+0x132` is zero; then `esi = count^2`, `esi += slot3`,
  `esi *= slot19`, `eax` is the clock accessor
  `*(*(DAT_006d850c + 4) + 4)`, and `ecx = (eax >= esi)` is saved while
  an exact `eax == esi` skips the due path. The due path calls
  `0x4d1400(player, 1)`, rereads the clock, and stamps `+0x49`. A second
  block recomputes the same deadline, subtracts `3 * slot19` (12), and
  requires the clock to equal that tick exactly before calling
  `0x4d1400(player, 0)` and continuing into the spawn (`+0x19`/`+0x425`
  gate, virtual calls at vtable `+0x1d8` and `+0x388`, coordinate `shl 0xc`
  fixed point). The word is written only by `Room::Init` `0x4d8920`,
  `Room::SetOwner` `0x4da790` and the unlink helper `0x4d8f20`, and
  action 49 and the room-health path are the callers that matter here
  (see "The room's owner word" below). The port runs
  the past-deadline schedule per player (`<=` guard) and lets its draw
  decide, leaving the exact-equality spawn gate and the `-12` variant
  unmodelled. Action 37
  is not the charge writer: `0x4be9d5` only sets or clears the `+0x76` bit
  0x400 that `FUN_004d1de0` tests. `FUN_004d2250` returns the furniture count
  at `room+0x64`, except the Prison (11) and Combat Pit (16), which walk the
  room's tile chain and count tiles passing `0x44cc60` (the port counts all
  tiles in the room), and the Temple (13), which walks the object list at
  `room+0xe` and returns 2 only when an object's type `+0x12b` is `0x42`
  (the port approximates any nonempty owned Temple as holding its altar).
  The availability filter `0x4d1c50(player)` checks every row of the two-row
  table at `+0x788` and fails if any row fails: kind 0 passes, kind 1
  compares `0x4bcf50(player, rowword)` with the row's threshold high byte.
  Only Bile Demon has a nonzero threshold among Keeper definitions,
  `(room 4, 25)`; it needs 25 owned Hatchery tiles, which the port checks
  directly.
* **Type 22** (`Alter Terrain Type`) is the handler at 0x50d278: it compares the
  terrain byte of the tile at `(params[4..5] - 1, params[6..7] - 1)` with
  `params[0]` and writes that terrain when they differ; `params[1]` is a 1-based
  player index. This settled action 22 (see `PORTING.md`).
* **Type 7** (`Flag`) is the handler at 0x50ceb5 (byte table entry 0x50cee4/0x50ceef/0x50cefd is `Level+0x6322`, the level score, not `Level+0x2ff0`): the flag id is `params[0]`, the operator `params[1]` and the value `params[4]`, and the operator byte is bit 3 for assign, bit 4 for add and otherwise subtract, with `0x14` doubling the flag (the flag added to itself). Without bit 1 the operand is instead the value of the flag `params[4]` names, which is how the level 3 records copy and sum flags. The flags are bytes and wrap; the score is a full word. Id `0x80` is not a flag: it lands on `Level+0x6322` and sets the marker at `+0x6326` — the world dump at 0x503773 labels them `LevelScore` and `LevelScoreSet` — so level-score records drive a field of the level, not flag 128. Across the campaign the ids run 0–127 (114..127 included) and the only operators stored are `0x0A` (assign the immediate, 1,118 records), `0x12` (add it, 218), `0x0C` (assign another flag's value, 2) and `0x14` (add another flag's value, 2); nothing subtracts.

Note that some type ids the editor names for text, speech, win/lose and creature
orders land on the unhandled branch in this build. That is an observation about
this executable, not a claim that those actions do nothing in the game — the
front end and other subsystems may drive them — so it is recorded rather than
used to delete behaviour.

## Verified: what fires the portal effect `0x4510e0`

`0x4510e0` is not the arrival spawner. It is a class callback registered by the
table setup at `0x479a9b` (`0x6ce881`), and its sibling entry `0x450d80` is
installed beside it at `0x479ab9` (`0x6ce89a`); the only direct call is
`0x450de4`, at the end of `FUN_00450d80`. That method decides when a thing has
reached a portal:

- if the thing's state `+0x1c` is 1, `0x486cf0` clears bits 0x60000 of
  `+0x3e5` and notifies the animation object at `+0x123` through `0x4c71d0`;
- it resolves the room at the thing's position (`+0x1a`) and asks
  `0x44c500(room, 3, thing player, 0)`, the claim/kind test whose third
  argument also accepts an ally; the test compares the room's player word with
  the thing's and the referenced definition's `+0x18` byte with 3, the Portal;
- it also requires byte `+0xc` of the resolved object to be 4;
- when both hold it raises condition 63 on the thing (`0x491be0(thing, 0x3f,
  0, 0)`), posts player message 0x3d, and calls `0x4510e0`.

The effect then raises 63 a second time, posts the same player message, calls
`0x4d1c20(player_thing, thing+0x36e)` — which stores the departing creature's
`TypeId` at `player_thing+0xb47` and writes 10.0 (`0xa000`) to `+0xb65` in
every slot whose `TypeId` matches — spawns visual effect 0xdf, plays player
record 0x13, clears bit 0x20 of `+0x3e5` and refreshes the thing.

So a creature leaving through the portal blocks further arrivals of its own
type in that player's table (`+0xb65 = 10.0`). In the draw this is a block,
not credit: a type slot at exactly 10.0 has its record zeroed (`0x4d17b9`),
and the tail of the draw spends one unit per wheel-building pass until the
word clears; other types keep their records. The effect belongs to the
departure side of the cycle; arrivals are drawn by `FUN_004d1400` and
spawned by `FUN_004d1de0`, weighted per creature type by owned rooms and the
`+0xb5d` attraction word and reduced by owned creatures of that type.

## Verified: the arrival draw and the spawn call

### The wheel in `0x736d18`

`FUN_004d1400` works on scratch records of 9 bytes at `0x736d20`: byte 0 is
the creature `TypeId`, the dword at +1 the wheel weight and the dword at +5
the weight saved before attraction, block and normalisation;
`[ebp-0x1c]` is the record count and the base `0x736d18` is used to read
the last cumulative value. Each type slot whose pool count is positive,
whose availability rows all pass `0x4d1c50` and whose player is below the
allowance gets a weight. When the first word of the definition's first
availability row (returned at `0x4d1589`) has low byte 2 the weight is
flat: `0x1000`, or `0x3000` when definition byte `+0x771` is `0x16`, with
no room or owned-creature terms. Otherwise the weight starts at zero, adds
`FUN_004d2250(room) << 12` for each owned room whose `+0x18` kind byte
matches that row byte, and subtracts `0x1000` per owned creature whose
`TypeId` (`+0x36e`) matches, stopping at zero. If `+0xb5d` is exactly
`0xa000` the weight is multiplied by `0xc8000` in 12.12 (200x); otherwise
it is multiplied by `max(0x1000, +0xb5d)` in 12.12. If `+0xb65` is exactly
`0xa000` the record is zeroed (`0x4d17b9`); otherwise it divides by
`max(0x1000, +0xb65)`.

The records are normalised without a rounding step: `0x42f650` multiplies
each weight by 100.0 `0x64000` and `0x43ab00` divides by the summed total
with integer truncation, so each record holds `(weight * 0x64000) / total`
(`0x4d1929`). A cumulative pass at `0x4d1968` makes them a wheel whose last
value is the total, normally `0x64000`. The pick comes from the global
generator at `game+0x15a0`: multiply by `0x19660d`, add `0x3c6ef35f`,
rotate right 13, and take the remainder modulo the last cumulative value
(`0x4d199d`–`0x4d19ec`; the remaining signed-division code is an identity
for nonnegative remainders, not a rounding step). The first record whose
cumulative value is `>=` the pick supplies the creature type
(`0x4d19fe`), so a pick of zero takes the first record even when its
weight is zero — a tiny boundary skew the port keeps at the same wheel
position. The port advances the same LCG at `game+0x15a0` and takes the
remainder modulo the last cumulative value, so weighted arrival picks now
follow the retail generator.

`0x4d1de0` then spawns one creature of the selected type and decrements
that type's pool count through `0x4faf50` (`0x4d1ead`); the count drops
only after a successful spawn. The draw's tail subtracts `0x1000` from
both `+0xb5d` and `+0xb65` for every type in the table whenever at least
one record was built, whether or not any record was zeroed or a spawn
succeeded. With no records the function returns before the tail.

### The per-player allowance

Before any type earns a weight for a player, `0x4d1400` applies the
player's cap
(`0x4d14ec`–`0x4d1553`). It counts the things in the chain whose head is the
word at `(player thing)+0x6`, following the `+0x10` links, that have bit 2 of
`+0x3e5` set (`[ebp-0x20]`). It then calls `0x4d2210(player_thing, 3)`,
which walks the handle at `player_thing+0x36` through the `+0x8` links and
counts things whose definition byte `+0x18` is 3, the Portal; the same count
is inlined at `0x4d1bd0`. With *N* portals the allowance is
`A + (N - 1) × B`, where `A` is the low byte and `B` the second byte of the
dword at `0x6dd93c`, and it is zero when *N* is zero. A player whose flagged
count reaches the allowance jumps to `0x4d1861`, gets no wheel record and
cannot be picked; on that branch the game also posts creature message 0xe or
0xf (`0x4ba8e0`), but not for the first row of the walk.

`0x510d26` and `0x510d33` write `A` and `B` as variables 73 and 177 — the
variable setter table at `0x511478` has ids three below their indices — and
`GlobalVariables.kwd` ships 15 and 5, so the shipped allowance is
**15 + 5 × (portals - 1)**. Variable 19, the walk interval, is absent from
the same file, which is why the cadence is due every update.

The table starts all zero: the reset at `0x4af6f9` zeroes the `0xc6` dwords
from `player_thing+0xb57` (44 slots of 18 bytes), then for each definition
index below vtable `+0xc4` stores its effective type byte from vtable
`+0xb8` and four zero dwords (`+0xb59`, `+0xb5d`, `+0xb61`, `+0xb65`). The
refresh `0x4d1220`, called only when `0x4d1400` was passed a nonzero
refresh flag (the due portal walk passes 1), visits each slot whose
activation flag `+0xb59` is clear, whose definition index is below the
count, whose pool count at `+0x100d` is positive, whose availability rows
pass `0x4d1c50`, whose flagged army count is below the allowance and whose
unshifted base weight is positive. It sets `+0xb59` to 1 and, only when
`0x50b3c0() > 1` and row0's low byte is not 2, sets `+0xb5d` to `0xa000`
(10.0). It never clears the activation flag, so a fresh type is activated
once and its attraction is raised on that same first refresh rather than
on every refresh; later draws leave `+0xb5d` to the draw tail.

### The departure block

When a creature reaches a portal to leave, the departure test `0x450d80`
resolves the room at its tile, accepts it only when `0x44c500(room, 3,
player, 0)` and a byte of 4 both hold, raises 63, and calls the effect
`0x4510e0`. That effect runs `0x4d1c20`, which records the departing
`TypeId` at `player_thing+0xb47` and writes `0xa000` into `+0xb65` in each
slot whose `TypeId` matches. Other types are untouched. The next draw that
builds records zeroes that type's record (`0x4d17b9`), and the draw tail
then subtracts `0x1000` from its `+0xb65` on each wheel-building pass,
whatever happened to the draw. `+0xb65` is tested as a divider while it is
above `0x1000`, so the blocked type has one zero-weight pass and then its
weights divided by 9, 8, ..., 1 on the following nine draws; a pass that
builds no records leaves the word waiting. The game has no global arrival
block: the port stores one `block` per portal type in `PortalPool` slots,
clears it on a departing type only, and applies that type's zero pass and
divisor in the same draw. A departing creature whose portal is gone, or a
player without a portal, still leaves, since the port has no other
departure route.

### The spawn and `0x4ae430`

`0x4d1de0` first requires bit 0x400 of the owner's `[player_thing+0x76]`, the
bit action 37 sets. It builds the portal's map position from bytes
`+0x2d`/`+0x2e`, shifted up by 12 and offset by `0x1800` (one and a half
tiles), and calls `0x4ae430(type, word[room+0x1d], &pos, &out)` with `ecx`
at the thing manager `game+8`.

`0x4ae430` reads the word at `[this+0x1c]` — the manager's free-list head —
and forwards `(head, type, owner, &pos, &out)` to `0x4ae460`. That routine
resolves `type` through vtable `+0x1c8` (`0x502de0`), which scans the
0x897-byte definitions at `game+0x15c4` (count `+0x15cc`) for byte `+0x770`
equal to the type. When the definition's flags at `+0x686` carry `0x8000000`
it replaces the low type byte with the override at `+0x5b3`; vtable `+0xbc`
(`0x501f20`) then validates the effective type through `0x48c0d0(def)`
(`+0x5b3` for override definitions, `+0x770` otherwise) and refuses unknown
types. It refuses once the live count at `+0x1e` reaches `0x1c0` (448),
unlinks the slot through its `+0x249`/`+0x24b` handles in the thing table
`0x6d95c8`, writes the effective type to `+0x36e`, calls `0x47f730` with
`(&pos, ownerWord, def)`, increments the count and returns the slot. The
arriving species is therefore the type the draw selected.

After the call, `0x4d1de0` stamps the arrival state on the thing (`+0xf3` =
0x400, `+0x95`, `+0x97`, `+0x99` = 0x1000), writes the player word at
`+0x4de`, and posts player event 0x50 with parameter 0x1b when the event
check at `0x4b12c0` returns `0xa`.

### The free list's pool

`0x4ae430`'s `this` is the object at `game + 0x8` (`[0x6d850c] + 8`). The
level loader constructs it at `0x4fe652` and `0x50782c`, both calling
`0x4ac580(game + 8, game)`. That constructor allocates `0x91784` bytes for
**448 entries of `0x532` bytes** — the capacity `0x1c0` that `0x4ae460`
tests against the live count at `+0x1e` — stores the vector base at `+0x18`,
and links every entry into the free list at `+0x1c`. Each entry carries its
own 16-bit handle at `+0x4`; the links at `+0x249` (previous) and `+0x24b`
(next) resolve through the game's thing table at `0x6d95c8`, and the
constructor's repeated push-to-head leaves the last entry as the head.
Allocation pops the head in `0x4ae460`; `0x4ae580` is the exact inverse and
runs when a thing is removed (the death path at `0x4d4ef6` and the generic
release at `0x483490`), decrementing `+0x1e`. The pool is a level-lifetime
bank of pre-made creature objects, not a per-arrival allocation.

`0x47f730` is the slot initialiser reached from `0x4ae460`. It writes the
definition pointer at `+0x36f`, links the new thing into the owner's list
through `0x4ab7a0` from the owner word, copies the coords, sets level 1,
derives health from definition words `+0x690`/`+0x692`, resets the
per-creature state words, and leaves the `TypeId` already written at
`+0x36e`. It never writes the thing/object type byte `+0x12b`; that byte has
its own three writers (`0x493991`, `0x4ad6ee`, `0x4ae63c`), while portal
arrivals identify their species through `+0x36e` and the definition at
`+0x36f`.

### The roster is the level's creature pool

The species a portal brings are chosen by the per-type weighted draw above,
not by pre-typing the 448 free slots. Each level's `Variables.kld` carries
`CREATURE_POOL` records (id 1) whose 12-byte payload is three little-endian
`i32`s: the `Creatures.kwd` id, a count, and the owning player.
`VariablesFile.creature_pools` decodes them. Measured from the shipped
editor maps:

- `level1Variables.kld`: `(7, 15, 3)` — fifteen Goblins.
- `level2Variables.kld`: `(5, 15, 3)`, `(7, 15, 3)` — Warlocks and Goblins.
- `level5Variables.kld`: 5, 6 and 7 at ten each, 10 at five, 12 at two.
- `WarrensVariables.kld`: 33 rows of 60, including player-4 rows for that
  rival Keeper.
- `Level19Variables.kld`: eleven rows of twenty.

The rows feed the executable's per-player type counts. The `CREATURE_POOL`
applier at `0x510720` calls `0x4faf00(player_thing+0x100d, creature,
count)`, which increments an existing entry in the 44-slot table at
`player_thing+0x100d`; the slot table `0x4fabf0` maps each `Creatures.kwd`
definition in index order to its runtime effective id (`vtable+0xb8`) with
stride 5 entries `{u8 id; u32 count}`. `0x4faea0` tests whether a count is
positive, `0x4faf50(table, type, 1)` decrements it after a successful spawn
(`0x4d1ead` inside `0x4d1de0`), and `0x4fafc0` clears a slot. A separate
path at `0x501442`–`0x501493` resets the local player's pool and re-adds
rows from the global array at `0x74aba6` with count at `0x74abba`; its
population was not located (BSS, no absolute writes found, likely indexed),
and no shipped `GlobalVariables.kwd` carries such rows.

Scanning the shipped maps finds 57 `Variables.kld` files, 47 with pool rows
and 942 rows total. The ids in them are only `{3, 4, 5, 6, 7, 10, 11, 12,
22, 23, 24}` and the players 3–7. The port rebuilds each player's
`PortalPool` from those rows with counts, and drops ids with no Keeper
`CreatureKind`: id 12 (the Firefly, a flat hero-side definition) and id 24
(the Rogue, whose row names room 15/Casino). Those rows still make the
level count as pool-backed, so they yield an empty pool rather than the
generated-level room fallback. The executable itself keeps all 44 type
slots.

## Verified: the runtime trigger tables and the node state word

A level runs its script from the runtime copies of the nodes, not from the
file. Two tables hold them, allocated by `FUN_005152d0` (arrays at
`Level+0x6388` and `+0x638c`, capacities at `+0x6392`/`+0x6396`, counts at
`+0x6394`/`+0x6398`). Each entry is 0x14 bytes and is the record itself plus
runtime state: `params` at `+0`, `id` at `+8`, `next` at `+0xa`, `child` at
`+0xc`, `kind` at `+0xe`, repeats at `+0xf` and the state word at `+0x10`.

Bit 0 of the state word is *enabled*. `FUN_004fd060` copies a loaded entry and
sets the word to 3 when the repeats byte is non-zero and 2 when it is zero, so
a node with `repeats == 0` never runs. `FUN_004fd0a0` decrements the repeats
byte and clears bit 0 when it reaches zero, but the generic walker never
reaches that call: the test at `0x50c07b` reads the return of the child walk,
and `FUN_0050c000` returns zero on every path (`0x50c107`), so the decrement at
`0x50c081` is unreachable and a condition stays enabled for the whole level.
What limits repetition is the walk's *mode* argument: a condition passes its
own repeats byte to its child chain (`0x50c06b`), and an action whose mode is 1
clears its own state bit after one run (`0x50c0dd`); any other mode leaves the
action enabled, so it runs on every tick its condition holds. A condition's
repeats byte is therefore the mode for its children, not a count for itself.
The core models exactly that: `repeats == 0` never runs, otherwise conditions
stay live and an action under mode 1 runs once.

That distinction is what makes MPD6's win reachable. Its tree adds the level
score through two `Flag` actions (`id 0x80`, `+22,500` each): condition 17
names two `Creatures.kwd` 23 (Dark Angels) and condition 11 names 25 slabs of
room 13 (the Temple). Once the score reaches 50,000, condition 18 plays speech
12, starts timer 0 and wins when the timer passes three seconds — but the
timer condition is a *child* of condition 18, so a walker that retired its
conditions after one repeat would never poll it. The old port did, and the map
could never be won.

Two walkers run the chains: `FUN_0050c000(tag, mode)` evaluates generic nodes
with `FUN_0050c120` and performs actions with `FUN_0050c980`, while
`FUN_004bda30` is the same walk over `FUN_004bdbb0`/`FUN_004be6b0` for the
other entry point. Both look a node up by signed id — non-negative ids in the
first table, negative ids in the action table — skip entries whose state bit 0
is clear, follow `next` when the test fails and `child` when it holds, and
pass the node's repeats byte down as the mode. The per-tick entry is the word
at `Level+0x12b4`: `FUN_005123a0` copies it to `+0x6390`, and the tick calls
`FUN_0050c000` with it and with the repeats byte of whatever node that id
resolves to (`+0x639a`). The word is copied from the level file's record 223
at payload `+0x1180` (`<Name>.kwd`, whose record id and size sit at `0x30` and
`0x34`); `+0x1182` holds the cadence 4 every shipped file writes. Reading all
56 maps settles it: the trigger files have many unreferenced roots — 27 in
`level1`, 117 in `Level10` — and the entry word starts one of them, not every
chain. The rest of the level's own chains are the 24 slots at
`Level+0x30b0`, stride `0x208`, filled from each `Players.kld` record's word 39
bytes before its end (player id at `-37`); the tick calls `FUN_0050c000` with
mode 1 on every non-zero slot. mpd3 is the clearest case: its entry word is
zero, player 3's slot holds 2, and node 2's sibling chain carries the whole
mpd3 script — condition 52, condition 73, the `+8000` score flag and the win.
Nodes reachable from neither the entry nor a player slot are dead editor data,
not a missing action: the only calls to `FUN_0050c000` are `0x4ff3d7` (the
entry) and `0x4ff3f4` (the 24-slot loop), and `FUN_004bda30`'s only caller
outside its own recursion is the player reset at `0x4b0a92`. No trigger action
calls either walker, so the core now walks only the entry and player chains.
A placed creature's tree is the exception: the thing record's word at +24 is
written to the
behaviour's `TriggerRoot` (`+0x418`) and the creature tick calls
`FUN_00491b30` on it, so those nodes run from the creature and the core keeps
them out of the level's roots. The keeper-creature record is 28 bytes and the
word sits just before its `Creatures.kwd` id at +26; the good-creature record
(199, 32 bytes) and each 32-byte member record of a hero party (201) carry
the same word at the same offset, and every non-zero value the campaign ships
resolves to a condition node in its map's `Triggers.kld`.

That walker is also the only one that runs the top condition layer:
`FUN_00491b30` calls `FUN_00491c50` with the thing in `ecx` and the node on
the stack. `FUN_00491c50` has just three cases that read the thing — 36
`Creature Health` (`0x491c81`, `100 * [+0x40] / (definition+0x692 scaled by
the level's health row)`), 37 `Creature Gold Held` (`0x491d09`) and 49
`Creature Experience Level` (`0x491d91`, the level byte at `+0x402`) — and its
default arm loads the owner player at `thing+0x2a` and calls `FUN_004bdbb0`
with it, so every other kind is the player-facing middle layer's condition.
(`thing+0x2a` is the owner player stored beside the owner id at `+0x28`; see
the mana-contribution section below.) The port answers all three from the
subject: 37 divides the gold the creature carries (`+0x3fa`, the port's treat
purse, which an authored creature's record gold seeds) by the definition's
shipped capacity (`Creatures.kwd` `+0xF1E`, mapped through `+0x69C`) scaled by
the level's row at `settings+0x13b` (`0xe1 + 5 * 18`, so stat row 6).

## Verified: how a creature event reaches its node

Kinds 3 through 16 are the creature-event conditions, and no evaluator reports
them. The top layer `FUN_00491c50` sends 3..16 to its `return 0` arm
(`0x491c78`, shared with 50, 54, 55, 63 and 65), the middle layer
`FUN_004bdbb0` starts at 19, and the base evaluator `FUN_0050c120`'s jump
table at `0x50c82c` sends 3..16 to the unhandled arm `0x50c7d9`, which logs
through `0x697468` and answers zero. A chain that polls one of them is dead:
the campaign ships nine kind-16 level roots and one kind-12 root that the
original never reports.

The event itself is `FUN_00491be0(thing, kind, 0, 0)` at `0x491be0`. It takes
the thing's trigger root from `thing+0x418`, the word the thing record stores
at +24, resolves it through `FUN_0050bf40`, and walks the sibling chain at
`+0xa` from that node. For every condition whose kind byte `+0xe` equals the
argument and whose state word `+0x10` still has bit 0 set, it calls
`FUN_00491b30(thing, node.child, node.repeats)` — the ordinary tree walk with
the thing as the condition subject — so the matching node's children run as
though the condition held. A node whose repeats byte is zero is skipped,
because `FUN_004fd060` loads it with the enabled bit clear. The
`FUN_004fd0a0` decrement after the child walk is never reached:
`FUN_00491b30` returns zero on every path (`0x491bd1`). A raise therefore
runs the event's actions and leaves the tree armed for the next one.

The call sites name every kind: 3 created (`0x500a0c` in the tile-placement
path, `0x50e39c` after a map tile is processed), 4 killed (`0x480285`),
5 slapped (`0x4841ec`, `0x48423f`), 6 attacked (`0x45993b`), 7 imprisoned
(`0x476464`), 8 tortured (`0x455ffe`), 9 converted (`0x4e744e`), 10 claimed
(`0x4855e9`), 11 angry (`0x4738a3`, `0x483d95`), 12 afraid (`0x48209c`),
13 steals (`0x47d2a6`, `0x47d676`), 15 stunned (`0x489792`), 16 dying
(`0x483d4d`, which also sets bit `0x200000` of `thing+0x3e5`), 54 hunger
sated (`0x4729fc`), 63 sacked (`0x450dcc`, `0x4510f1`) and 65 picked up
(`0x4b61ee`). No site raises 14.

`0x50d860` is a different path, not the event raiser: it looks a node id up
in the condition or action table and enables or disables it (`0x4fd0c0` for
conditions, `0x4fd280` for actions), recursing through the row's child and
next ids. Its callers are the tile-placement and clear paths (`0x50dff5`,
`0x50e38e`, `0x500f02`, `0x500f1d`), so it marks the nodes a map tile names,
not the nodes a creature event names.

The core follows the event path: `World::script_raise(subject, kind)` scans
the subject's own sibling chain and runs the matching node's children with
the node's repeats byte as the mode. Installing a level's script raises 3
once for each authored creature and party member, the tile-placement push at
`0x500a0c`; a creature's death raises 16 and then 4; a slap raises 5 on the
creature it lands on; a hero's blow raises 6; the dread sample raises 12
at `0x48209c` on each over-threshold thing after the early gates. Claims raise
10 on the claiming imp, a finished meal
raises 54, the angry threshold raises 11 (payday shortfalls, the Make Unhappy
special 126), stun raises 15 (special 123), portal departures and rival
abandonments raise 63, and a prison capture raises 7 on the hero. No
condition in 3..16 is polled from the level's counters any more, matching
`0x491c78` and `0x50c7d9`. Conversion raises 9 on the skeleton a prisoner
becomes, and theft raises 13 on the thief. Kinds 8 and 14 have no source in
the port's simulation yet — no torture event on a placed thing and no leaving
route other than the sacked 63 — so they stay unraised; 11, 14 and 15 have no
shipped node at all. Condition 73 is not one of them: the middle layer's case `0x4be58b`
reads the player's grouped-creature counter (see the dispatch table above),
so it is state, not a raised event. The counter is the dword at `player+0x47b`:
the add sites `0x508bac`/`0x50ac8f` test the low byte of `0x6dda58` (variable
223, shipped 8) and insert the creature id into the per-player set at
`+0x24d`, `0x48601f` and `0x50acf0` clear it, and `0x45e719`/`0x480403`/
`0x50ad3d` drop a member that dies or leaves. The gesture is the shipped
manual's 15.3.1: while possessing, press 7 and click the creature to add it;
Ctrl+G releases the followers and leaving possession disbands the party.
The executable's command table at `0x696d4c` registers the click handler
`0x5083e0` for command `0x1a` (entry id at `0x697194`). The click word's
top nibble (`ebx`) is 0, 1 or 2 for that spell slot's cast path at
`0x508c17`, 3 for the group-add branch at `0x508bac`, and bit `0x8000000`
of the word selects the attack path instead; the other path runs when that
bit is clear. The group add takes the id from player vtable slot `+0x338`.
The port counts the living Keeper creatures still in the group and walks
them toward the possessed leader, and `World::cast_possessed_spell` ports
the explicit slot path.

The same handler's other path is the attack command, not a move order: after
player vtable slot `+0x334` returns a thing id it calls `0x50b3c0` and stores
the result in `PossessedTargetAttackTime` (`+0x4c5`) together with
`PossessedTargetTag` (`+0x4c3`), which is the shipped manual's "will attack
anything that you attack". The player record's `PossessedMovementFlags`
(`+0x47f`) is only initialised at `0x47ff2b` and read by the debug dump in
this build; a flat displacement sweep finds no behavioural reader or writer
for it. Nothing in the player record names a tile a group should walk to, so
the port's group move order is recorded as a policy rather than a recovery
(what a ground click on a possessed selection does in the original stays
unrecovered; the per-creature destination it would have to reach is the
`MoveTo` state named by the strings at `0x689774`). The attack half is now
ported: `World::order_possessed_attack` keeps the tag/tick pair, the leader
and its group close on the named hero or rival creature and strike it ahead of
sighting (`World::creature_attack_target`), and the target drops when it dies,
leaves, lapses, or possession ends (`World::release_possession` clears it with
the party). The lapse is recovered, not policy: a `Fields.java` sweep for
every instruction naming `+0x4c3`/`+0x4c5` finds one writer (the click handler
at `0x508971`/`0x50896b`), one reset (level/player init `FUN_0047f730`
zeroes both words), one behavioural read (the per-player update `FUN_00480e40`
clears the tag once `AttackTime + DAT_006dd618 * 3 < FUN_0050b3c0()`), and one
read that only feeds the debug dump (`FUN_00488270` formats
`PossessedTargetTag`/`PossessedTargetAttackTime` from `0x68f118`). The
cadence word is the level's `+0x1182` (4 in every shipped level), so the order
stands thirteen counter ticks; the `0x45bea0` hit at the same offset addresses
a thing record through `DAT_006d95c8`, a different structure that happens to
share the displacement. The GUI left-clicks an enemy tile to name it and
right-clicks to keep the policy move order.

## Verified: the fourth evaluator, an action point's own walk

The evaluator that handles conditions 39, 40, 41, 42, 62, 69 and 70 is
`FUN_004a78e0`. It is not part of the level's walk; it is the condition
handler of each action point's private trigger chain. The point's per-tick
update `UndefinedFunction_004a7150` (reached through its vtable slot at
`0x65e750`) reads a `u16` trigger id at `AP+0x34` and, when it is not zero,
calls `FUN_004a7830(id, *(byte *)(AP+0x36))`. That walk follows positive ids
through `FUN_0050bf40` and negative ones through `FUN_0050bfa0`, performs
actions with the base performer `FUN_0050c980` only, and clears node state
with `FUN_004fd0a0`. Every kind `FUN_004a78e0` does not name falls through to
the base evaluator `FUN_0050c120`, so the level's three switches are still the
authority for all other kinds.

The evaluator reads the point's rectangle from `in_ECX`, as `u16`s at
`AP+0x38/0x3a` (start) and `AP+0x3c/0x3e` (end), both inclusive. Its cases:

- 39 `AP Creature Count` (`FUN_004a7190` + `FUN_004a75f0(thing, player,
  kind)`): parameters `[op][player][creature kind][category][value]`. The
  category is 2 only when byte 3 is 6 (good creatures) and 0 otherwise
  (Keeper creatures); the owner is `thing+0x2a + 0x1000` against the player
  byte; creature kind 0 means any. Compared with the operator and value.
- 40 `AP Claim Part Of` and 42 `AP Slab Types` are one routine
  (`FUN_004a7350(player, terrain)`): `params[1]` is the owner (0 = any) and
  `params[2]` the tile's `Terrain.kwd` code (0 = any). With both zero the
  routine returns the point's area outright. With an owner it requires the
  tile's terrain definition to carry the claimable flag (bit 2, mask
  `0x4`, of the word at `terrainDef+0x17b`) and the tile's slab word (`u16`
  at `tile+8`, low 12
  bits) to equal the player record's field at `+4`; with a terrain it compares
  the byte at `tile+10`, which is the terrain code. Both filters are
  `AND`ed. Compared with the operator and value. The shipped maps pin the
  owner field: a `Map.kld` tile is four bytes and the second is its owner —
  level 1's heart stands on terrain 14 with owner 3 and the Good Player's
  rooms stand on owner 1, while its claimed-path tiles are 14 owned by 1 and
  four owned by 3 — so the player field at `+4` holds the player id itself.
- 41 `AP Claim All Of`: the same count against the point's own area, with the
  comparison hard-coded to `==`; the record's operator and value are never
  read, which is also why a point naming neither owner nor terrain passes.
- 62 `AP Tag Part Of` (`FUN_004a74d0`, byte 1 unused): the point's tiles whose
  task list (`FUN_004fcd00`, task types 1 and 2) contains them. Compared with
  the operator and value.
- 69 `AP Tag All Of`: the same count `>=` the number of the point's tiles
  whose terrain flags carry bit 8 (`FUN_004a7570`); fixed `>=`, the record's
  operator and value are never read.
- 70 `Possessed Creature Enters` (`FUN_004a7240`): true when a thing whose
  `thing+0x12` equals the category and whose possession bit `0x80` at
  `thing+0x3e5` is set (the good-creature branch tests `thing+0x145 & 8`)
  stands inside the point after the owner/kind filters. Parameters
  `[0][player][kind][category][0]`; no comparison.

The shipped data agrees with all of it. All 972 action points have a `+0x34`
trigger id that resolves to an existing node (the `u16` at payload `+20`), the
`u16` at `+22` is the authored point id and `+18` its flags. Action point
chains use condition kinds {1, 2, 34, 39, 40, 41, 42, 62, 69, 70} and action
kinds {1, 7, 8, 14, 22, 32}, all of which the base performer handles. Only 143
of the 181 condition-39 records (59/77 of 40, 43/53 of 41, 77/87 of 42) are
inside action point chains; the rest are in global chains, where the original
has no case and returns false; 62, 69 and 70 occur only inside action point
chains. Level 1 exercises the semantics directly: AP 20 is 15 tiles with a
`<15` tag count, a claim-all (which passes only once every one of the 15
tiles is the player's) and terrain checks on Rock 2, Reinforced Wall 9 and
Hatchery 13; AP 21 is its 9-tile neighbour with the same claim-all and `<9`
tag pair. The 42 records also fix the encoding: `params[2]` is the
`Terrain.kwd` code the point's tiles carry at `tile+10`, with 26 (Stone
Bridge), 22 (Graveyard) and 21 (Temple) among the campaign's values, and
`params[1]` is the owner matched against the slab word. The core preserves
each placed or party hero's authored `Things.kld` species byte and compares
condition 39 against it (`hero_species`, save format 66), falling back to
the kind's canonical id for generated heroes.

## Verified: the room-kind descriptor table

`Room::Update` (`FUN_004d9550`) recomputes the furniture count with
`FUN_004d8fc0`, calls `FUN_004d9660`, then dispatches on the room's kind byte at
`room+0x18`: a descriptor table starts at `0x693d30`, each entry is `0x29`
bytes, the kind byte sits at entry `+7`, and the per-kind handler is the third
code pointer at entry `+16`, called only when it is nonzero. The entries hold
four pointers (for kind 14 they are `0x4d2330`, `0x4d2340`, `0x4d24c0` and
`0x4d2660`).

The Graveyard's handler `0x4d24c0` is **not** where corpses are consumed. It
calls `0x4d26e0`, which walks the room's tiles and gives every thing on them
whose `+0x12` word is 6 and whose `+0x28` owner word differs from `room+0x1d`
back to the new owner through vtable `+0x24`, removing from play (via
`0x4db600`) those that are no longer in a room. It then zeroes `room+0xa0`,
walks the room's tile chain from `room+0x2d/0x2e`, asks the tile manager
(`[0x6d850c]`'s vtable slot `+0x1d8`) for the next tile and passes it to the
placement gate `FUN_0044cc60`, setting `room+0xa0 = 1` when a tile still wants
furniture. That makes it the room's furniture/space update. Ghidra never
defined it as a function because only the runtime-filled table reaches it; it
has to be disassembled at the address, not decompiled from the procedure
inventory.

No corpse thing feeds the meter either. The entry point is the thing-removal
path at `0x4a7c88`..`0x4a7cab`: when the thing's `+0x131` room word resolves
through `0x6d95c8` to a room whose kind byte is `0xe`, it calls
`FUN_004d2400(room, thing)` before the thing is taken out of play. `Room::Update`
never touches `room+0x49`, so the room tick and the decompose meter are two
separate paths. The rule is recovered under "Recovered: the graveyard's
decompose meter" below.

## Recovered: the graveyard's decompose meter

A thing that leaves play while standing in a Graveyard feeds the room's meter.
`0x4a7c94`..`0x4a7ca9` is the whole gate: the thing's `+0x131` must be nonzero
(it is the thing id of the room the thing stands in),
`[0x6d95c8 + index*4]` must resolve, and that room's kind byte `+0x18` must be
`0xe`. Only then does it call `FUN_004d2400(room, thing)`, `ecx` holding the
room.

`0x4d2400` computes the contribution from the departing thing:

1. The base is the u16 at `[[thing+0x128]+0x6bf]` — `thing+0x128` is the
   thing's definition record and `+0x6bf` a word inside it (`0x4d240e`,
   `0x4d241d`).
2. Unless the level byte at `thing+0x12c` is 1, that base is scaled by a signed
   percentage read from the settings block: `(i16)[[0x6cf048]+0x225 +
   (thing+0x12c)*2]`, divided by 100 with the `0x51eb851f`/`sar 5` sequence
   (`0x4d2426`..`0x4d245b`). Level 1 therefore means "no scaling", which is
   why the byte's own value is never looked up.
3. The product is clamped to 0..`0xfffe` and its low sixteen bits are added to
   the dword at `room+0x49` (`0x4d247d`..`0x4d2489`). The running sum is not
   clamped, only the increment.

`room+0x49` is the room's `DecomposeValue` in the per-kind dump table (see
"Recovered: what a thing's definition slot holds" below), the word the Casino
and Combat Pit reuse for their own counters. The room's corpse list is the one
at `room+0x10`, dumped as `DeadBodyList`: `0x4d2340`, another of the kind-14
descriptor pointers, walks it, takes each entry out of the room with
`0x4db870` and releases it through vtable `+0x24` with the word
`[0x6dd5d0]`.

The word at `+0x6bf` is a per-creature corpse magnitude, and its load chain is
pinned. The row filler copies `Creatures.kwd` row `+0xF22` into settings
`+0x1312` and marks the field present at `+0x16c` (`0x55f61c`..`0x55f629`);
the settings-to-definition copier then writes it to definition `+0x6bf`
(`0x48b678`..`0x48b67f`). The record's own `+0x6bf` column is a different
field and has no bearing on this one. Across the 44 shipped rows the value is
200 on most, 5000 on the Dark Angel (row 22), 500 on the Unique Dark Angel
(row 43), and 0 on the Imp, Vampire, Skeleton, Stone Knight and the unique
Skeleton and Vampire — most corpses are worth 200 points, the Dark Angel's
5000, and imps and the undead none. The executable has no field dump for the
creature definition (unlike the room and thing dumps), so no shipped string
names the column, and this routine is its only behavioural reader in the
image. The definition's only other writers are the zeroing constructor
(`0x489edd`), that copier, the attribute setter's id `0x13` (`0x48c8fb`) and
the definition-to-definition copy (`0x513568`).

The dead body's `+0x12c` byte is the creature's **level**, not a corpse stage,
and that is what the percentage row is keyed on. Do not conflate it with a
live creature's `+0x12c`, which is a definition pointer
(`[creature+0x12c]+0xf4` at `0x4c751b`); the dead-body class has a byte in that
slot. The dead-body routine `0x4a7a90` holds the only byte-wide store to that
offset in the image (`0x4a7b3e`), and the byte comes from its fourth argument.
The only direct caller is `0x4aeb7c` inside the thing manager's dead-body maker
`0x4aeb20`, which forwards its own fifth argument. That maker has three call
sites; the creature-death one (`0x4804e5`) passes the level byte from
`creature+0x402` (`0x4804b7`, pushed at `0x4804d5`) — the Level field the
creature dump names — while the other two (`0x4ad998`, `0x514d86`) pass a byte
from their own record. The routine also
stamps the creature type id into `thing+0x127` (`0x4aeb76`), resolves that type
to the definition through the manager's vtable slot `+0xc0` and stores the
pointer at `thing+0x128` (`0x4a7ab7`..`0x4a7ac6`), and sets the dead body's
`+0x40` (the health its rot step drains) to variable 23 — shipped 60 — times
the level cadence (`0x4a7b25`..`0x4a7b3b`), 60 × 4 = 240 as shipped.

Level 1 is the special case: `0x4d2414` compares the byte with 1 and skips the
scaling, so a level-1 corpse contributes the column's raw value. Higher levels
multiply by the `i16` at `game+0x225 + level*2` over 100, the same shape as the
health and threat curves. The dead-body draw code `0x4a80d0` uses the byte the
same way on a second definition word: level 1 takes `def+0x626` raw, other
levels scale it by the table at `game+0x2d9 + level*2`
(`0x4a80fe`..`0x4a813d`), and `+0x626` is attribute `0x1d` of the definition
setter's table. Both tables sit in the curve block the initialiser mentioned
under the health cap fills with 100s, so no level is retuned in the shipped
build. The draw code also packs the level as `(level + 0xf) << 8` at
`0x4a80de`, which is `0x1000` for level 1.

The meter spends at global variable **26**. `0x4d248c` loads `[0x6dd634]` into
`edi`; the settings block starts at `0x6dd5d8` and holds id N at
`0x6dd5d8 + (N-3)*4`, which makes `0x6dd634` id 26, and `GlobalVariables.kwd`
ships it as **60**. Its setter is `0x510b78` (table entry 24), the same
`mov %eax,slot; ret 4` stub shape as its neighbours.

Two gates stand between the meter and a spawn, in this order:

1. `FUN_004d2c10(owner)` gets the owner thing from `FUN_004da430(room)` first.
   `0x4d2c10` sums `+0x64` (TotalCapacity) over every kind-`0xe` room in the
   owner's room list (`owner+0x36`, next at `+0x8`). It then counts the things
   in *this* room's list (`room+0x6`, next at `+0x10`) whose `[thing+0x36f]`
   record has bit `0x800000` set at `+0x686` and whose vtable `+0x28` answers
   0, and returns 1 while that count is below the summed capacity. At capacity
   it posts manager event `0x25` with parameter `0xe` through `0x4ba8e0` and
   returns 0.
2. Only with that answer 1 does `0x4d24a2` compare `room+0x49` with the
   threshold; when the meter is at least `[0x6dd634]` the threshold is
   subtracted and `FUN_004d27b0(room)` is called.

`0x4d27b0` creates one creature:

- the type byte is `[[room+0x19]+0x44f]`, and `0x4dfe63` copies it from
  the settings block's `+0x46a` (the copier's view of `Rooms.kwd` `+0x396`)
  — the Graveyard row holds 8.
- if the room's AutoPlacedObjectList (`room+0xe`, next at `+0x129`) holds
  things whose type byte `+0x12b` is `0x4b`, the tile manager's RNG
  (`[tilemgr+0x15a0]`, `*0x19660d + 0x3c6ef35f`, `ror 13`, `div count`) picks
  one of them and its `+0x1a` position is reused; otherwise
  `FUN_004d9e80(room, &pos, 1, 0)` hands back a free tile.
- `FUN_004ae430(type, word[room+0x1d], &pos, &out)` makes the creature,
  with `ecx` at `tilemgr+8`. The remaining calls are presentation:
  tile-manager vtable `+0x388` type
  `0x138` at the new thing's cell, sound `0xc3` through `0x483240`, and
  manager event `0x42` with the owner and the new thing's `+0x4` word.

The creature ids in this build are 1-based, the convention the shot, spell and
object ids already follow, so type 8 is row 7 of `Creatures.kwd` — the
**Vampire** (the Skeleton is row 8, type 9). `0x4b` is 75, row 74 of
`Objects.kwd`, the **Graveyard Crypt**. The shipped rule is therefore: a
Graveyard collects 60 decompose points and raises a vampire, on a crypt tile
when it has one and on a free tile otherwise. `FUN_004d2550` places those
crypts by looping `room_tiles / 10` times over `FUN_004d2940`, which picks a
tile whose eight neighbours are all free eligible tiles of the same owner's
Graveyard using the persistent map RNG; the resulting non-adjacent interior
crypts block the placement gate `FUN_0044cc60` (its Graveyard branch rejects
a tile already holding a crypt) and are preferred by `FUN_004d27b0` when
`[room_type+0x44f]` is nonzero.

## The temple's sacrifice table

Variable id 43 (`SACRIFICES_ID`) in `GlobalVariables.kwd` is sixteen recipes.
The world copies them to `world+0x2e00` in 31-byte entries — three `(u32 type,
u8 id)` slots at `+00/05/0a`, the count at `+0f`, the reward at `+13` and its
`i32` data at `+17` — and `world+0x639b` holds the count (`FUN_0050be80`,
`FUN_0050b54`). A Temple holds three item slots at `room+0x49/0x4e/0x53` and a
FIFO at `+0x58` (head, `0xff` when empty), `+0x59`, `+0x5a`, with effect
counters at `+0x5b`–`+0x5d`; `FUN_004e6020` gives the slotted creatures job
`0x6b`. `PORTING.md` lists the sixteen recipes and which ones FreeDKII plays.

## Recovered: the two amount pairs in `KeeperSpells.kwd`

Each 406-byte record has a run of numbers between `+0xD0` and `+0x118`. They
are two `(kind, amount)` pairs, `+0xD0`/`+0xD4` and again at `+0x114`/`+0x118`;
`FUN_004ec8b0` copies both into the runtime spell at `+0x43`/`+0x47` and
`+0x4C`/`+0x50`, and `FUN_004b2a40` picks the second pair when the cast names
a target:

| record | `+0xD0` | `+0xD4` | `+0x114` | `+0x118` |
| --- | --- | --- | --- | --- |
| 1 Sight of Evil | 5 | 0 | 7 | 0 |
| 3 Call to Arms | 10 | 0 | 10 | 0 |
| 4 Create Imp | 1 | 1 | 1 | 4 |
| 6 Thunderbolt | 150 | 0 | 200 | 0 |
| 7 Turncoat | 25 | 0 | 40 | 0 |
| 8 Tremor | 5 | 3 | 7 | 3 |
| 9 Inferno | 100 | 1 | 125 | 1 |
| 10 Heal | 16000 | 0 | 25000 | 0 |
| 11 Chicken | 60 | 0 | 90 | 0 |
| 12 Create Gold | 1 | 1000 | 1 | 2000 |

The core now reads the first word of both tier pairs as seconds for Turncoat
(25/40 s) and Chicken (60/90 s), targeted and bare respectively, and applies
the timer to the target. The immunity checks read the raw definition
`+0x686` word. `0x55f974` loads `Creatures.kwd` record `+0xEFC` into settings
`+0x12ec`, and `0x48ba8c`/`0x48ba92` copies it to definition `+0x686` behind
presence `+0x25c` (set at `0x55f97a`); the settings clear at `0x55f139`
zeroes `+0x3f0..+0x1939` before the filler runs, so the OR at `0x55f98c` keeps
the record word. The Turncoat
handler `0x4a5470` tests bit 9 (`0x200`) with `test dh,2` at `0x4a54b1`; the
Chicken handler `0x4a51c0` tests bit 17 (`0x20000`) at `0x4a5217`. In the 44
shipped rows Turncoat's bit is set on Prince Tristran, King Reginald, Prince
Felix, Horny, Stone Knight, Lord Of The Land and Prince Balder (ids 2, 21,
26, 27, 28, 29, 31); Chicken's bit adds Unique Firefly (32) and Unique Rogue
(40). Only Horny among the Keeper creatures carries either bit. The port
carries the full 44-word table (`creature_record_flags`), checks the two bits,
and resolves placed and party heroes through `hero_species` so named and
Unique rows keep their own words; the Chicken form has no row and uses the
hero's original species word. The `boss` flag is not a blanket immunity.

The `+0xDC` word (4, 8, 16, 20 or 0 per row) may be an effect code, and
`+0x11C` is the shop price already pinned by `freedkii-kwd`'s `spell_costs`.
The cast's choice between the pairs is now pinned (the shot section below has
the disassembly); what the *second* word of each pair means is not — Create
Gold's 1000/2000 and Tremor's 3/3 are the only hints, and the core's `Create
Gold` conjures a 300-gold pile, its own number. The stride is not a code
immediate (no `imul` by 0x196 in `.text`), so find it through the loader's
stride or the table's base rather than by scanning for 406.

## Recovered: the `Special [ ... ]` effects and the `+0x240` ring

The shot, creature and spell maps came from copiers. The special objects do
not have one: `Objects.kwd` rows 116 to 128 are named `Special [ Increase
Level ]`, `Reveal Map`, `Make Safe`, `Destroy Walls`, `Increase Gold`, `Mana
Boost`, `Stun Imps`, `Receive Imps`, `Make Happy`, `Make Unhappy`, `Kill
Creatures`, `Heal All` and `Locate Hidden Land`. Their records carry no
parameter: across the thirteen records the only differing numbers are the id
byte, stale pointers the table always ships, and one flag word (0x201 on
`Increase Level`, 0x200 on the other twelve), so the effect has to live in
code keyed on the object id.

The shipped maps do place them: 180 object records across the 56 maps, led by
Reveal Map, Locate Hidden Land, Stun Imps and Make Unhappy, alongside Hero
Gate 2x2 (113) 53 times and the MPD markers (129/130). FreeDKII now stages
each one where the author painted it and runs the effect when the Hand uses
it.

The exe does dispatch on the id: `FUN_00406a30` loads the object id from
`definition+0x12b`, subtracts 8, refuses anything above 0x79, and jumps
through a byte index table at `0x4080f4` (0x7a entries) into the jump table at
`0x4080e0`. Both tables are in the file, so the mapping is exact: ids 117 to
126 and 128 to 129 all share one target (0x406fb9), 127 has its own
(0x406ffa), and 116 falls through with the ordinary objects.

The shared target does not apply an effect itself; it queues something. It
fills an 18-byte record (tile, two cleared dwords, the constant 0x58, a tile)
and passes it to `FUN_0042d8a0` → `FUN_0051ac30`, which stores it in a
32-entry ring: count at `this+0x240`, next slot at `this+0x248`, one entry
every `0x12` bytes, wrapping after 32. `Heal All` (127) instead writes a 5 and
a tile into `thing+0x1398`/`+0x13a5`. A second path runs when a flag in
`definition+0x12c`'s target is clear: it compare-chains ids 95, 116 and 130 and
queues the constants 0x71, 0x7c and 0x82 instead. Just before the dispatch the
function calls the object's own method through `vtable+0x74`, so the effect
lives in that object method, not in the ring; the constants are network
message ids, as the next paragraphs show. The effect method itself is
`FUN_0049aee0`, and every id it handles now has a body. FreeDKII stages the
objects and runs those bodies on use; the effects that need machinery this
port lacks are listed with the Temple rewards below.

The object path and the ring are separate. The carrying/dropping state machine
`FUN_00406a30` is a `CPlayer` method that keeps its drag state at `+0x1398`,
and it names the constants plainly: a carried thing whose type is 117-126, 128
or 129 queues `0x58`, type 127 (`Kill Creatures`) is handled inline (state 5,
the type and the tile stored at `+0x13a7`/`+0x13a5`), and the earlier branch
queues `0x71` for type 95, `0x7c` for type 116 (`Increase Level`) and `0x82`
for type 130. Those are network message ids, not effects.

The ring those messages go into is the player's **outgoing packet ring**:
`FUN_00519a30` writes at the write index in `+0x248` and refuses once
`+0x240` holds 32 records, `FUN_00519ab0` reads the record at `+0x244` and
decrements `+0x240`, and `FUN_0051ac80` is the drain loop. It pulls records
until the ring is empty and hands each 18-byte record to the sink registered
at `+0x10` (after the filter at `+0x14`) and then to the broadcast sink at
`+0x18`, counting drops at `+0x270`/`+0x274`. So the ring serialises and
forwards a message; it never applies the effect, which is why draining it
leads to sockets rather than to the world.

`FUN_0049aee0` is where the effect runs. It is a virtual method on the special
object (`ECX` is the object, the argument the using player), so no static call
reaches it, and it switches on the object's own type byte at `thing+0x12b` —
the same byte `FUN_00406a30` reads. The ids are exact `Objects.kwd` row
numbers; every case matches its name:

| id | `Objects.kwd` | body |
| --- | --- | --- |
| 117 | Increase Level | `FUN_0049b150`: each creature in the user's list (`player+6`, next `+0x10`) gains one level through `0x483630` and is healed by its level-scaled maximum through `FUN_004a98b0` |
| 118 | Reveal Map | inline: when the user is the local player (`DAT_006cfee0` vtable `+0x264`), `FUN_0044aa40` sets bit `0x20` of every tile's flag byte (`tile+9`), redraws each tile and rebuilds the minimap; the reveal is per client |
| 119 | Make Safe | `FUN_0049b270`: for a tile owned by the user, each of the eight neighbours that is diggable (`FUN_0044c860`) and owned by the user or by `DAT_006dd5d0` has its wall health (`tile+6`) raised to the terrain row's `+0x1ad` through `FUN_0044bab0` |
| 120 | Destroy Walls | `FUN_0049b480`: every diggable tile outside the user's ownership whose terrain definition `+0x17b` has bit `0x800` is drained to zero wall health (`FUN_0044bab0(-health)`, so the wall collapses) |
| 121 | Increase Gold | `FUN_0049b5a0`: room gold top-up; Heart slot 25 |
| 122 | Mana Boost | inline: `FUN_004b7c90` adds `DAT_006dd640` to the user's mana at `player+0x82`, clamped to `+0xfee`, and the same amount to `+0xff2` (`OneShotManaGain`) |
| 123 | Stun Imps | `FUN_0049b700`: every other player's imps (definition `+0x686` bit 0) not standing on the reward tile are given job `0xce` |
| 124 | Receive Imps | `FUN_0049b810`: spawns `DAT_006dd9fa` imps around the tile, copies the species of an existing imp, levels each four times and gives job `0xd3` |
| 125 | Make Happy | `FUN_0049ba70`: `FUN_0047f2b0` on each creature in the user's list |
| 126 | Make Unhappy | `FUN_0049bb30`: `FUN_00483d70` on every other player's creatures, then `creature+0x456 = 100` |
| 127 | Kill Creatures | `FUN_0049bc20`: its `u16` argument indexes `DAT_006d95c8` to a creature, skips one owned by the user, and deals that creature's whole health as damage through `FUN_004a98b0` |
| 128 | Heal All | `FUN_0049bcf0`: every creature in the user's list is healed to its level-scaled maximum |
| 129 | Locate Hidden Land | `FUN_0049be10`: maps `DAT_00749850` (5→0, 8→1, `0xb`→2, `0x10`→3), calls `FUN_00558430(index, 1)` on the `0x749848` map overlay and bumps `DAT_00749893`; the effect is a minimap reveal, which this port does not model |

The room-kind numbering the gold arm uses is the descriptor table's, not
`Rooms.kwd`'s row order: `0x693d30` holds 0x29-byte entries, the kind byte at
`+7` and four code pointers from `+8`, and kind 13's first pointer is the
Temple constructor `0x4e63c0` (row 12), so kind = row + 1. Kind 1's pointer
family (`0x4e8480`, `0x4e8760`, `0x4e8840`, `0x4e8860`) is the gold code, which
pins kind 1 as Treasury.

Job `0x1d` (`0x4652f0`) uses slot 24 (`0x6dd62c`) for both treasury tiles and
the heart (shifted left four), while Increase Gold (`0x49b5f1`) reads slot 25
(`0x6dd630`) for the heart. Slot 25 is variable 178, written by its setter
`0x51113a`; `GlobalVariables.kwd` ships 1000 and no shipped level overrides
it, so the Heart capacity is 1000 << 4 = 16000.

Two pieces around the table stay open. The Temple's reward applier
`FUN_004e64d0` resets the three slots and the FIFO and switches on the reward
kind — 1 spawns a creature with `FUN_004ae430`, 2 creates the `Objects.kwd`
thing with `FUN_004ae5f0`, 3 feeds an id to `FUN_004da430` and `FUN_004b7c90`,
4 adds to `player+0xff2` — but it too has no static caller, so how a matched
recipe reaches it is still unlocated. And the `FUN_00493430` dispatcher on
`player+0x12b` described in the earlier notes is a player-use state machine,
not this table: its cases are `0x0a`/`0x4a`/`0x82`, not object ids, so the
old "0x82 versus row 130" contradiction does not affect the per-object
effects; the ids in `FUN_0049aee0` all match their rows exactly.

FreeDKII pays all five Temple recipes whose rewards are these specials and
whose slots captured heroes can fill — Receive Imps (124, twice), Mana Boost
(3 Monk), Make Safe (2 Dwarf + Mistress) and Reveal Map (Firefly + Dark Angel
+ Knight) — in `World::apply_temple_reward`. Firefly and Rogue have their own
`HeroKind`s. Mana Boost adds the shipped 50000 (variable 28, `DAT_006dd640`,
set by `0x510b9f`; no level overrides it) and Receive Imps brings ten
level-5 imps (the count `DAT_006dd9fa` is variable 188, setter `0x5111be`,
shipped as 10; the four level-ups are recovered). Reveal Map
is logged and changes nothing, because FreeDKII draws no fog of war; Make Safe
now repairs the walls beside the Keeper's ground, using the tile wall health
recovered below.

The campaign's 180 placed specials now run through `World::use_special_at`:
Increase Level, Increase Gold, Mana Boost, Stun Imps, Receive Imps, Make Happy,
Make Unhappy, Heal All, Make Safe and Destroy Walls have effects. Wall health
comes from `Terrain.kwd +0x1FF`, seeded per authored terrain code and drained
by `FUN_0044bab0`; Make Safe repairs the eight neighbours of owned ground and
Destroy Walls collapses every Reinforced Wall outside it. Kill Creatures takes
the creature standing on the object's tile, kills a rival's and spares the
player's, and Locate Hidden Land marks a map overlay the port does not have;
the latter is consumed with a log line. Increase Gold spends variable 27's
budget (`0x6dd63c`, shipped 10000; Level17 raises it to 50000) topping owned
Treasury rooms up to `tiles × 3000` and an intact Heart up to variable 178's
slot `25 << 4` (shipped 1000 << 4 = 16000); any leftover budget is dropped
as a loose pile at the special's tile (`0x449c50`). Stun Imps uses a
ten-second stun timer in place of the unrecovered job `0xce`. The dword immediates stored to `+0x139` in the
`0x496xxx`–`0x499xxx` creature-AI region are `0, 3, 6, 9, 0xd, 0xe, 0xf,
0x10, 0x13, 0x20, 0x26` (an image-wide `movl imm, 0x139(reg)` scan;
`0xce`/`0xd3` arrive via register, and other structs reuse the offset
as words, so the immediate set is a lower bound, not the enum). The job-0
branch seeds the job from `[thing+0x12c]+0x11b`, and nonzero jobs dispatch
through a 5-dword-per-entry table at `0x6cfa04` (`lea 0x6cfa04(,edx,4)`
with `edx = job*5` at `0x495f8d..0x495f90`, handler called with the
creature in `ecx`). The table sits past the file-backed part of `.data`
(raw end `0x2c9800` vs table file-offset `0x2cd404`), so it is built at
run time and the job count is unrecoverable statically. This table is the reference for the rest.

## Recovered: the keeper spell definition map

The Keeper Spells registration (`push $0x196`, same `FUN_005a8dc0` block) is
followed by `FUN_00561df0`, the 406-byte record's copier, so its moves are the
keeper spell map. The record's name goes to `+0x78`, its id byte `+0xee` to
`+0x166`, and the twenty-one-dword runs `+0x20`, `+0x74` and `+0x120` to the
definition at `+0x98`, `+0xec` and `+0x198`. The scalars:

| record | definition | | record | definition |
| --- | --- | --- | --- | --- |
| `+0xc8` | `+0x140` | | `+0xd0` | `+0x148` |
| `+0xcc` | `+0x144` | | `+0xd4` | `+0x14c` |
| `+0xd8` | `+0x150` (u16) | | `+0x114` | `+0x18c` |
| `+0xda` | `+0x152` (byte) | | `+0x118` | `+0x190` |
| `+0xdb` | `+0x153` (byte) | | `+0x11c` | `+0x194` (mana) |
| `+0xdc` | `+0x154` (or'd flags) | | `+0xe2` | `+0x15a` (u16) |
| `+0xee` | `+0x166` (byte id) | | `+0xe4`..`+0xec` | `+0x15c`..`+0x164` |
| `+0xef` | `+0x167` (byte) | | `+0xf0` | `+0x168` (byte) |
| `+0xf1` | `+0x169` (name, 0x20) | | `+0x111` | `+0x189` (u16) |
| `+0x113` | `+0x18b` (byte) | | `+0x174` | `+0x1ec` (name, 0x20) |
| `+0x194` | `+0x20c` (byte) | | `+0x195` | `+0x20d` (byte) |

`+0x11c` is the mana cost the port already reads. The record has two parallel
parameter groups, `+0xd0`/`+0xd4` and `+0x114`/`+0x118`, and `FUN_004ec8b0`
(passed the definition, and the changed-flag bits at the top of each 4-byte
group) copies them into the runtime spell at `+0x43`/`+0x47` and
`+0x4c`/`+0x50`. The second group is larger in every row (Thunderbolt
150/200, Inferno 100/125, Chicken 60/90, `Create Gold`'s second field
1000/2000), which reads like the same parameter at two tiers, but nothing in
the copies names either group, so both stay unnamed and unconsumed by the
port. The same routine scales `+0x144`, `+0x150` and `+0x189` by
`DAT_006dd618` (the level's `+0x1182` word, 4 in every shipped level) before
storing them, which is why those three are fractions rather than counts.

### Verified: a Keeper cast is gated by mana only

`CPlayer::CastSpell` (`0x4b2a40`) has no recharge or cooldown check. It asks the
session vtable `+0x10c` whether the spell is offered, copies the runtime
spell's `+0x58` cost, then calls `0x4b79f0` with that cost. `0x4b79f0` is just
a comparison: a zero cost is always affordable, otherwise it compares the cost
with the player's mana at `+0x82` and returns whether the bar can pay
(`cmp eax, [ecx+0x82]; setle`). Only after that does the cast subtract the cost
through `0x4b7c90`, which clamps `player+0x82` to `[0, player+0xfee]`. Nothing
in the function reads the session clock or a per-spell timer: the record's
`+0xdc` word is the flags word the definition copier ORs into `+0x154`, not a
recharge. What paces a Keeper is therefore the mana bar itself, filled by the
claimed mana supply and creatures and capped at `MAXIMUM_MANA_THRESHOLD`; the
port models exactly that and adds no cast delay.

## Recovered: how a creature steps toward a tile

The creature think function `FUN_0046dc00` keeps its own countdown at
`creature+0xf5`. Each call decrements it, and when it reaches zero the
function builds a candidate point from the **target's** position: it copies
the target coordinates, then subtracts a step along the target's facing word
at `target+0xf3` using `DAT_006b61e8` for x and `DAT_006b59e8` for y (4-byte
entries, 16.16 fixed point). The step is 0x2000, or 0x400 when the low nibble
of the mover's `+0x51c` is nonzero (`0x46e08f`..`0x46e09b`). It tests the
candidate with `FUN_004aa140(thing, &point)`, falls back to the target itself
when that is not walkable, commits through `FUN_004c70c0`, and on success
reloads `+0xf5` with **10** and writes the destination to `+0xe3`/`+0xe7`.

`FUN_004aa140` settles the unit: it shifts both coordinates right by 12
(`sar 12`) before comparing them with the map dimensions and indexing the
walkability grid (bit 0x8 of the cell). Positions are therefore 12.12, with
0x1000 units per tile, the same scale `0x446620` uses for camera paths. The
step is two tiles in the default state and a quarter tile in the other, but
because it is subtracted from the target it is a stand-off point, not a
per-tick velocity. What is still unknown is the rate the think function runs
at, so the port keeps its own `CREATURE_MOVE_COOLDOWN` scale and records the
exe's `10` rather than converting it into a speed.

The point commit `0x4c70c0(creature+0x123, creature, &point, flags)` copies
bit 1, bit 2 and bit 7 of `flags` into bits 17..19 of `creature+0x3e5`,
clears those three bits first, copies owner/heart/flag words into globals
`0x6d7a60`..`0x6d7a74`, and calls `0x4cbad0` with the creature position and
zero destination. `0x4cbad0` stores four arguments shifted left by 4 into
`entity+0x84`..`+0x90` (16.16 endpoints); `0x4cbbf0` and `0x4cbc20` shift the
pairs back right by 4. `0x4cbc50` jumps to `0x4cb600`, which reports
`0x10000` when `entity+0x10e` bit 6 or route total `entity+0xfa` is zero,
otherwise it computes `0x10000 - ((remaining << 16) / total)`.
`0x46da70` uses the squared scaled distance threshold `0x200` above.

## Recovered: fear, threat and the dread a creature feels

Three adjacent record fields now carry names, and the code that joins them is
decoded far enough to describe as a whole.

| record | definition | attribute id | name |
| --- | --- | --- | --- |
| `+0xF0C` | `+0x692` | 1 | health |
| `+0xF10` | `+0x696` | 2 | **fear** |
| `+0xF12` | `+0x698` | 3 | threat |

`+0xF10` is **fear**, the threshold a creature's accumulated dread has to pass
before it panics. The column is unique in the record: the triple (Imp 5, Bile
Demon 300, Skeleton 30000) occurs at exactly one even offset of the 5449-byte
record, 5 and 30000 are that column's minimum and maximum over all 44 rows,
and the two skeletons are the only rows at the maximum. The editor manual
names exactly these three attributes together — "its Fear which determines how
easily it is frighted, its Threat which is how scary other creatures find it,
and its Health" — and thirty-five of the remaining forty-two rows sit within
one of 5/2 of their row's threat, which is why the column looked derived from
it. The skeletons are the cases a designer would override, and 30000 makes
them unpanicable by any shipped threat.

All three level-scale through `DAT_006cf048`, a runtime-built structure whose
bytes are not in the file (`0x6cf048` is set to `0x6dd5d8` from code). The
cells themselves come from `GlobalVariables.kwd` id 65: row 1 health, row 2
fear, row 3 threat, written by `0x5006dd`'s loader. The shipped fear and threat
ladders are identical, 125, 150, 175, 200, 225, 250, 300, 400 and 500 % at
levels 2..10; the port reads them as `LevelCurves::fear_percent` and
`threat_percent`. The fear check reads the table at `+0xf3`, the health path
`+0xe1`, and the threat broadcast `+0x105`, one `short` per level.

`FUN_0045d8f0` is the broadcast. It takes the creature's own threat scaled to
its level, divides it by the number of occupied slots among `creature+0x4f5`
and the sixteen words at `+0x4f7`..`+0x515`, and adds that share to the
`+0x517` of every listed thing whose id resolves, whose class word at
`+0x12` is zero, and whose `FUN_00449e70` line-of-sight call accepts. It runs
inside every creature update; the roll and early skips are below.

The sixteen words are two **eight-slot lists of 16-bit thing ids**, and
`+0x4f5` is a scratch id, not a count. `0x459d10(this, id, which)` appends:
selector 0 fills the first zero slot of the list at `+0x4f7`, any other
selector the list at `+0x507`, and a full list returns 0 without storing. On a
store it calls `0x459c10`, which raises bit `0x40` of `+0x3e9` while the first
list still has an empty slot (after checking the creature is not dead, not
flagged `0x200000`, not kind `0x4c`, and not in several other states) and
clears it when the list is full. `0x45d850` is the unlink; `0x45b820` clears
the id from whichever of the opponent's two lists holds it, so the pair is
reciprocal but not tied to a particular list. The ids index the global thing
table at `0x6d95c8`, the same table the AI uses.

The lists are read by the attack-coordination pass at `0x480772..0x4807d8`:
for slot 0 through 7 it takes the first non-zero id from `+0x4f7`, otherwise
from `+0x507`, resolves it through `0x6d95c8`, reads the resulting thing's
`+0x28` side and then counts the attack on that thing (`+0x14a`/`+0x146`, and
a per-side word at `+0x19e`). So the ring records who is fighting whom; it is
not the candidate scorer.

The target search is a family, not one routine. The seeker at `0x45c9ee`
reads the creature definition's `+0x67e` byte and dispatches through the five
dwords at `0x45d570`. In the shipped image those are, for index 0 through 4,
`0x45ca42`, `0x45ca1e`, `0x45c9fa`, `0x45ca30` and `0x45ca0c`, which call
`0x45b180`, `0x45ab90`, `0x45a4b0`, `0x45ae60` and `0x45a880` with the
creature in `ecx` and a running score budget on the stack. So the Imp's zero
takes `0x45b180`, category 1 takes `0x45ab90`, category 2 takes `0x45a4b0`,
category 3 takes `0x45ae60` and category 4 takes `0x45a880` — not the source
order the routines sit in. Only the zero handler tests the returned `0xea60`
sentinel, and it makes the whole seeker return 1 (`0x45ca4f`); the other four
fall to the shared tail at `0x45ca88`, which substitutes the seeker's own
ring fallback when the finder returns 0.

All five share a skeleton. The seeker's side is the thing its own
`+0x452`/`+0x454` pair names while `TurncoatTimer` runs, and its owner pointer
at `+0x2a` otherwise. That owner is a player record, and the word at
`+0x1001` on it is a pointer to the level's player list: `0x4b8730` passes the
list into the record's reset `0x4af170`, which stores it there (`0x4af2c3`),
and the record's cleanup clears it again (`0x4af892`). The list object itself is
the game object's `+0x7a` (`0x4ffc4c`, `0x512c10`).

So the scan covers every player, not just the seeker's owner. The first id is
the u16 at `list+0x0`; each player's `+0x3a` is the next step of that walk and
`+0x38` the back link, both resolved through the thing table at `0x6d95c8`,
and the number of registrations sits at `list+0x10`. `list+0xe` is the other
end of the same `+0x38`/`+0x3a` chain: the constructor threads all seven
records through it in record order (`0x4b81e4`), registration `0x4b8730`
instead pushes a record at the `+0x0` end (its `+0x3a` gets the old head and
the old head's `+0x38` gets the record, `0x4b87ba`), and the reset `0x4b84f0`
empties the chain, zeroes both words and re-threads all seven from `+0xe`.
Both the scan (this finder from `+0x0`, the number search `0x4b8610` from
`+0xe`) and `0x4b8800`'s totals follow `+0x3a`; `list+0x10` is not consulted.
Within a
player, `+0x6` is the head of one of eight owned-thing lists and each thing's
`+0x10` is the next entry
(`+0xe` the previous). The eight heads are the u16 words at `+0x6`..`+0x15`
and their counts the dwords at `+0x16`..`+0x35`, selected by the thing's
`+0x12` index — the player dump prints exactly those two blocks as
`ThingsOwnedList` and `TotalNumberOfOwnedThings`. `0x4ab7a0` attaches a thing
(link, count, and for index 0 the per-type record from `0x4b1560`),
`0x4ab8b0` detaches it, and `0x4ab630` sets the index to 9 for a thing that no
longer has an owner. The finders read only `+0x6`, index 0, which attach
maintains as the creature list — it is the index whose distinct types the
player's `+0xffc` byte, `NumberOfCreatureTypes` in the dump, counts. A
candidate is therefore any player's creature in the level, and the alliance
test below is what keeps the seeker from picking its own side.

That table's allocator (`0x4fc2c0`) hands out ids 1 through `0xfff` and wraps,
so a thing id is twelve bits and `0xea60` is only ever the no-target sentinel.

A candidate is dropped when

- `0x4b58c0(side, candidate side)` answers 0. It returns 0 without asking the
  alliance table when the candidate's side word equals the side's own `+4`
  id, and otherwise answers `ally[side + 0x1ae + candidate player] == 0`, so
  its 1 means the pair is at war. The byte is an alliance flag, not a war
  flag: the toggle at `0x50d22e` writes 1 to both directions for one state
  and `0x50d25d` writes 0 to both for the other, and the sibling `0x4b5900`
  returns the byte itself;
- its `+0x496` (`SneakingAs`) equals the side's `+4` id, so a thing disguised
  as that player is no target;
- bit `0x40` of its `+0x3e9` is clear — the empty-ring flag `0x459c10`
  maintains, so only a thing with a free attacker slot is a candidate at all;
- its squared 12.12 distance (x and y, each `(d*d)>>12`, summed) fails the
  thresholds below.

Four of the five then score it. The squared distance is first scaled by the
candidate definition's `+0x760` word as a percentage (at level 1 alone; above
it by the `+0x2a3` level cell at `0x6cf048` as well, two truncating divides by
100) when bit `0x1000` of the candidate's `+0x3e5` is set, then cut to seven
eighths when the seeker definition's `+0x686` has bit `0x100` and the
candidate's `+0x686` has bit 7 (bit 8 when the seeker's bit is clear). On top
of that each variant adds a range-sized penalty, `range` being definition
`+0x77b` squared and shifted into 12.12, and the counts taken from the
candidate's own sixteen ring words at `+0x4f7`/`+0x507`:

| `+0x67e` | finder | penalty added to the squared distance |
| --- | --- | --- |
| 0 | `0x45b180` | none |
| 1 | `0x45ab90` | `+range` unless the candidate's own `+0x67e` is 4 |
| 2 | `0x45a4b0` | none |
| 3 | `0x45ae60` | `+range*n` for its `n` category-1/2 opponents, else `+range*(n+8)` for its `n` category-4 opponents, else `+range*17` |
| 4 | `0x45a880` | `+range*n` for its `n` category-1/2 opponents, else `+range*9` |

The two counting helpers are `0x45a7a0` (ring entries whose definition
`+0x67e` is 1 or 2) and `0x45a810` (entries whose `+0x67e` is 4), so the
category byte orders who prefers a target already under attack by whom. A
candidate must then beat the caller's score budget and pass

- the `0x449e70` line-of-sight call between the two positions, with the score
  under `range` — or under `0x1000`, one square tile, when the seeker's
  `TypeId` (`+0x36e`) equals the global Imp type at `0x694de4`;
- or, on the second threshold, the score under `+0x77f` squared with
  `0x45a360(seeker, candidate position, range)` answering that a path of at
  most that length exists (`0x4c6f70` builds it and the length is compared
  against the radius).

The lowest score wins and the finder returns that id, or 0.

`0x45b180` (category 0) splits in two. It first measures the seeker against
its owner's `+0xb43` position: a squared tile distance under 13 tiles² (about
3.6 tiles) sets a near flag. A candidate whose `TypeId` is the global Imp
type at `0x694de4`, or a seeker that is near its owner, takes the scoring
path above. Otherwise the candidate must be owned by the player `0x6dd5d4`
names, and the finder claims ground instead of attacking.

The two globals are filled once when a level starts (`0x5079d9`, `0x5079ec`)
from the first two player records' id words — `[players+0x4]` into `0x6dd5d4`,
`[players+0x1029+0x4]` into `0x6dd5d0` — so they are the ids of player 1 and
player 2.

The claim path is:

1. If the candidate already targets something (`+0x4f5` nonzero) it has to be
   this seeker; otherwise the candidate is skipped. The seeker then writes the
   candidate id into its own `+0x4f5` and calls `0x45fe30`.
2. `0x45fe30(seeker)` answers 0 for a seeker owned by either of those two
   players, and for a `+0x4f5` that is not a live thing with `+0x12` zero. It
   then walks the owner player's room list — head at `player+0x36`, linked
   through `room+0x8` — and asks whether the candidate's tile lies inside a
   room whose kind byte `+0x18` is 9, the Guard Post. The test is the room's
   `+0x49`/`+0x4b` (left/right) and `+0x4d`/`+0x4f` (top/bottom) rectangle
   widened by the small byte at `0x6dd9fc & 0xff`, and the first such room
   containing the point answers 1.
3. With that answer, the finder scores the ground: `0x4ef960(owner, position,
   0x5000)` sums the level-scaled weight of the owner's own things inside a
   five-tile radius of the candidate, once for the candidate's owner and once
   for the seeker's. If three quarters of the seeker owner's score already
   beats the candidate owner's, the claim is abandoned; otherwise
   `0x470a90(seeker+0x24d, position, (enemy - own*3/4)*3/2)` records the claim
   strength and `0x4604b0(seeker+0x24d)` picks the tile (its random draws come
   from the LCG at `world+0x15a0`, multiply `0x19660d` then add `0x3c6ef35f`).
4. When either of those two answers nonzero the finder takes the previous
   `+0x4f5` target out of the seeker's ring: through `0x45d850`, which removes
   both directions, when the `+0x51c & 0xf` nibble is below 2 or is 3, and on
   the `0x4604b0` arm also by clearing the seeker's id from that target's own
   `+0x4f7`/`+0x507` slots in place. It then clears `+0x4f5`, calls `0x487400`
   when bit 2 of `+0x3e5` is set and `+0x3f8` is nonzero, clears bit `0x80` of
   `+0x231`, sets bit 0 of `+0x232` when the seeker's owner is not `0x6dd5d4`
   and clears it when it is, and returns `0xea60`, which makes the whole
   seeker report success.

So an imp whose owner is neither player 1 nor player 2 takes a player-1
creature standing inside one of its owner's Guard Posts as the mark for a
claim, and only when the ground there is mostly that creature's side: the
claim strength is the surplus, three halves of it. The seeker never attacks
in this branch, and it is the only path in the family that reports success
upward.

Still unread: which things the other seven owned-thing indices hold (only
index 0 is scanned here, and rooms reach this code through `player+0x36`
instead). The port now ranks rival-side candidates with the recovered scorer
and implements the category-0 claim branch for human-Keeper creatures: an
eligible Imp marks a Good creature in one of its side's Guard Posts, records
the ground-score surplus and strength (kept on
`Creature::claim_target`/`claim_tile`/`claim_strength`), and skips attacking.
Rival creatures bypass the branch. The hero-facing pick and hero melee pick
stay proximity/first-eligible so the campaign harness keeps its pinned
outcomes. Claim containment uses the Guard Post's tile bounding box widened
by shipped variable 35 = 5, and records the candidate's tile rather than the
random tile from `0x4604b0`.

The port keeps both eight-slot lists and the scratch target per thing in
`World::combat_links`, keyed by thing kind and id. It stores both directions
of a pair, uses the selector when appending, and removes an id from either of
the actor's lists on unlink. Dead, departed, sacrificed and turncoated
things are cleared from every ring and scratch slot. The `+0x51c` nibble
switch and the `0x4604b0` selection logic remain open. The accepted
tail is modelled by `Creature::accept_target_block` and
`Hero::accept_target_block`: movement mode 1, the `0xdc` sound stand-in,
and the actor's own tile and tick in `+0x51d`/`+0x51f`/`+0x521` for
species other than Imp.

The port fills the ring only when a creature engages or claims, then follows
the recovered scan order: a live linked enemy still within aggro is
preferred over a fresh pick, for both heroes and rival Keeper creatures. The
ring's full population rule is still port policy. The ring is not saved,
like a cast in flight, so a load starts a fresh engagement.

`FUN_0045d8f0` is the per-update roll and broadcast, called from the
creature tick at `0x481fad` before the inline flee check. It returns early
when `FUN_00487360` answers yes (`creature+0x25d` is `0xce`, `0xfc`, `0xfd`
or `0xfe`) or when `ChickenTimer` at `+0x44a` is nonzero. Otherwise it rolls
the accumulated `+0x517` into the sample `+0x519`, clears `+0x517`, and
broadcasts:

```c
distance = max(|x - tile.x|, |y - tile.y|);   /* tile from FUN_004bbfd0(this+0x2a) */
if (distance > 10) distance = 10;
dread_519 = (dread_517 * distance) / 10;      /* signed truncate */
dread_517 = 0;
```

`distance` is measured to the owner player record's position words at
`+0xb43`/`+0xb45`, which `0x4bbfd0` returns and `0x4bbfe0` writes. The
game-level tick at `0x500580` (and room path `0x4d0ddb`) scans each player's
rooms for a Dungeon Heart room (kind 5) holding object species `0xd` and
records that object's tile, so `+0xb43` is the player's heart tile. Good,
Neutral and wild sides have no Keeper heart room, so no writer runs for them
and the zero-initialised pair stays `(0, 0)`. `+0x2a` is the owner pointer
kept beside the owner id at `+0x28` (`0x4ab7a0` fills both from a 16-bit id,
`0x4ab8b0` clears both), the same field the cell map's high nibble comes
from.

The separate `0x45b970` is only the signed share-adder primitive used by
the shared area walk (`0x4a9e20`, including the boulder shove and the zero
Tremor/Inferno first pass): it adds its share argument to `+0x517` modulo
65536 and stores its source id in `+0x526` when the signed share exceeds the
occupant's `+0x528` threshold. No shipped writer raises `+0x528` above its
zeroed value. The broadcast `0x45d8f0` does the same wrapping add and source
update inline for every accepted ring occupant after computing the level-
scaled threat over the occupied slots.

## Recovered: the seven player records

The pointer a thing keeps at `+0x2a` - the one both the cell map's high nibble
and this distance go through - is one of seven fixed player records, not a
creature. They live in one heap block: the player list's constructor `0x4b80f0`
allocates `0x7123` bytes (seven records of `0x1029` plus a four-byte header),
writes the count 7 in that header, and runs the array constructor `0x6279f0`
over the records at block+`0x4` with the element constructor `0x4aef80`. The
list keeps the record base at `+0xa`, zeroes both of its head words (`+0x0`
and `+0xe`), and writes each record's 1-based index at `+0x1000` (`0x4b8192`).

The list object itself is the game object's `+0x7a` (`0x507812`, `0x4ffc4c`),
and its constructor takes the game as its argument, storing it at `+0x6` and in
the global `0x6cfee4` that the dumps and the AI read the game back through. So
`game+0x84` is the record base (`list+0xa`), which is where the level-start
code takes `[game+0x84]+0x4` and `[game+0x84]+0x102d` from. The list's fields:

| offset | contents | evidence |
| --- | --- | --- |
| `+0x0` | player thing id (u16) the target finders start from, where registration pushes a record; the constructor and the reset zero it | `0x4b817d`, `0x4b87ba`, `0x4b8511`, `0x45b28d` |
| `+0x6` | the game object | `0x4b8175` |
| `+0xa` | player record base (seven `0x1029` elements) | `0x4b8155`, `0x4b818a` |
| `+0xe` | the chain's other end, where the constructor and the reset thread the seven records in order and where the number search `0x4b8610` starts | `0x4b8182`, `0x4b81e4`, `0x4b8617` |
| `+0x10` | number of registrations through `0x4b8730`; the reset does not rewrite it | `0x4b87df` |

`0x4b8730` registers one player: it hands the list to the record's reset
`0x4af170` (which stores it at `player+0x1001`), unlinks the record if it was
already in the list, and pushes it onto the `+0x0` end. `0x4b8610(list,
number, &id)` starts from `+0xe` and walks the `+0x3a` links, comparing each
player's `+0x1000` number, then registers the match and reports its id;
`0x4b84f0` is the reset: it unlinks the chain to empty, zeroes both words,
numbers the seven records and threads all seven from `+0xe` in record order
without touching the `+0x10` count, and `0x4b8680` is the unlink, which only
splices the record's `+0x38`/`+0x3a` pair.

The base constructor `0x4fc2c0` is also where every thing id comes from: it
scans the ids 1 through `0xfff`, wraps, and gives up after `0x1000` tries,
storing the object at `0x6d95c8 + 4*id` beside a validity byte at
`0x6d85c8 + id` (`0x4fc31d`..`0x4fc367`). A thing id is therefore twelve
bits, and the two values outside that range that the code tests - 0 and the
`0xea60` "no target" answer - are not ids at all.

The element constructor is `0x4aef80`. It chains to `0x4fc2c0`, the base every
thing uses, which is why a player has an id in the table at `0x6d95c8` and can
be handed to `0x4bbfd0` and `0x4ab7a0` like a thing. Its own vtable is
`0x65e91c` (`0x4af048`, again at `0x4af0f0`).

The record's alliance table is the byte array at `+0x1ae`, one entry per
1-based player number, indexed by both records in the pair. The toggle at
`0x50d22e`/`0x50d25d` writes 1 to both directions for one state and 0 to both
for the other.

The player dump `0x4b3990` prints these records and names the fields itself:
`Player: TagId %d [Number %d]`, then `ThingsOwnedList:`, `RoomList`,
`PlayerManagerNode`, `OwnedArea`, `TorturedCreatureTypeList`, `Money`,
`CurrentMana`, `ManaIncreaseRate`, `NumberOfManufacturingCreatures`,
`NumberOfResearchingCreatures`, the tick words, `CanPopImps`,
`ImpGenerateTick`, `ThingInHand`, `KilledByPlayerId`, `CreaturePossessed`,
`CallToArmsOn`, `CallToArmsTag` and `CallToArmsPosition`. The format strings
sit at `0x692048`..`0x692360` in `.data`.

Fields pinned so far, by offset from the record base:

| offset | contents | evidence |
| --- | --- | --- |
| `+0x0` | vtable `0x65e91c` | `0x4af048` |
| `+0x4` | `TagId`: the player's own thing id word | `0x4b399f` |
| `+0x6`..`+0x15` | `ThingsOwnedList`: eight u16 head ids, one owned-thing list per class; the class is the thing's `+0x12`, and index 0 is the creature list | `0x4b39c9`..`0x4b39ed`, `0x4ab7cc`, `0x4ab7fd` |
| `+0x16`..`+0x35` | `TotalNumberOfOwnedThings`: eight dwords, the per-class length of those lists | `0x4b3ad5`..`0x4b3aee`, `0x4ab805` |
| `+0x8`..`+0x12` | base thing layout: presence in `0x6d85c8`, list links at `+0x8`/`+0xa`/`+0xc`/`+0xe`/`+0x10`, list index `+0x12` | `0x4fc2c0`, `0x4ab7a0` |
| `+0x28`/`+0x2a` | owner id and owner pointer, inherited from the base | `0x4ab7a0`, `0x4ab8b0` |
| `+0x2d`/`+0x2e` | the record's own tile as byte coordinates, scaled by `0x1000` and biased by the view offset at `[view]` | `0x4bc0c8`..`0x4bc0e2` |
| `+0x36` | `RoomList`: head id of the player's rooms, each room's `+0x8` is the next | `0x4b3b09`, `0x45fe8e` |
| `+0x38`/`+0x3a` | `PlayerManagerNode` pair: previous and next player in the player list; `0x4b8730` splices a record in through them | `0x4b3b29`, `0x4b87a9`..`0x4b87d5` |
| `+0x3c`/`+0x40`/`+0x44`/`+0x48` | `OwnedArea` tile rectangle, which `0x4b1210` rebuilds from the position pair | `0x4b3b4b`, `0x4aefcd`..`0x4aefd6` |
| `+0x4c` | `TorturedCreatureTypeList` | `0x4b3b64` |
| `+0x76` | flags dword, the base of the four sub-objects below | `0x4aefad` |
| `+0x7e` | `Money` | `0x4b3b7a` |
| `+0x82` | `CurrentMana` | `0x4b3b93` |
| `+0x86` | `ManaIncreaseRate` (the difficulty factor at `0x74aa3a`) | `0x4b3bac` |
| `+0x8a`/`+0x8e` | manufacturing and researching creature counts | `0x4b3bc5`, `0x4b3bde` |
| `+0x92` | `LastScanTick` | `0x4b3bf7` |
| `+0x1a3`, `+0x9ab`, `+0xae1`, `+0x100d` | four constructed sub-objects, all with the same `0x12`/`0x2c` arguments | `0x4af019`, `0x4af02e`, `0x4af09a`, `0x4af0aa` |
| `+0xb29`/`+0xb2d`/`+0xb31` | zeroed dwords, the ctor's `+0xab3` from the `+0x76` base | `0x4af002`..`0x4af00e` |
| `+0xb43`/`+0xb45` | the record's position words, returned by `0x4bbfd0` | `0x4bbfd0`, `0x4bbfe0` |
| `+0x1000` | 1-based player number, 0 for none | `0x4b8192` |
| `+0x1001` | pointer to the level's player list (game object `+0x7a`), written by the reset from the list it is registered in, zeroed by the ctor; the target finders read its `+0x0` head | `0x4af2c3`, `0x45b28d`, `0x4b8730` |
| `+0xffc` | `NumberOfCreatureTypes`: distinct creature types owned, kept by `0x4ab7a0`/`0x4ab8b0` | `0x4ab852`, `0x4b437c` |
| `+0xffd` | owned-room count (byte): the player constructor zeroes it, `Room::SetOwner` decrements it for the room's old owner and increments it for the new one, and the room-transfer path at `0x4bbc40` adds the count `0x4e1910` returns, subtracting the old figure from `0x60` at `0x4bbd0c` to bound how many rooms a move may take | `0x4af2c9`, `0x4da7ad`, `0x4da828`, `0x4bbc6c`, `0x4bbd36` |

`+0x36` being `RoomList` is what makes `0x45fe30`'s walk a room walk: the
finder resolves that head through the thing table, and each room's
`PlayerRoomListNode` at `+0x8` is the next room of the same player.

What the four sub-objects hold, the fields the reset method near `0x4af2xx`
writes (`+0xa1`..`+0xa9`, the `0xec2`/`0xec6` name buffer, `+0xf06`, the
`+0xffa`..`+0xfff` bytes), and the pair at `+0x1005`/`+0x1009` are not read
yet. Nothing in this list changes the port's cell-map model: the owner nibble
is still that 1-based number. The port now uses its heart tiles for the
dread decay's owner position, with Good, Neutral and wild sides falling back
to `(0, 0)`.

`FUN_0045df40` is the check:

```c
if (thing->flags_3e5 & 0x8000) return 0;
if (panic_51b > 5) panic_51b = 0;
if (panic_51b > 3) panic_51b = 3;
if (definition->flags_686 & 0x40000) { panic_51b = 0; return 0; }
if (clock() != creature->stamp_3d6) { panic_51b = 0; return 0; }
fear = definition->fear;                              /* level 1 */
fear = levels->pct[level] * definition->fear / 100;   /* other levels */
if (dread_519 > fear) panic_51b++;
else                  panic_51b = 0;
if (definition->byte_67e == 0 && FUN_0045ded0(creature)) panic_51b = 3;
return panic_51b >= 3;
```

`FUN_0045ded0` scans only the two eight-word lists at `+0x4f7` and `+0x507`
(not the scratch slot at `+0x4f5`) and returns 1 when a listed id's thing-
table presence byte is nonzero and its `+0x36e` type differs from the global
Imp type at `0x694de4`; there is no side, distance or line-of-sight test, and
the helper does not check class. So an Imp with any live non-Imp in either
list is frightened outright rather than by accumulated threat. The `+0x67e`
gate keeps species
that skip the group check on the dread-versus-fear comparison alone: the byte
is `Creatures.kwd` record `+0xF03` (the definition filler `0x55f765` copies
`+0xF02` and `0x55f783` copies `+0xF03` into settings `+0x12f2`/`+0x12f3`, and
`0x48b214` lands the latter at definition `+0x67e`). Among the forty-four
shipped rows **only the Imp carries zero**, so the Imp is the one creature
frightened outright by any non-Imp in its ring lists; every hero and every
other Keeper creature carries 1, 2, 3 or 4. The attribute word `+0xF02` tops
out at `0x0402`, so the `0x40000` immunity bit is set in no shipped row.

The check does not run every tick. After the early flag tests the function
compares the game clock (`0x50b3c0`) with `creature+0x3d6` and jumps to the
reset-and-return-false tail unless the two are exactly equal
(`0x45df98`..`0x45dfa6`). The thing update `0x475c70` is what restamps that
word: when bit `0x800` of the thing's `+0x3e9` is set it clears the bit and
writes `0x475cb3`'s `now + [0x6dd618] * [0x6dda1c]`, so the stamp arms one
check and the cleared bit prevents another stamp until something sets it
again. `0x6dd618` is setting slot 19, the level cadence word every shipped
level loads as 4 at `0x5123d8`; `0x6dda1c` is fed by file record 203, whose
only shipped content is 120. Their product is therefore 480 clock units. The
clock is the one `FUN_004d10a0` schedules portal walks in, which the code
above establishes as engine turns, so the period is 480 engine turns: 120
seconds at four turns a second. The port converts at three ticks an engine
turn and samples every 1440 ticks. A per-tick comparison would panic far too
often.

**Port status.** FreeDKII runs the recovered broadcast and panic check.
`World::dread` keeps each thing's `+0x517` accumulator, `+0x519` sample and
`+0x526` source, transient like the combat ring. Every tick
`run_dread_broadcast` skips trap/chicken stand-ins, rolls the owner-heart
distance decay, divides level-scaled threat by the 17-slot occupancy and
adds shares with wraparound to class-0 ring targets that pass
`line_is_clear`, recording a positive-share source. `run_dread` samples
every 1440 port ticks and applies the clamps, comparison, group-fear list
check and immunity early return above. The `+0x528` threshold is modelled
as its shipped zero value. `World::run_dread_source_flee` runs right after
`run_dread` on every sample and implements the creature and hero branches
of the source-based flee below. Panic 3 still uses the port's heart/gate
flight branch. The port samples globally on the cadence instead of only
from the three brain-state callers, stands in with the four trap-message ids
plus a legacy saved `fear` countdown for the trap-message skip, and uses the
new creature/hero `chicken_timer` alongside `HeroKind::Chicken` for the
ChickenTimer skip. Turned sides use `creature_side`/`Hero::effective_side`
for targeting and dread ownership. Tile Bresenham `line_is_clear` stands in
for `0x449e70`. Human/rival owner
positions come from their heart tiles; Good, Neutral and wild sides use
the record's zero-initialised `(0, 0)` fallback. Heroes are broadcast
sources and class-0 targets too, with `GOOD_PLAYER` as their side; their
source flee posts message 1 and then message 6 with outer `0xda` into the
hero brain, mirrors the point in `World::hero_flee_points`, and posts the
saved outer id on arrival. A live
boulder or live trap source is resolved to its tile; `DreadSource::Trap`
names the trap by tile and kind. The possessed-object/trap tail
(`0x482343`) is ported for the Fear trap branch and the live TurncoatTimer
and ChickenTimer fields: a possessed creature whose sample exceeds its
threshold and whose source is a live Fear trap (shot 25) or whose
`turncoat_timer`/`chicken_timer` is nonzero releases possession, the effect
of type `0x15` clearing the owner's possession bit, and logs sound cue
`0x317`. The `0x3da` marker, the never-set fearless bit and the render
animation byte `+0xf1` remain unmodelled. The recovered sub-tile arithmetic
lives in
`motion.rs`: `0x4C70C0`'s `+0x3e5` bits, `0x4CBAD0`'s 16.16 endpoints,
`0x4CB600`'s progress formula and `0x46DA70`'s `0x200` arrival threshold.
`motion::MotionRoute` adds the BFS waypoint route, 12.12 position, 16.16
remaining length, progress and per-tick `advance`, and
`velocity_for_move_cooldown` spreads a tile over the cooldown. Kind-2
world movement caches one `MotionRoute` per actor in `World::kind2_motion`
and advances the 12.12 sub-tile position every tick, syncing route
endpoints, facing and counters into `MessageBrain`; arrival still posts
the outer id and clears the route, while the message-6 body keeps the
recovered threshold, stop bit and outer post on arrival. Hero target
selection uses `hero_pick_target`: hostile-side creatures and rival or
human hearts are scored with `target_score`, creatures need a free ring
slot and either LOS under range or a reachable path (hearts always pass),
the lowest score wins with earlier candidates on ties, and a live linked
creature within Manhattan 6 is preferred before dig/door fallback.

**The source flee (`0x481FB2`..`0x482331`).** In the creature update, after
`0x45DF40` has raised panic, a branch tests whether the sampled `+0x519`
exceeds the level-scaled fear. A possessed creature jumps to the
`0x482343` tail instead of fleeing; otherwise it returns early for a
dead one, the `0x40000` immunity flag, a clock mismatch, `0xfc` at
`+0x25d`, a full combat ring, or message 6 already carrying `0xda` as its
saved outer. Past those tests it raises event 12 and increments the
`creatures_afraid` script counter when the creature was not already
panicking. The active state kind through `0x472F30` is then checked: kind
`0x16` leaves the `+0x526` source untouched. Every other path consumes
the source. A source whose class byte `+0x12` is zero (every creature and
hero source, including the broadcast class) is cleared without fleeing.
The shipped non-zero source is a rolling boulder, located by its id; a
missing or dead boulder, or one at squared tile distance 25 or more, also
just clears the source. For a nearby boulder the signed axis deltas are
fixed away from it (a zero axis draws the LCG for a `+1`/`-1` sign), then
up to five LCG attempts choose an in-map, line-of-sight-clear point using
`draw % abs(delta*4)` on each offset. A point that passes message 1 and
the walkability check `0x4AA140` is posted as point message 6 (`0x46E650`
with flag 0), which sets the saved outer to the prior state; source flee
sets that outer to `0xDA` and records the target in the brain's point
fields. The motion component then drives the creature to the point; on
arrival `0x46DA70` posts `brain+0xdf` (here `0xDA`), writes 1 back to it
and clears the point.

The bit `0x40000` in `definition+0x686` is bit 2 of the attribute word at
record `+0xF02`, and no shipped creature sets it: the whole table only uses
bits 0, 1, 8, 9 and 10 of that word, so no shipped creature is born fearless.
A creature at panic 3 is what the rest of the code treats as scared; the
counter is clamped to 3 above 3 before each increment, so it can reach 4,
and is reset to 0 above 5.

The sibling column `+0xF0E` (record, `definition+0x694`) is **health per
chicken**. `0x55f227`..`0x55f234` copies it into settings `+0x12fe` behind
flag `+0x130`, and `0x48a251`..`0x48a258` copies that into the definition.
Four eating paths then heal by the word, each capped by the missing health and
next to a hunger subtraction through `0x4729d0`: `0x4518c1`, `0x451ad7`,
`0x454764` and `0x5086c4`, all handing it to `FUN_004a98b0(amount, tile, 0)`.
The Prima guide prints the column under that name — "How much Health the
creature gains from each chicken it consumes" — and its two-significant-figure
values are this word divided by ten: Bile Demon 20/200, Knight 50/500, Dark
Angel 38/375, Troll 8/83, Rogue 21/206, Warlock 13/125. The five `-` rows are
the record's named zeros (Imp, Skeleton, Vampire, Horned Reaper, Stone Knight),
and the Firefly prints 0 because it eats but gains nothing. No other even
offset of the 5449-byte record reproduces the 31 published values.

The next column, `+0xF0A`, is the **manufacturing rate**. `0x55f49e`..
`0x55f4ab` copies it into settings `+0x12fa` behind flag `+0x128`, and
`0x48b648`..`0x48b667` divides it by `game+0x40` (the level cadence, 4 in
every shipped level) and writes the quotient to definition `+0x6bd`, raising a
nonzero source that divides to zero to 1 — the same path and divisor as the
research skill `+0xF08` -> `+0x6bb`. The workshop tick `0x475e50` reads
`definition+0x6bd`, multiplies it by level row **18** (`game+0x213+2*level`,
125 % at level 2 up to 700 % at level 10 — the same cells research reads from
row 17) and hands it to `FUN_004b9560`, which adds it to the room's point word
at `+0x217` once every `game+0x40` ticks (`0x4b9594` divides the tick counter
by `DAT_006dd618`). Eight records are nonzero: Bile Demon 50, Troll 60, Giant
150, Fairy 20, Guard 30, Stone Knight 70, Unique Troll 120 and Unique Bile
Demon 150; the other 36 are zero. The Prima guide's `MPs/sec` column lists
exactly five of those kinds (Bile Demon 5, Troll 6, Giant 15, Guard 3, Fairy
2), each the stored word divided by ten, which identifies the row even though
the executable divides by the cadence rather than by ten.

The record word beside it, `+0xF06`, is the creature's **training rate**.
`0x55f476` loads it, `0x55f47d` raises the settings flag at `+0x120`, and
`0x55f483` stores it in settings `+0x12f6`; the same copier
(`0x48b5d8`..`0x48b603`) divides it by `game+0x40`, raises a nonzero source
that divides to zero to 1, and writes `definition+0x6b9`. That word has only
two readers, both in `0x475f90`, and the routine is the training tick: it
returns at once once the creature's level (`thing+0x402`) reaches the byte
`DAT_006dd984`, which is global variable **126**'s target (the setter
`0x510ef3` is entry 126 of the per-id setter table at `0x51146c`), and
variable 126 is `TRAINING_ROOM_MAX_EXPERIENCE_LEVEL`, shipped as **4**. A
second gate follows: it compares `-ds:0x6dd9a5` with `[creature+0x2a]+0x7e` and,
when that field is smaller, posts message `0x31` carrying `creature+0x28`
through `0x4ba8e0([action+0xc]+0x2de4, ..)` and returns 0. The handler beside it in
the action table, `0x475ef0`, runs the same check before walking the creature
to the tile, so this is the shared "may this creature work?" test.

Past both gates the routine scales `+0x6b9` by row **16** of the level grid
(`game+0x1ef+2*level`) and hands the result to `0x457650`, the capped grant
that stops one award from overrunning the level's threshold. That call sits at
`0x476023`, ahead of the `[action+0xb3]`/`[action+0xb4]` counters at
`0x476028`..`0x47609d`, so the counters pace only the presentation - the tile
lookup through the second object's vtable slot `+0x1d4` (`[action+0xc]`), the
`0x4b0f10` membership test, and a `0x5041f0` call every fourth beat - and the
award itself lands on every call that clears the gates. The library tick is shaped differently:
`0x475ce0` has neither gate, scales `+0x6bb` by row 17 and calls `0x4b9080`
every time. So the three room ticks do not share a shape, and the cadence word
`0x6dd618` that paces the training counters is not what paces its award.

That pair is a shared preamble, not a training rule: `0x456fb0` and
`0x457080` open with the same two comparisons (the level against `0x6dd984`,
then `-ds:0x6dd9a5` against `[creature+0x2a]+0x7e`) before their own work, and
all three handlers treat a failure as "this creature may not use the room".
`0x6dd9a5` is a plain 16-bit global whose only writer is the one-instruction
setter at `0x511010` (next to `0x511003`/`0x51101e`, which store bytes at
`0x6dd9a4`/`0x6dd9a7`); the variable id behind it is not resolved, and neither
global has a file default at all, because both sit past `.data`'s raw size
(`0x41200` bytes at file `0x27ca00` for a `0x1179d6`-byte virtual section), so
their shipped values appear only when the variable loader runs.

FreeDKII reads that variable at load and caps its training room there rather
than at a fixed 4, so a level that overrides 126 moves the cap. No shipped
`Variables.kld` carries a 126 record, and none carries a 179 one either, so
the retail game always caps at 4 and pays 8 a tick.

Row 16 is the one row every level shares:
the shipped id-65 cells carry 100 at levels 2..10 for it, so training is
level-independent and the guide prints a single figure per creature.

The Prima guide's `EPs/sec (Train)` column is this record word divided by ten.
All 24 rows it prints as 2, 3 or 4 match exactly (Imp 30, Goblin 40, Troll 30,
Dwarf 40, Skeleton 40, Firefly 40, Salamander 40, Knight 20, Guard 30, Warlock
30, Wizard 30, Monk 30, Fairy 30, Thief 30, Rogue 30, Dark Elf 30, Vampire 30,
Mistress 20, Bile Demon 20, Black Knight 20, Dark Angel 20, Royal Guard 20,
Giant 30, Elven Archer 30); the three princes and the Lord of the Land carry
15 where the guide rounds 1.5 up to 2, the Stone Knight and King Reginald carry
15 on the guide's two `-` rows, and the thirteen uniques carry 16, 24, 30 or
32. The action's call period is not established, and the turn the award rides on
has no fixed wall-clock length in the executable (see the next section), so the
guide's per-second figure cannot be rebuilt from the quotient alone; the port
therefore keeps the shipped `EXPERIENCE_INCREASE_TRAINING` grant and records
this rate.

Definition `+0x690` is a different field: the filler copies record `+0xEAC`
(a `u32`, 327 in all 44 rows) into settings `+0x129c` behind flag `+0x100`
(`0x55f4b2`..`0x55f4be`), and `0x48b471`..`0x48b481` copies that to
`definition+0x690`. The behaviour constructor stores the word at
`creature+0x11d` (`0x47f7c5`..`0x47f7ce`), which the physics dump prints as
`AirFriction %d` (`0x6912b8`); the air-friction consumer at `0x4a927d` scales
a velocity vector by `(0x1000 - word[+0x11d]) / 0x1000`. Every shipped row
carries the same 327, so this table gives no creature its own air friction.

## Recovered: what a game turn is, and how often it runs

The level's update is `FUN_004ff140`, slot `+0x18` of the level class vtable at
`0x65f31c`. The session loop `FUN_0051a0d0` calls it at `0x51a5b3` through
`[esi+0x14]`, once for each game packet the transport hands it, passing a
pointer to a small task object whose count sits at `+0x00` and whose 0x12-byte
entries start at `+0x11` (the loop zeroes that object at `0x51a1c9`..`0x51a1e0`
on each pass). The turn:

1. calls the no-op hook `0x5510b0` and publishes the turn number from
   `FUN_0050b3c0` (which reads `level[+4]->[+4]`) into `0x747ea4`;
2. logs `"____ GameTurn %d ____"` when the debug range
   `0x74afe7`..`0x74afeb` admits the turn;
3. runs each queued task entry through the level's handler table at
   `level+0x1684` (one dword per entry index, index = entry `+0xc`), gated by
   `type < 0x85` and by `FUN_005059e0(type)` returning nonzero;
4. when vtable slot `+0x4c` reports the level is not paused, decays the
   `0x6309`/`0x62c9` timers and calls `0x4ae390` at `0x4ff453`. That walk runs
   slot `+0x14` (update) over every entry of the eight thing lists whose heads
   sit at `level+8` (head table `0x6d95c8`) and removes a thing when the
   update returns 0, then runs the second pass over slots `+0x28`/`+0x30`.

Pacing lives in the transport object at `session+0x18`. The session pumps it
with `[peer+0x14]` (`0x5169b0`, the `CNetworkCommunication` built at
`0x6e71c8`, vtable `0x65fb04`, RTTI `0x6704d8`) and runs a turn only when that
call returns 1, which happens after `FUN_00515920` accepts and applies a
received game packet; `[peer+0x3d47] == 2` marks the host, which builds the
packet from its own state. The host side is `0x516110` (`CLocalCommunication`,
vtable `0x65fab4`, RTTI `0x670488`) and its first call is the pacer
`0x515540`, whose only input beyond the clock is the session:

- `ms = 1000 / session[+8]`, and `session` is the back-pointer at `peer+4`.
- One player, `session[+4] < 2` (the ctor `0x519b50` writes 1): no time test at
  all. It sets both turn clocks at `peer+8`/`peer+0xc` to `now - ms` and
  returns the in-sync check `[peer+0x18]()` (`0x516840`), so `0x516140` packs
  a game packet and `0x515660` advances the clock on every session pass.
- Two or more players: one packet per `ms` at most, with the send counter at
  `peer+0x10` bounded by slots `+0x30`/`+0x34` before the clock is reset.

So the executable's only turn-rate gate is the multiplayer one. `session[+8]`
is 4 from the ctor; the `GameSpeed` option also defaults to 4, but its six
reads never reach this field or the pacer (see below). It is not a
single-player period: it is the multiplayer period, the step of the smoothed
turn clock (`+ms` per applied packet in `0x515660`), the divisor of the
interpolation written to `session+0x27c` at `0x51a7d4` (`min(now - last, ms)
<< 8 / ms`), and the resync horizon (`30 * rate` turns at `session+0x288`,
initially 120). In single player a turn follows the session pass, one per pass
of the in-level component frame loop `FUN_005190c0`, which waits on nothing and
accumulates nothing: each pass drains the Windows queue through `0x5a7c90` (a
`PeekMessageA` loop capped at 2000 messages) and the loop calls neither
`Sleep` nor `WaitForSingleObject`. Nothing in the executable paces it, so the
single-player turn rate is the frame rate of the presentation it draws.

`FUN_0051a0d0` reads the millisecond clock `0x5aad80` (a jump to `0x5aacf0`,
which returns QueryPerformanceCounter-derived milliseconds and falls back to
`timeGetTime`) before and after the turn, but only for statistics: the
duration is compared with 25 ms to count slow turns in `0x6f74e0` (logging
through `0x699118` when `0x786bf8` is set), kept as a maximum in `0x6f74c0`,
and accumulated into the running totals and 4-turn averages at `0x6f74d8`,
`0x6f74e4` and `0x6f74f4`.

### The session pass is audio, input and the turn, not presentation

Nothing in `FUN_0051a0d0` draws. The pointer at `0x74b100` is the static
sound object at `0x74b518`: its COL at `0x6607c8` names
`.?AVCSoundSystem@@` (descriptor `0x6b2220`), its vtable is `0x6607cc`, its
ctor `0x55d590` also installs the `.?AVCSoundSystemInterface@@` sub-object
vtable `0x660854` (COL `0x671040`, descriptor `0x6b2240`), and `0x55d550`
stores the pointer and registers the `stop`/`delete` pair `0x55d570` with
`0x626760`. The per-pass calls through it are audio:

- before the pump, slot `+0x7c` (`0x55d6b0`) writes three dwords to
  `sound+0x4c`, `+0x50` and `+0x54`;
- after every turn, slot `+0x18` (`0x55d910`) refreshes three sound handles
  at `+0x30`, `+0x34` and `+0x38`;
- at the end of the pass `0x55e5f0` runs on the static object at `0x74b580`
  and drains two record queues (`+0x150` and the 8-byte list at `+0xcc`)
  through `CSoundSystem` slots `+0x30`/`+0x24`, gated by `0x5aad80` and by
  1000 ms stamps at `+0x158`/`+0x15c`.

`0x51ac80` is the input side: it pulls entries from the session ring
(`0x519ab0`) and hands each to the player interface at `level+0x10` (slots
`+0xc`/`+0x10`) and to the world at `level+0x18` (slot `+0x10`, or through
`level+0x14` slot `+0x14`). The remaining per-pass work belongs to the player
interface itself (`[level+0x10]+0x24`, `+0x18`, `+0x28`, `+0x2c`, `+0x30`).
Presentation therefore lives inside that interface and inside the turn, not in
the frame loop.

The transport is one of two static objects, chosen by the mode option
`0x74aa3a` (options `0x74aa36+4`): value 3 selects the
`CNetworkCommunication` at `0x6e71c8` (vtable `0x65fb04`, COL `0x6704d8`),
anything else the `CLocalCommunication` at `0x6e6f68` (vtable `0x65fab4`, COL
`0x670488`), as `0x5191a1`..`0x5191b5` pick and stash it.

### `GameSpeed` is an option, not the turn period

The options singleton is `0x7481a0` (ctor `0x5544b0`); its game-settings
sub-object at `0x74aa36` holds `+0x138` (absolute `0x74ab6e`), default 4
(`0x5544ff`), under the registry path `Dungeon Keeper II\Configuration\Game`
key `GameSpeed` (`0x6603f8`). The loader `0x554620` stores it at `0x5546d2`,
the setter `0x554bd0` writes it back, and `0x554a3f` restores the default 4.
The field has exactly six readers: `0x428d39` and `0x428dae` (front-end option
controls, the second committing through `0x554bd0`), `0x5407c9`, `0x5408c4`
and `0x542353`, and `0x501303`. The three `0x54xxxx` sites pack it into an
option byte (`0x5407c9` stores `value << 3` into the three-high-bit field of
`[esi+0x67cb]`) and into two widget values. `0x501303`, inside the per-update
option apply `0x501300` (called from `0x500220`), loads `[CWorld+4]`, adds 4
and calls `0x501730`, whose store is `[ecx+4]`: the clamp lands at
`[[CWorld+4]+8]` (2..16), not at `+4`.

The object the option reaches is not the transport session. `0x500128` and
`0x5044c7` are the only sites that follow `CWorld+4` (the static object at
`0x6dda80`). The first reads `[[CWorld+4]+0xc]` (vtable slot `+0x2c`),
`[[CWorld+4]+0x10]` (slot `+0xc0`, handed to `0x475660`) and
`[[CWorld+4]+0x18]` (handed to `0x5156a0`), then writes `+4` and `+0x280` from
`[CWorld+0x6384]`; the second reaches `[[CWorld+4]+0x18]` only when the mode
`0x74aa3a` is 3 and calls its slots `+0x40`/`+0x3c`. Neither reads `+8`, so
within everything that reaches the object the clamped option is write-only.
The session the pacer divides by is built elsewhere: the communication ctor
`0x518ef0` runs the session ctor `0x519b50` on `comm+0x10`, and the session
loop `0x51abe0` is called on that same `comm+0x10`, where `comm` is `0x6e71c8`
in mode 3 and the local `0x6e6f68` otherwise (`0x5191a1`). Since
`[[CWorld+4]+0x18]` is that communication, `[[CWorld+4]+8]` cannot be
`session[+8]`. No read of `0x74ab6e` feeds the pacer `0x515540` or the turn
`0x4ff140`, so the option cannot change the single-player cadence or the
per-turn training award. Which class owns `[CWorld+4]`, and what its `+8`
field would drive, stay open: only the write is observed.

That is the cadence the training award rides on. The creature update
`0x480e40` is slot `+0x14` of the creature vtable at `0x65e49c` (RTTI
`0x66fad0`), so the per-turn walk invokes it for every creature on every turn,
and it calls the AI think `0x471e90` on each invocation. The cadence word
`0x6dd618` (4, `game+0x40`) subdivides turns elsewhere - the routine at
`0x4b9560` does work only when `turn % 4 == 0` - and the training handler
copies it into `[job+0xb3]`/`[job+0xb4]` at `0x475f35`/`0x47603f`, after the
award at `0x476023`, to pace only its presentation. So a training creature is
paid once per game turn, not once per second. In single player that is once
per session pass, and the only fixed rate the file holds - 4 turns/s - is the
multiplayer one.

## Recovered: the shot definition map

Every `.kwd` table is registered with `FUN_005a8dc0(dest, name, stride, cb)`,
which is how the strides can be labelled without guessing: the registrations
run Creatures `0x1549`, Creature Spells `0x10a`, `0x268`, `0xf6`, `0xb6`,
Keeper Spells `0x196`, `0x6453`, `0x37e`, Rooms `0x41f`, Shots `0xef`, Doors
`0x228`, Traps `0x243`. The Shots registration is followed by
`FUN_00564990(record)`, the copier that turns a 239-byte `Shots.kwd` record
into the shot definition, so its moves are the field map:

| record | definition | record | definition |
| --- | --- | --- | --- |
| `+0x8c` | `+0x114` | `+0xb4` | `+0x13c` |
| `+0x90` | `+0x118` | `+0xb6` | `+0x13e` |
| `+0x94` | `+0x11c` | `+0xb8` | `+0x140` |
| `+0x98` | `+0x120` | `+0xba` | `+0x142` |
| `+0x9c` | `+0x124` | `+0xbc` | `+0x144` |
| `+0xa0` | `+0x128` (or'd) | `+0xbe` | `+0x146` (byte) |
| `+0xa4` | `+0x12c` | `+0xbf` | `+0x147` (byte) |
| `+0xa8` | `+0x130` (or'd) | `+0xc0` | `+0x148` (byte) |
| `+0xac` | `+0x134` | `+0xc1` | `+0x149` (byte) |
| `+0xae` | `+0x136` | `+0xc2` | `+0x14a` (byte) |
| `+0xb0` | `+0x138` | `+0xc3` | `+0x14b` (byte) |
| `+0xb2` | `+0x13a` | `+0xc4..0xc8` | `+0x14c`..`+0x150` (bytes) |
| | | `+0xc9` | `+0x151` (name, 0x20) |
| | | `+0xe9` / `+0xeb` | `+0x171` / `+0x173` |

The dword runs are copied wholesale: record `+0x20` (21 dwords) to definition
`+0xa8`, record `+0x74` (6 dwords) to `+0xfc`.

Three fields are identified from the records alone:

* `+0x94` is the shot's **speed**, in 1/1024 tile per tick. The shipped values
  are truncations of decimal speeds — 3.6 → 3686, 4.8 → 4915, 1.2 → 1228,
  1.6 → 1638, 2.8 → 2867, 3.2 → 3276, 2.0 → 2048, 1.0 → 1024 — and the shots
  that never travel (Spike and the trap clouds) carry 0.
* `+0xbe` is the record's **1-based id**: the sixty records hold 1 through 60
  in order, so a shot can be named from its definition without the table.
* `+0xbf` is the **follow-up shot** spawned on impact, and only the records
  that need one carry it: Grenade 19 (`Grenade Explosion`), Firebomb 34
  (`Fire Bomb Explosion`), Gas Missile 55 (`Gas Missile Cloud`),
  `Hail Storm Instant Hit` 17, `Heal Instant Shot` 4, `Skeleton Army Shot` 2.
  The other fifty-four carry 0.

The two effect words are `+0xac` and `+0xae` — Fireball 64/0, Knives 148/0,
Arrow 333/0, Guided Bolt 338/0, Lightning 0/283, Spike 0/119, Fear 239/0,
Turncoat 0/109, `Modify Health` 54/0 — but they are **not** the damage. The
constructor copies them into the compact definition's `+0x6d` and `+0x59` and
nothing in the executable reads those two fields again, so their use is
unestablished. The damage is the signed **dword at `+0x98`** (`+0x9c` is its
companion), which the shot carries as `Data1` and the impact subtracts.

## Recovered: what a trap fires

`Traps.kwd` carries the trap's projectile as a byte at record `+0x20D`. The
trap copier `FUN_00566410` moves it to definition `+0x2B5`, the object builder
at `0x4A0E56` copies it into the trap's settings at `+0xBB` when the definition
flag `+0x84` is set, and `FUN_0049E400` fires it: it takes the trap's settings
through `[trap+0xf6]`, spawns the row at `+0xBB` through `0x4ADC30` (with the
owner at `[trap+0x28]` and the aim vector at `+0xC1`/`+0xC5`/`+0xC9` scaled by
the same tile-arrow tables the cast path uses), then tests the returned thing's
`[+0x124]`. The shipped column names each trap's own row:

| trap | byte | shot | shot damage |
| --- | --- | --- | --- |
| Gas Trap | 58 | `Gas Trap Cloud` | 50 |
| Boulder Trap | 26 | `Boulder` | 0 |
| Sentry Trap | 44 | `Cannon Ball` | 50 |
| Alarm Trap | 13 | `Alarm` | 5 |
| Fireburst Trap | 14 | `Fireburst` | 50 |
| Lightning Trap | 59 | `Lightning Trap Shot` | 25 |
| Freeze Trap | 45 | `Freeze Trap Shot` | 12 |
| Fear Trap | 25 | `Fear` | 0 |
| Trigger Trap | 39 | `Trigger Trap` | 0 |
| Spike Trap | 27 | `Spike` | 50 |
| Guard Post | 0 | none | 0 |

The damage column is the shot impact's `Data1` (see the shot map above), so the
port now takes a trap's damage from the row its record names instead of its own
scale: spike 50, gas 50, fireburst 50, lightning 25, alarm 5, sentry 50 (the
cannon ball), freeze 12. The boulder, fear and trigger rows carry 0. For fear
and trigger that agrees with their effects; the boulder trap's 0 is correct
too, because its shot only spawns the rolling object and that object's crush
is a rule rather than a number - the spawn destroys whatever stands on the
tile and the roll deals each victim its own health. The boulder section below
has the whole chain. A guard post has no shot at all, and
its `+0x20D` byte is 0. The freeze trap's 12 is applied to the blast before its
shatter-or-freeze choice.

**Lightning trap and Cyclone.** The Lightning shot impact path `0x4a60e0`
skips the whole block when record `+0x1545` bit 0 is set (shipped rows 21 and
28), doubles the base damage on Water, sends damage through the trap context,
sets `LightningTimer` (`+0x4d6`) to 20 engine turns (60 port ticks), and posts
reaction `0xfc` unless the target is already in active kind `0x17` (Cyclone),
has health-immunity bit `0x4000`, or is possessed (`PrisonOwner` at `+0x3ca`
is nonzero). The port wires this into the trap, the Mistress's Lightning
spell and the Fairy's Fairy Lightning hits, and tests `PrisonOwner`
separately from the player-possession bit.

**Cyclone/Wind `0x4a58b0`.** The handler scans the square of Data1 tiles
around the shot's tile (`shot+0x1a`/`+0x1e` shifted 12, clamped to the
map, upper edge exclusive). For each cell thing of class 0 whose id is
not the caster's `shot+0x144`, it tests the strict 12.12 squared distance
`dx²>>12 + dy²>>12 < ((Data1<<12)²)>>12`. It adds to the target's facing
`+0xf3` `(3*Data1<<21) / (0x650060(squared<<12) + Data1<<12)`, truncated
and masked `0x7ff`. When the shot owner differs from the target's it also
scales `def+0x692` by `(distance+Data1)/(2*Data1)`, multiplies by the
shot's Data2 and by `-1/100`, and calls `0x4a98b0`; Wind's
`CreatureSpells.kwd` row 21 carries Data2 0, so this branch passes zero.
Finally, unless the current message is `0xcf`, `0x104` or `0x105`, it
posts `0xcf` with `0x483240`, then sets bit 27 (`0x8000000`) of
`thing+0x3e5`. The port applies this at the Fairy's Wind impact tile; it
records the bit in `MessageBrain::wind_spun`, posts `0xcf`, and turns both
creature and hero facings (the hero's facing is a transient vector updated
by movement, like the rest of its thing state). The `0xcf` handler now
runs in the creature and hero think path: it cancels the active action,
starts action `0x40` and posts `0x104`; `0x104` honours an active job,
clears bit 27, or starts action `0x35` and posts `0x105`; `0x105` waits
for the action dispatcher to clear the handler-less untimed action and
then posts message 1. The `0x47beb0` vtable update to `creature+0x2e` and
true sub-tile flight still stay simplified.

The `+0x20D` byte sits just before the record's sound-bank name at `+0x20E`
(`:TRAP_GAS`, `*TRAP_SENTRY`, ...), which the same copier copies as a 33-byte
blob into `+0x2B6` onward; the two are separate fields, and `+0x20A`..`+0x20C`
are copied as three more bytes (`+0x2B2`..`+0x2B4`).

The trap record also carries a lingering dread area. The shipped trap copier
`0x567010` maps record `+0x1DC` to definition `+0x284`, record `+0x20B` to
definition `+0x2B3`, record `+0x1EA` (u16) to definition `+0x292`, and record
`+0x1D0` (dword) to definition `+0x278`. The builder `0x4A1440` copies
`+0x2B3` to settings `+0xBD` (behavior), `+0x284` to `+0x70` (radius),
`+0x292` to `+0x8C` (amount), and computes settings `+0x8E` as
`(def+0x278 * DAT_006dd618) >> 12`; `DAT_006dd618` is the level cadence 4.
The trigger routine `0x49F194` writes the low byte of `+0x8E` to `+0x10D`
and writes `+0x10E = 0` when that duration is zero, otherwise the u16
`+0x8C` into `+0x10E`. Trap tick `0x49F510` checks `+0x10E` at `0x49FD20`:
when nonzero it calls `0x4A9E20` with the trap's owner id, the amount, and
radius `(settings+0x70 + 1) << 12` for behavior 1 or the fixed `0x5000`
otherwise. `0x4A9E20` counts opposing live things with the strict subtile
squared test against `radius * (radius >> 12)` and a `0x449E70` line check,
splits the amount by that count, then applies the share to targets inside
the inner strict radius `max(1, r-1)`. `0x45B970` adds the share to the
target's `+0x517` and records the trap id in target `+0x526` when the share
beats the `+0x528` threshold. The shipped nonzero rows are Fear 600 over 4
tiles, Fireburst 185 over 2, Sentry 74 over 6, Gas 74, Lightning 74, Freeze
37 and Spike 74 (the non-behavior-1 rows use the fixed 5-tile radius);
Alarm, Boulder, Trigger and Guard Post carry zero.

**Port status.** `TrapKind` carries those duration, amount, radius and
active rows; a successful trap firing records a `TrapDreadField`, and
`run_trap_dread_fields` repeats the two-pass outer/inner area walk, storing
`DreadSource::Trap { at, kind }` through the same share adder. The original's
`+0x10E` has no clearing write in the tick and lasts with the trap object;
FreeDKII keeps traps persistent and resolves the source through the armed
field or the live trap entry. The Fear shot's impact handler slot 21
(`0x6172d0`) is a no-op, so the port no longer sets a direct `fear` countdown
there; the field drives the next dread sample, event 12 and the source-flee
branch.

**Recovered: trap tick, lifetime and recharge.** The trap constructor
`0x49E770` initialises `+0x10A = 0`, `+0x10D = 0`, `+0x10E = 0`, `+0x10C = 0`,
`+0x114 = 0`, `+0x116 = 0`, `+0x106 = 0`, `+0xFE = 0`, `+0x10B = 0`, and sets
health `+0x40` to the maximum in settings `+0xA2` (builder mapping definition
`+0x298` from record `+0x1F0`, 2000 to 8000 in health tenths across the
shipped rows). No instruction outside the trap code writes an authored map
`shots` value into a trap field, and `+0x10A` is only reset and incremented
by `0x49F000`/`0x49F510`; the record's `shots` byte is not a runtime charge
count.

Trap fire `0x49F000` runs on every successful shot. It resets `+0x10A = 0`,
writes the low byte of settings `+0x8E` to `+0x10D` and settings `+0x8C` to
`+0x10E` when the duration is nonzero (otherwise `+0x10E = 0`), and sets
`+0xFE = now + settings+0x74`. Behavior 3 (Trigger) also records the target
id in `+0x116` and draws a pulse countdown into `+0x10C`. The builder
`0x4A1440` maps record `+0x1C8` through cadence 4 into settings `+0x74`:
Gas 16, Boulder 4, Sentry 24, Alarm 4, Fireburst 48, Lightning 48, Freeze
24, Fear 24, Trigger 16, Spike 16 and Guard Post 4 engine turns.

The trap tick `0x49F510` decrements `+0x10D` each tick, then skips firing
while `+0x114` is nonzero (a creature is disarming it) or `+0x10B` bit 5 is
set (dead or disabled). It dispatches the trap behavior through the table
at `0x6CFE68` only when `now >= +0xFE`. On a handler success it increments
`+0x10A`, plays the trap sound and compares `+0x10A` against settings
`+0x78`; every shipped real trap row has that threshold zero, so cleanup
runs after every shot (the `Spare Door 1` row is 2). On handler failure it
resets `+0x10A = 0`.

**Trap fields traced from the tick and helpers.**

* `+0x10A` is the burst/streak counter compared with settings `+0x78`.
* `+0x10B` holds state/flag bits 0..3 (`0x4A02B0`), the timer/auto bit 4
  (`0x49E859`, cleared at `0x49F257`), and the dead/disabled bit 5
  (`0x49E806`, tested at `0x49F530` and `0x49F5C1`).
* `+0x10C` is Trigger's pulse countdown. `0x49FED0` consumes it to propagate
  the trigger to nearby traps within a shrinking radius
  (`(0x4000 - count*0x1000) / 4`); `+0x116` is Trigger's stored target id
  and is cleared when that target is gone.
* `+0x10D` is the dread duration countdown. `0x49FD20` gates the lingering
  dread walk on `+0x10E` only, so `+0x10D` is a decorative/simulation timer.
* `+0x10E` is the lingering dread amount; while nonzero the tick runs
  `0x4A9E20` every tick.
* `+0x114` is the id of the creature trying to disarm the trap. `0x49F3A0`
  sets it: the attempt requires settings `+0x88` bit `0x10`, a live creature
  with player flag `0x40`, state not `0x16`, `now > creature+0x43E`, and a
  random skill check, then records the creature id and puts the trap's id at
  creature `+0x43C`. On an invalid target the link is cleared, and the tick
  skips firing while it is set. The loader at `0x55F63C` copies the skill
  byte from `Creatures.kwd` record `+0xF51` into settings `+0x1341`,
  which `0x48B690` moves to definition `+0x5E0`. Rogue and Unique Rogue
  both ship 100. For levels above 1, row 20 at `+0x237` scales that byte;
  every shipped cell is 100, so the chance stays 100 (clamped to `0xFE`).
* `+0x106` is the last periodic health-adjustment timestamp. While
  `now > +0x106`, if settings `+0xA4` (record `+0x2E9` through definition
  `+0x2E9`) is nonzero, the tick heals `min(settings+0xA2 - +0x40,
  settings+0xA4)` through `0x4A98B0` and advances `+0x106` by the cadence.
  The shipped `+0xA4` values are 6, 16, 6, 4, 16, 12, 12, 12, 4, 8 and 4.
* `+0x102` is the last ambient/periodic effect timestamp; the tick checks
  settings `+0xB5` (record `+0x29E` through definition `+0x29E`), settings
  `+0x84` (record `+0x1D8` through definition `+0x280`, including the
  shipped intervals Gas 160, Sentry 40, Fireburst 120, Lightning 80 and
  Freeze 8 turns), and settings `+0xB9` (record `+0x1F8` through definition
  `+0x2A0`).
* Behavior 1 handler `0x49EBA0` covers Boulder, Sentry, Alarm, Fireburst and
  Lightning; behavior 2 handler `0x49EDA0` covers Gas, Freeze, Spike and
  Guard Post; behavior 3 is Trigger, whose state helper `0x49EB20` returns
  0 recharging, 1 dead, 2 owner-invalid/destroy and 4 ready. `0x49F330` is
  the destroy notification, and `0x4A0F00` refreshes state/visibility and
  owner conditions.

**Port status.** FreeDKII traps are persistent and use the shipped recharge:
`TrapKind::recharge_turns` holds the table and `recharge_ticks` converts it
at three port ticks an engine turn. Every trap's `cooldown` gates firing;
the `Trap::charges` field is authored map metadata kept only for saves.
Trap health and self-repair are modelled through `TrapKind::hp`/`repair`
and `Trap::hp`/`repair_timer`: the repair word is batched into whole hit
points every `TRAP_REPAIR_PERIOD_TICKS` (120 port ticks), and the original's
`+0x106` catch-up burst from a fresh zero timestamp is deliberately not
reproduced. `Trap::ambient_timer` follows the `+0x1D8` period while the
port has no sound or visual consumer for the `+0x1F6` effect. Trigger's
`+0x10C` four-step pulse is modelled by `Trap::pulse`/`pulse_timer`: firing
runs step 1 immediately, then one step every engine turn, and only step 4
reaches the orthogonal neighbours (nine port ticks after firing).
`Trap::trigger_target` stores the `+0x116` target. Trap disarming is now
modelled: `Trap::disarmer` holds the `+0x114` hero id, the Rogue's brain
carries the trap tag, stage and deadlines, and the kind-24 chain runs
`0xc9`/`0xca`/`0xcb` over the port's ticks (wait `roll % 200 + 50` turns
scaled to three ticks per turn; `+0x43E` success cooldown `0x32` turns
scaled the same way). Solicitation uses the loader-verified skill byte and
LCG at `map_rng`, and a Rogue's sensing reach follows the port's existing
trap branches. `0xd9` and `0xd0` are posted on success and failure; job
`0xD` is a standstill rather than a hero action-table entry, and the
port's success branch gives the trap its recharge cooldown so the port's
area radii cannot immediately catch the Rogue. Failure destroys the trap.
The Rogue fields and trap disarmer round-trip in save format 72; older
saves load with no disarmer.

The trap table's last rows are not traps. Record 12 is **`Magic Door`**, which
is how the magic door fires back: `Doors.kwd +0x227` holds 12 for that door and
0 for the other seven, the door copier `0x560180` moves it to definition
`+0x29B`, the thing builder `0x49D9BC` stores it at `+0xB0`, and the
retaliation at `0x49C436` (a cooldown against the session clock at `+0x104`,
the 8 s recharge) fetches that settings record through `[session vtable]+0x160`
to read its `+0xBB` shot and spawns it at the attacker. So the magic door's
fireball is shot 57, `Door Fireball`, 50 damage. Records 13 to 15 are `Spare
Door 1` (no shot), `Hero Sentry Trap` (44) and `Hero Alarm Trap` (13), which is
where the good side's own versions of the same settings live.

## Recovered: the boulder trap's rolling object

The boulder trap's `Boulder` shot (row 26) carries damage 0 because it never
hurts anything itself: its impact slot is **22**, whose handler is `0x4a5af0`.
The impact table entry at `0x691056` (stride `0x11`, handler at `+1`) selects it
for shot rows whose mask `+0x40` bit is set.

The handler copies the shot's position, asks the level's `[+0x200]` whether the
tile is inside the map, and spawns **`Objects.kwd` id `0x4a`** - row 73,
`Boulder` - through `0x4ae5f0` with the shot's owner and position. It then
initialises the new object:

* `+0x155` (distance rolled) is zeroed;
* `+0x151` (roll duration) is global **158** (`0x6dd9b4`, shipped 4915)
  divided by the game rate word
  `0x6dd618` (shipped 4), so 1228 ticks;
* the boulder is first healed to 0 and then given global **157**
  (`0x6dd9b2`, shipped 4000) health through `0x4a98b0`, so the trap's boulder
  has 4000 hit points regardless of its object row's own health column;
* the roll direction comes from the tile-arrow tables at `0x6b59e8` and
  `0x6b61e8` (via `0x6500d4`), stored as velocities at `+0x149`/`+0x14d` and
  sign bytes at `+0x159`/`+0x15a`;
* `0x495fd0(boulder, 0x11)` starts it, and `0x50b3b0` broadcasts
  `(0x14, 0x32, owner, 0x0a)`.

The two globals are the dispatcher's variables 157 and 158: the setter table
base is `0x511478`, index = variable id - 3, so `0x51106e` (index 154) writes
157 and `0x51107c` (index 155) writes 158. Both shipped rows are 4000 and 4915.

**What the roll hurts.** The object tick calls `0x4a3570` when the definition's
category byte `+0x6b` is 5 (`0x4a2266`) or 6 (`0x4a1f92`). That sweep walks the
square around the object using its `+0x140` radius and damages every unhidden
thing (class 2 with `+0x12 == 0`) whose `+0x444` word is zero - the third of
the creature timer trio, the `Invulnerable` timer - and whose owner differs
from the boulder's. The amount is `-[boulder+0x13c]` through `0x4a98b0`.
A second boulder (class 2, definition byte `+0x12b` equal to `0x4a`) takes half
that amount, so two rolling boulders wear each other down rather than
obliterating one another. `0x4a3570` is called with `ecx` = the rolling
object, and it loads `ebp` from `[edi+0x13c]` where `edi` is that same object.

So the crush magnitude is the boulder object's `+0x13c` (`Data1`), filled by
the generic thing initialiser `0x4a1d40` from the compact definition's dword
`+0x37`; `0x4a1d46` fills `+0x140` (`Data2`, the sweep radius) from `+0x3b`.
The definition copier `0x4a4050` in turn fills those from the KWD-derived
definition's `+0x120`/`+0x124`.

The `Objects.kwd` copier is `0x563920`, registered for the 894-byte (`0x37e`)
stride at `0x563d20`. It copies five 0x15-dword runs in full: record `+0x20` to
definition `+0xa0`, `+0x74` to `+0xf4`, `+0xc8` to `+0x148`, `+0x11c` to
`+0x19c` and `+0x170` to `+0x1f0`, plus a 32-byte name at `+0x80`, a six-dword
block at `+0x314`, four repeated 0x15-dword blocks from `+0x1c4`/`+0x218`/
`+0x26c`/`+0x2c0`, and the scalars at `+0x32c`-`+0x35d`. The run starting at
record `+0x74` is the one that reaches definition `+0x120`, so if the compact
definition read by `0x4a4050` is this one, `+0x120` is record `+0xa0` and
`+0x124` is record `+0xa4`.

That link is not proven, and one observation argues against it: the compact
byte `+0x6b` that selects the sweep is 6 for `Boulder` and 5 for
`Crate Boulder`, matching the rows' `+0x70`, but under the run map above
`+0x6b` would come from record `+0xcd`, inside the name area. So the compact
copier probably reads a different (map/thing) definition than the Objects row
copy. For completeness, both rows carry **0** at `+0xa0`/`+0xa4`.

The object initialiser that the spawner actually reaches, `0x492370` (called
from `0x4ae5f0` after `0x4add10` builds the object), never writes the sweep's
fields either. It sets `+0x12c` from the level's object table (`+0x188` by id),
`+0x40` from definition `+0x104`, `+0x11d` from `+0xfe`, `+0x139` from byte
`+0x11b`, and calls vtable `+0x8c` with `+0x100`; it also zeroes a dword at
`+0x13d`. Those two writes are not damage lanes: the class's debug dump names
them `StateId`/`StateAge` (see below), so this is the level-object class. The
sweep's `+0x13C`/`+0x140` pair belongs to a different class - the thing dump
`0x4A2AC0` calls them `Data1`/`Data2` and prints `Age`/`TargetPosition` around
them. What is established for the thing class is the definition path:
`0x4A1C60` resolves an id byte `+0x123` through level vtable `+0x1B0` and
fills `+0x13C` from definition `+0x37` and `+0x140` from `+0x3B`, exactly the
pair the sweep reads. The spawned trap boulder writes `+0x12B`/`+0x12C`
through the *other* table (`+0x188`) and never touches `+0x13C`, so either the
spawner's object is not the sweeping class, and it is not: the crush is the
spawn impact plus the state-17 collision described below, not this sweep. The
4000 health, 1228-tick roll, sweep radius from `+0x140`, and half damage
between boulders are shipped numbers; the crush itself is now recovered as
"victim's own health", so the port no longer carries a 45.

### Recovered: the level-object class's debug dump names its fields

The object class built by `0x492370` has a debug dump whose label pushes run
from `0x49444C` to `0x4947B2`; it prints its members through `0x550F00`, a
`sprintf`-style call taking format, then value, into the global buffer
`0x746D48`. The format strings sit in
`.data`, so they can be read straight out of the file once the section's raw
address is known: `VA - 0x402600` for `.data` (`.rdata` is `- 0x402400`,
`.text` is `- 0x400C00`; the three sections have different deltas because
`.data` and `.rdata` are page-padded). Each format names the field pushed just
before it:

| field | offset | format string |
| --- | --- | --- |
| `AutoPlaced` | `+0x132` | `0x690AD4` |
| `TriggerRootRepeatCount` | `+0x136` | `0x68EF48` |
| `RoomId` | `+0x137` | `0x68FE58` |
| `StateId` | `+0x139` | `0x690AC4` |
| `StateAge` | `+0x13D` | `0x690AB0` |
| `WhoGetsThisFromADrop` | `+0x141` | `0x690A90` |
| `TriggerRoot` | `+0x143` | `0x68F6AC` |
| `EnableDeathEffect` | `+0x145` bit 0 | `0x690A74` |
| `InHand` | `+0x145` bit 4 | `0x68FD20` |
| `BeingDragged`, `BeingCarried`, `InUse`, `Possessed` | further `+0x145` bits | `0x68FDEC`, `0x690A5C`, `0x690A4C`, `0x68FC6C` |
| `Union Data:` | `+0x149` | `0x690A38` |
| `XRotation` | `+0x14D` (word, `Gold` branch) | `0x69099C` |

Inside the `+0x149` union the dump switches on `TypeId`: the `Gold:` branch
prints `GoldHeld` from `+0x149` and `XRotation` from the word at `+0x14D`; the
`Coop:` branch (type `0x23`) prints `FreeRange` from `+0x149`; the `Chicken:`
branch (type `0x09`) prints `FreeRange` `+0x149`, `PeckingTimer` `+0x14D`,
`StayThere` `+0x151` and `ScatterGameTicks` as the byte at `+0x155`; `Rat:` and
`CallToArms:` have their own branches. There are also `Tick`, `EffectCounter`,
`Destroyed`, `Direction` and `Possessed` prints. So the `+0x139` values seen
elsewhere (`9`, `0xA`, `0xD`, `0x10`) are states, not damage.

A second dump, `0x4A2AC0`, turns out to be a **different class**, and its labels
are the projectile/thing set: `TypeId` from `+0x123`, `Age` from `+0x12C`,
`TargetPosition` from `+0x130`/`+0x134`/`+0x138`, `Data1` from `+0x13C`,
`Data2` from `+0x140`, `CastByThingId` from `+0x144`, `TargetThing` from
`+0x146`, `ProcessedAtStart` from `+0x148` and `ForceCollision` from `+0x14C`.
That is exactly the pair the boulder sweep reads, so the sweep belongs to this
thing class, not to the level-object class the earlier dump describes. The
apparent `+0x139`/`+0x13C` overlap is therefore not an overlap at all: they are
two classes whose members happen to sit near each other.

The Shots copier fills `Data1`/`Data2` from the record words at `+0xB4`,
`+0xB6`, `+0xB8` and `+0xBA` - four `WORD` moves at `0x564A8E`..`0x564AF8`, so
the definition's `+0x13C` and `+0x140` are each a pair of words. For the `Boulder` row (index 25) all four words are **zero**,
so if this copier is the one that builds the rolling thing, its sweep is a
0-damage, single-tile push. The crush comes instead from the object row 74 the
impact handler spawns - the `StateId`/`StateAge` class above - whose spawn
destroys the thing on the tile and whose state-17 collision deals each victim
its own health; see "the boulder trap's crush" below.

Two practical notes. The initialiser `0x492370` clears bits 3, 4 and 5 of
`+0x145` and sets bit 0, so those three bits are the carrying/dragging/use
flags the dump calls `BeingDragged`, `BeingCarried` and `InHand`; which is
which is not yet pinned. And the dump is the cheapest way to name an
unlabelled structure in this executable: search for `push 0x6xxxxx` feeding a
formatting call, then map the VA through the section raw address.

### Recovered: the level object's state machine

The `StateId`/`StateAge` pair drives a dispatcher at `0x495F40`. With state 0
the routine seeds the object from its definition - `StateId = byte[def+0x11B]`,
`StateAge = 0` - and returns. Otherwise it increments `StateAge`, indexes a
20-byte entry table at `0x6CFA04` by `StateId`, and calls
`entry->fn(ecx = this + entry->offset, entry->arg0, entry->arg1)`. The table
lives past the end of `.data`'s raw image, so it is built at run time by
`0x4956F0`, which writes entry `k` as `{fn, 0, 0, k}`:

| state | handler | state | handler |
| --- | --- | --- | --- |
| 1 | `0x496000` | 7 | `0x6172D0` (shared no-op) |
| 2 | `0x6172D0` | 8 | `0x4993F0` |
| 3 | `0x4965C0` | 9 | `0x496AA0` |
| 4 | `0x496670` | 10 | `0x499630` |
| 5 | `0x496780` | 11 | `0x496EB0` |
| 6 | `0x498E70` | 12 | `0x496BF0` |
| 13 | `0x496CA0` | 26 | `0x498940` |
| 14 | `0x496D00` | 27 | `0x496860` |
| 15 | `0x496DD0` | 28 | `0x4989A0` |
| 16 | `0x475660` | 29 | `0x498B10` |
| 17 | `0x4983D0` | 30 | `0x498BA0` |
| 18 | `0x498430` | 31 | `0x496810` |
| 19 | `0x496E90` | 32 | `0x498C30` |
| 20 | `0x496E10` | 33 | `0x499940` |
| 21 | `0x49ACB0` | 34 | `0x499A20` |
| 22 | `0x475660` | 35 | `0x499A90` |
| 23 | `0x4985F0` | 36 | `0x499B50` |
| 24 | `0x499110` | 37 | `0x499AE0` |
| 25 | `0x498720` | 38 | `0x499C30` |

The handlers are interaction code, not a damage table. State 1 (`0x496000`)
looks up the thing on the object's tile through vtable `+0x1D4`, tests the
definition's `+0xF4` bits, and branches on the object's type byte `+0x12B`
(1..3, 9); for a creature target it can call `0x486820` with
`-[target+0x463]`. State 3 (`0x4965C0`) does the same with bit `0x80` of
`+0xF4`; state 4 (`0x496670`) uses bit `0x40`. State 5 (`0x496780`) is the
moving one - it is the only handler that calls the walk test `0x4AA140`
(`0x4968F1`). State 9 reads definition byte `+0x113` and the object's `+0x16F`
counter and plays sound cue `0x110`.

The seed byte is not what starts a spawned object. `0x563920` copies the
`Objects.kwd` row's `+0x20`..`+0x11B` block to definition `+0xA0`..`+0x19B`
(a flat `+0x80` shift), so definition `+0x11B` is record `+0x9B` - zero in all
137 rows. A definition whose byte is 0 leaves the dispatcher inert, which is
fine because the spawner sets the state explicitly through the setter at
`0x495FD0` (`StateId = arg, StateAge = 0`). The trap boulder's spawner calls
`SetState(0x11)`, so a trap boulder runs **state 17**.

### Recovered: the boulder trap's crush

The `Boulder` shot's impact handler `0x4A5AF0` creates the `Objects.kwd` row 74
object at the impact point through `0x4AE5F0`, then looks up the thing standing
there (vtable `+0x1D8`), resolves it with `0x44C1C0(thing, 3, &out)` and
destroys it through vtable `+0x20` (`0x4A5B91`..`0x4A5BA7`). So the spawn is an
outright crush, not a damage number. It then seeds the object's velocity from
the aim angle through the sine/cosine tables at `0x6B59E8`/`0x6B61E8` scaled
by 0x1000 (`+0x149`/`+0x14D`), stores a tick-derived value in `+0x151`, zeroes
`+0x155`, and heals the boulder up to its health with the settings global
`0x6DD9B2` (`0x4A5BC3`).

State 17's handler `0x4983D0` calls `0x4979B0` (advance and collide),
`0x497E70` (destroy when health is zero) and `0x498110`, then compares the
wear word `+0x155` with `+0x40`: once wear reaches health it destroys the
object and plays sound cue `0xF4`. `0x4979B0` asks the map for the thing on
the tile ahead, skips objects whose `+0x108` is set and victims whose current
message is `0x4c`/`0xfd` or that are dying (`+0x3e5` bit 21), and when the
distance is within the step it deals `min(level-scaled max health / 2,
health - wear)` through the trap damage context. `0x4A98B0` applies it and
the boulder's wear `+0x155` grows by the health actually lost. A surviving
victim takes reaction `0xfd` through `0x489760` unless its previous message
row has group 1 or its `PrisonOwner` is nonzero; a lethal hit skips `0xfd`.
The port reads the recovered `PrisonOwner` field on creatures and no longer
uses the player-possession bit for this gate. `0x4A98B0` itself is the
health primitive
(`+0x40 += amount`, clamped to the maximum on the heal path), so the negative
argument is damage and the source id lands in `+0x36`.

The port resolves a boulder trap on its own tile, matching the spawn crush: it
kills the intruder standing on the trap rather than applying a fixed damage
roll. The roll that follows is modelled by `RollingBoulder` and
`World::run_boulders`: half maximum health per contact through the trap
damage context, `0xfd` reactions and wear by health actually lost, with the
rules recovered below. Four port policies
stand in for engine machinery the port does not have, and are called out as
such in the code: the roll uses four directions instead of the original's
eight, so the spawner's aim rounds to the dominant axis (a victim standing on
the trap tile leaves no angle, so it rolls east); a door tile blocks the
boulder, because the port has no door open/closed state; when no lane at all
is open the boulder shatters instead of picking a random perpendicular; and
the shove's immediate force/knock-back is not modelled. The shove's dread
share is modelled: accepted live creatures and heroes at war with and not
allied to the owner, within squared tile distance 16 with a clear line, are
counted and each receives `701 / count` through the `0x45B970` stand-in
with the boulder's transient id as source. Non-thing objects in the original
accepted set are not ported.

### Recovered: the boulder's full state-17 tick

`0x4983D0` is three helpers and a break test, in this order:

```text
0x4983D0(this):
  0x4979B0(this)        ; crush the thing on the tile ahead
  0x497E70(this)        ; move, turn at walls, shove nearby things
  0x498110(this)        ; wear from the ground it is crossing
  if (this+0x155 >= this+0x40) { vtable+0x20(this); cue 0xF4 }
  return 1
```

The numbers are variables in the block at `0x6DD5D8`. `GlobalVariables.kwd`
(16-byte records: id, value, 8 bytes of padding) carries them at file offset
`0xC08` onwards:

| var | global | shipped | tick's use |
| --- | --- | --- | --- |
| 157 | `0x6DD9B2` | 4000 | the boulder's health |
| 158 | `0x6DD9B4` | 4915 | roll speed numerator |
| 159 | `0x6DD9B8` | 50 | not read by the tick |
| 160 | `0x6DD9B9` | 50 | the wear/speed mix percentage |
| 161 | `0x6DD9BA` | 701 | proximity shove per tick |
| 162 | `0x6DD9BC` | 4 | shove radius in tiles |

**The move (`0x497E70`).** It first refreshes the rolling loop: `0x74B100`
vtable `+0x20` with cue `0x14F`, the definition word `+0x10E` and the position
at `+0x1A`, and stores the returned handle at `+0x2E`. `+0x151` is the per-tick
speed the spawner set, variable 158 / `0x6DD618` (4) = 1228 world units. It is
then scaled by the variable-160 percentage and the wear:

```text
p = var160 (50), v = this+0x151
speed = (p*v/100) * (health - wear)/health + (100 - p)*v/100
      = 614 * (2 - wear/4000)
```

so 1228 units per tick at full health and 614 at the break - the boulder runs
at half speed by the time it shatters. The direction lives at `+0x149`/`+0x14D`
(the object dump labels them `PreferedHorizontalDirection` and
`PreferedVerticalDirection`), each `+-0x1000` or 0, and a step is
`speed*dir >> 12`, so `speed` along the one moving axis. `+0xDC` receives the
same blended speed times 0.31831 (`0xA2F96525`, `sar 0xd`: speed/pi, 390 at
full health and 195 at the break). That is the roll increment in 1/4096 of a
turn for a sphere whose radius is 2048 units - half a tile: one tile of travel
is 2*pi*2048 = 12868 units of arc, and 4096/12868 = 1/pi turns. The writers
agree on that unit: `0x498940` (and `0x49895F` when `+0x13D` is 1) stores
`0xA00` for small objects striding a quarter tile, and `0x49CB22`/`0x49CBDB`
store computed speeds for two creature classes. No dword reader of a level
object's `+0xDC` exists in the image - the only 16-bit `+0xDC` readers belong
to other classes (`0x4C7C8A`..`0x4CBE52`, `0x560938`) and to definition and
save loading (`0x562008`, `0x567A9C`) - so the value is carried for the
animation layer and its consumer is not in this executable.

**Turning.** At every tile centre on an axis it is moving (low 12 bits of the
coordinate equal `0x800`), that axis's turn helper runs: `0x497610` for -Y,
`0x4977E0` for +Y, `0x497270` for -X and `0x497440` for +X. Each one probes
the cell ahead with `0x44C760` and returns 0 unless that cell is **blocked**
(`0x44C760` is 1 for a terrain definition with bit 0 set, for the special
shapes `0xB`/`0x14`, and for a cell holding a class-2 thing whose definition
`+0xF4` has bit `0x10000`). When it is blocked the helper looks at the two
perpendicular neighbours:

* both open - reverse along the movement axis (`+0x1000` against the old
  direction);
* one open - turn into it, zeroing the old axis and setting the new one to
  `+-0x1000`;
* both blocked - pick a perpendicular at random (a `0x19660D` LCG from
  `[level+0x15A0]`, `+-0x1000`) unless the scratch byte for that axis is
  nonzero, in which case its signed value is the direction. The scratch bytes
  are `+0x159` for the X helpers and `+0x15A` for the Y helpers.

Every turn also adds `health/10` to the wear and broadcasts
`(0x14, 0x32, owner, 0x0A)` through `0x50B3B0` - the bounce.

**Sub-tile stepping.** `0x4970B0(this, &dx, &dy, &code)` advances the
position in tile-sized pieces. Each axis is clamped so the move cannot pass a
tile centre without reporting it; a centre crossing sets `code` to 0..3
(0 = north, 1 = east, 2 = south, 3 = west) and `0x497E70` then calls that
direction's turn helper and loops with the leftover step. The step always ends
in `0x4AC0D0(this, &pos)`, which re-registers the object in its new cell. When
a turn helper reports 1 and the boulder is still alive, cue `0x149` plays at
the new position.

**The shove.** After the move, the helper resolves the amount
`health && def+0x104 ? var161*health/def+0x104 : var161`; the `Boulder` row's
`+0x104` is 0, so it is a flat 701. `0x4A9E20(this, id, 701, var162<<12)` walks
the cells around the object within `(var162-1)` tiles (3), keeps the things
`0x4B58C0` accepts that `0x449E70` finds a walk line to, divides 701 by the
accepted count, and calls `0x45B970(thing, share, boulderId)` on each. That
primitive adds the share to the thing's word `+0x517` and, when the total
beats the threshold word `+0x528`, stores the boulder's id at `+0x526`. So
the roll is a three-tile knock/stun accumulator, not health damage. Last,
`0x6500D4(dirY, dirX)` turns the
direction into the 2048-unit angle stored at `+0xF3` and `+0x101`.

**The ground (`0x498110`).** It clears bit 4 of `+0x91`, resolves the cell,
reads its terrain definition `0x6CD1A0[byte[cell+0xA]]` and tests the flags at
`+0x17B`:

* **water** (bit 7, `Terrain.kwd` row 4) - `wear += health/10`, cue `0x14B`;
* **lava** (bit 8, row 5) - `wear += health/6`, cue `0x14C`, cue `0x10E` at a
  point half a step ahead (its distance clamped up to `0xC00`), and bit 4 of
  `+0x91` set;
* otherwise, if the cell's occupant (`0x6D95C8[word[cell+2] & 0xFFF]` through
  `0x44E4C0`) has class byte `+0x18` equal to 3, `0xD` or `0x10` and
  `0x44D110(occupant, &pos)` is below `0x1000`, `wear += health/3`.

Those three classes are **Portal**, **Temple** and **Combat Pit**. A room's
kind byte is its `Rooms.kwd` row + 1 (verified across the 23 rows: row 2 is
Portal = 3, row 12 is Temple = 0xD, row 15 is Combat Pit = 0x10, alongside
the furniture gate's Wooden Bridge 8, Guard Room 9, Workshop 10 and so on), so
the wear happens only at those rooms' centre tiles - `0x44D110` requires the
boulder to be below `0x1000` units from the occupant's shape. The port has no
per-tile room object, so `run_boulders` wears on any tile of those rooms
instead of only the centre, and says so.
* every tick ends with cue `0x110` at the position.

Each branch clamps the new wear to `health`, so the boulder can never carry
more damage than it has health; the handler's `wear >= health` test then
retires it on the same tick. With 4000 health the integer divisions give 666,
400 and 1333, so lava breaks it on the seventh tick (6 x 666 = 3996 is still
short), water on the tenth (10 x 400 = 4000) and a Portal, Temple or Combat
Pit centre tile on the fourth (3 x 1333 = 3999).

### Recovered: the creature's debug dump names its timer block

The creature class has the same kind of labelled dump, and it is far richer:
`0x488C03` onwards prints some ninety members through `0x550F00`. The labels
map one-to-one onto offsets, which gives names to a block that had only been
partially decoded:

| offset | name |
| --- | --- |
| `+0x405` | `CreatedAtMapY` |
| `+0x407` | `KillsInCombatPit` |
| `+0x408` | `GoodJob` |
| `+0x40C` | `GoodAttackPlayerId` |
| `+0x40E` | `GoodJobData` |
| `+0x412` | `GoodTimeDelay` |
| `+0x416` | `PartyId` |
| `+0x417` | `WanderRadius` |
| `+0x418` | `TriggerRoot` |
| `+0x426` | `TimeLastUsedMelee` |
| `+0x42A` | `RebelDelay` |
| `+0x42E` | `RebelTag` |
| `+0x430` | `RebelPos` |
| `+0x434` | `NumberOfFollowers` |
| `+0x438` | `AlarmPosition` |
| `+0x43C` | `TrapTagId` |
| `+0x43E` | `DurationUntilAttemptingAnotherTrapDisarm` |
| `+0x442` | `ArmourTimer` |
| `+0x444` | `InvulnerableTimer` |
| `+0x446` | `FreezeTimer` |
| `+0x448` | `ConcealedTimer` |
| `+0x44A` | `ChickenTimer` |
| `+0x44C` | `ScapegoatTimer` |
| `+0x44E` | `InvisibleTimer` |
| `+0x450` | `ObedientTimer` |
| `+0x452` | `TurncoatTimer` |
| `+0x454` | `TurncoatPlayer` |
| `+0x456` | `AngrySpecialTimer` |
| `+0x458` | `SpeedChangeTimer` |
| `+0x45A` | `CreatureAlertTimer` |
| `+0x45C` | `OnFireCounter` |
| `+0x45E` | `OnFirePlayerId` |
| `+0x460` | `LastDroppedCounter` |
| `+0x462` | `Flags` |
| `+0x463` | `PaymentNeeded` |
| `+0x467` | `PaymentAttempts` |
| `+0x46B` | `NBloodFootprints` |
| `+0x46C` | `NWaterFootprints` |
| `+0x46D` | `FlyingHeightModifier` |
| `+0x46F` | `MoveFromWorkCounter` |
| `+0x471` | `FollowingPossessedDelay` |
| `+0x475` | `PossessedCreatureFollowing` |
| `+0x477` | `FollowingPossessedPos` |
| `+0x47B` | `PossessedNumberOfFollowers` |
| `+0x47F` | `PossessedMovementFlags` |
| `+0x480` | `ThrownDirection` |
| `+0x482` | `DamageFromWallHit` |
| `+0x486` | `WallHitFlipIt` |
| `+0x48A` | `OldForceVelocity` |
| `+0x496` | `SneakingAs` |
| `+0x498` | `SkeletonCreationTime` |
| `+0x49A` | `HypnotisedCreature` |
| `+0x49C` | `HypnotisedPrevOwner` |
| `+0x4A6` | `CountDownStartTick` |
| `+0x4AE` | `LastSlapTick` |
| `+0x4B2` | `PickupTick` |
| `+0x4B6` | `LastReactionTime` |
| `+0x4BA` | `LastReactionTarget` |
| `+0x4BC` | `HornyTick` |
| `+0x4C0` | `CurrentElectrocuteArtDescriptorIndex` |
| `+0x4C1` | `DrunkenTimer` |
| `+0x4C3` | `PossessedTargetTag` |
| `+0x4C5` | `PossessedTargetAttackTime` |
| `+0x4C9` | `SuckedByInferno` |
| `+0x4CA` | `WorkFasterTimer` |
| `+0x4CC` | `AttackCreatureHits` |
| `+0x4CE` | `NHypnotisedAttacks` |
| `+0x4D0` | `SpeedBlurTimer` |
| `+0x4D2` | `Scale` |
| `+0x4D6` | `LightningTimer` |
| `+0x4D8` | `LastHelloTime` |
| `+0x4DC` | `ReaperTimer` |
| `+0x4DE` | `PortalGeneratedFromId` |

`AttackCreatureHits` and `TimeLastUsedMelee` settle that the offsets are combat
state, not animation scratch, and `PossessedTargetAttackTime` is the possessed
player's own click-to-attack clock.

### Recovered: the creature timer block clears only `+0xf1`

The per-turn timer block `0x4862CA`..`0x4864BA` decrements the timers in debug
dump order. `ChickenTimer` (`+0x44a`) at `0x486423` posts message 1
(`0x471c10(brain, 1, 0)`) and then stores zero to `creature+0xf1`
(`0x486449`). That byte is the embedded sprite object's `+0xad`
(`creature+0x44+0xad`): the render animation id passed to `0x4aa350` and read
by the renderer and the `vtable+0x88` elevation predicate `0x486d50`, not
gameplay state. `TurncoatTimer` (`+0x452`) at `0x4864a6` only decrements; it
leaves `TurncoatPlayer` (`+0x454`) in place and posts no message. The shared
removal body `0x458ec0` clears both words when it posts `0xd5`, and the
Turncoat cast handler `0x4a54db` posts message 1 only when the current state
kind is `0x16`.

### Recovered: the melee gate reads a timestamp, not a table cooldown

With the name in hand the gate is easy to read. `0x484EF0` returns **1**
(ready) when `[creature+0x426]` is zero; otherwise it computes
`(0x48CC60(creature) << 12)` and divides it by the value `0x436980` derives from
`+0x3AE`/`+0x3B2` (that helper returns a pointer to the factor), adds the
quotient to `TimeLastUsedMelee`, and compares the sum against the world clock
from `0x50B3C0`: the function returns 0 while the sum is still ahead of the
clock and 1 once the clock has passed it. The strike itself stamps the clock at
`0x45F43A` (`[ecx+0x426] = 0x50B3C0()`), so the field is exactly the time of the
last blow.

`0x48CC60` is the delay. It starts from the creature's `+0x5C6`, scales it by
two session settings (`0x6CF048+0x3E5` bit `0x80`, `+0x3E9` bit `0x08`, the
`+0x351` word and the `+0x460` byte) and returns the scaled value. `+0x5C6` is
filled at `0x48B57C` from the definition's `+0x12E8`, but only when the
definition's `+0x1B4` is non-null, and `+0x12E8` is **zero in all 44 shipped
`Creatures.kwd` rows** (the same is true of `+0x10E9`; `+0x12DC` is 107 for the
Dark Elf, Black Knight and their uniques). So the shipped tables carry no melee
delay at all, and a creature with no script override is ready as soon as its
clock passes the last blow - the visible pacing has to come from the attack
action and its animation, not from a cooldown datum.

The port keeps its own 14-tick `CREATURE_ATTACK_COOLDOWN` as the stand-in for
that untimed action cycle: dropping it to zero would let every creature strike
on every tick, which is certainly not what the animation-bound original does.
What is now ruled out is that the port's number is a *wrong reading* of a
shipped value; there is no shipped value to read.

## Partly recovered: a shot at runtime, and the one health entry point

A flying shot is not a heap object like a creature: every shot lives in a fixed
pool, the array at `world+0x1624` with its length at `+0x1628` and the filled
count at `+0x162c`, and each slot is **0x76 bytes**. The spawner at `0x5151f0`
searches backwards from the last used slot for one whose byte `+0x58` (the shot
id, copied from definition `+0x146`) is below the incoming shot's, copies the
old slot's 0x76 bytes over, and calls `FUN_004a3dc0(definition, resources)` to
fill it. That constructor also sums the definition's first 0x177 bytes into the
slot's `+0x33` — the same "checksum" the definition copiers use as a change
token.

The slot's field map, from that constructor:

| definition | slot | definition | slot |
| --- | --- | --- | --- |
| `+0x114` | `+0x4d` | `+0x144` | `+0x47` (health) |
| `+0x118` | `+0x49` | `+0x146` | `+0x58` (byte, id) |
| `+0x11c` | `+0x4b` | `+0x147` | `+0x5d` (byte) |
| `+0x120` | `+0x37` (**dword**, damage) | `+0x148` | `+0x71` (byte) |
| `+0x124` | `+0x3b` (**dword**) | `+0x149` | `+0x60` (byte) |
| `+0x128` | `+0x3f` (dword) | `+0x14a` | `+0x63` (byte) |
| `+0x12c` | `+0x4f` | `+0x14b` | `+0x66` (byte) |
| `+0x130` | `+0x43` (dword) | `+0x14c` | `+0x69` (byte) |
| `+0x134` | `+0x6d` | `+0x14d` | `+0x6b` (byte, impact kind) |
| `+0x136` | `+0x59` | `+0x14e` | `+0x6a` (byte) |
| `+0x138` | `+0x5b` | `+0x14f` | `+0x6c` (byte) |
| `+0x13a` | `+0x6f` | `+0x150` | `+0x51` (byte, effect element) |
| `+0x13c` | `+0x5e` | `+0x151` | `+0x72` (resolved id) |
| `+0x13e` | `+0x61` | `+0xfc` (6 dwords) | `+0x1b`..`+0x32` |
| `+0x140` | `+0x64` | | |
| `+0x142` | `+0x67` | | |

`+0x151` is the effect's name; the constructor resolves it through the
resource table (`(**(code **)(*resources + 0x40))(name, ...)`) and stores the
resulting id at `+0x72`, which is the handle the rest of the shot code compares.


The shot thing has its own dump, `FUN_004a2ac0`, and it names the fields that
`FUN_004a1c60` fills:

| shot thing | field | shot thing | field |
| --- | --- | --- | --- |
| `+0x123` (byte) | TypeId | `+0x144` | CastByThingId |
| `+0x12c` | Age | `+0x146` | TargetThing |
| `+0x130`, `+0x134`, `+0x138` | TargetPosition x, y, z | `+0x148` | ProcessedAtStart |
| `+0x13c` | Data1 | `+0x14c` | ForceCollision |
| `+0x140` | Data2 | `+0x150` | CastByPosessed |
| `+0x154` | MaxRange | `+0x164` | SniperMode |
| `+0x158`, `+0x15c`, `+0x160` | StartPosition x, y, z | `+0x168` | SightOfEvilProcessed |
| | | `+0x16c` | CastBy |

**The impact handler table.** `FUN_004a4670(mask)` is the shot's effect
dispatcher: it takes the compact definition at `thing+0x124`, and when its dword
`+0x3f` (record `+0xa0`) intersects the mask it calls the handler named by byte
`+0x6c` (record `+0xc7`). The table sits at `0x690ee0` in 0x11-byte records
filled by `0x4a4150`: handler at `+0x00`, an offset added to the shot thing at
`+0x04`, a second offset at `+0x08`, and the slot's id at `+0x10`. The shipped
rows select 31 distinct slots and each resolves to its named effect — 1 Create
Creature, 2 Create Object, 3 Modify Health, 4 Increase/Decrease Speed, 5 Modify
Armour, 6 Modify Mana, 9 Thunderbolt/Lightning Shot/Lightning Trap Shot,
10 Invulnerable, 11 Mistress Freeze/Freeze Trap Shot, 12 Alarm, 13 Turncoat,
15 Chicken, 17 Cyclone/Fly Cyclone, 18 Raise Dead, 20 Invisible, 21 Fear,
22 Boulder, 23 Alert, 24 Mesmerise, 25 Sight Of Evil, 26 Possess Creature,
27 Tremor, 28 Guided Bolt, 29 Reaper Fireball, 30 Inferno, 31 the three gas
clouds, 33 Create Reaper Shot, 34 Hail Storm Instant Hit/Heal Instant
Shot/Skeleton Army Shot, 35 Drain, 36 Create Single Creature. Six slots —
7, 8, 14, 16, 19 and 32 — are filled but selected by no shipped row. Slot 7
(`0x4a5550`) is the experience one: it grants the level-up threshold
`def+0x6b5` scaled by row 13 (`0x6cf048+0x1b9`) when the shot's `Data1` is above
1 and subtracts it otherwise, exactly the amount `0x4501b0` compares against.
Slot 3 (`0x4a4a80`) is the one the keeper `Heal` reaches: it clamps the shot's
`Data1` to the target's missing health and adds it (see the spell section
below). Slot 34 (`0x4a6bc0`), shared by the three instant rows, does not change
health itself — it resolves the hit at the target's position (`0x4abb90`) and
marks the shot (`+0x14c`), leaving the follow-up row it names to apply the
effect. Slot 35 (`0x4a6c30`) is `Drain`: it moves `Data1` percent of the
caster's level-scaled health out of the target and into the caster, clamped to
what the target still has. The handler registration at `0x4A4160` writes each
handler's slot id as a separate byte, `index + 1` of its 0x11-byte table row at
`0x690EE0`, which settles the ids: row 3 is `0x4A4A80` (slot 3), row 4
`0x4A4F40` (4), row 5 `0x4A5000` (5), row 10 `0x4A50B0` (10), row 11
`0x4A5100` (11) and row 12 `0x4A5050` (12).

Slot 4 (`0x4A4F40`) is `Increase/Decrease Speed`: it passes the shot's `Data1`
and `Data2` to `0x485010`. `Data1` is the speed percentage,
`speed * Data1 / 100`; `Data2` is the timer in engine turns,
`Data2 * cadence`, stored at `+0x458`. The new speed is clamped up to
`def+0x5B4 >> 2` and down to `cadence << 12` (16384, four tiles a tick);
its timer counts down once a tick and restores the base speed at zero
(`0x48625D`).
The `Increase Speed` and `Descrease Speed` `Shots.kwd` rows both name slot 4.
The creature rows carry both fields: `Slow` has `Data1` 20 and `Data2` 15,
`Haste Creature` and `Imp Haste` 150 and 15, so all three last fifteen game
seconds. Slot 18 (`0x4A57A0`)
is `Raise Dead`: it walks the shot's target cell (`shot+0x130`, via map
vtable `+0x1d4` and chain `0x6d95c8`) for things whose byte `+0x12` is 6 (dead
bodies). For each corpse it calls `0x4AE430(Data1 & 0xff, shot owner
shot+0x28, corpse position +0x1a, &out)`: `0x4AE460` takes a creature slot
from the 448-entry pool, resolves the `Data1` species id (9, Skeleton),
honours the definition's `0x08000000` override, writes the new thing's type
at `+0x36e`, places it with `0x47F730` and increments the count. On success
it sends message 1 via `0x483240`, calls `0x487DB0` with `{0x1000}`, sets
`new_thing+0x3cc = 1`, and notifies the player vtable `+0x388` with event
`0x144`. Every corpse it inspected is then destroyed through its vtable
`+0x20` whether the spawn succeeded or failed. Dead bodies are created with
the neutral owner (`0x6dd5d0`), so `0x4B58C0` returns hostile for a Keeper
caster and the shot picker can select them; the port records this as
`CreatureSpell::RaiseDead` and slots it at the Vampire's level 10. Slot 34
(`0x4A6BC0`) is the impact for `Skeleton Army Shot` (record 54): it reads the
shot's target thing id at `+0x146`, destroys the shot when that id is absent
or resolves to a thing of class 9, otherwise calls `0x4AC0D0(shot,
target+0x1A)` and sets `shot+0x14C = 1`. The shot's collision path then spawns
its follow-up shot 2 `Create Creature` (record `+0xBF` = 2, copied into the
compact definition's `+0x5D` by `0x4A254F`), inheriting the parent's `Data1`,
`Data2`, caster id and target id (`0x4A2609`..`0x4A263D`). Slot 1
(`0x4A46E0` = Create Creature) loops from `shot+0x140` (`Data2`, stamped from
spell record `+0xCC`; 3 for Skeleton Army) and calls `0x4AE430` with the low
byte of `Data1` (`shot+0x13C`, stamped from the spell's `+0xC8` power 9, the
Skeleton species) at arc positions around the target, retrieving
`table[angle]` from `0x6B59E8`/`0x6B61E8`; each spawned creature gets the shot
owner. The
port records this as `CreatureSpell::SkeletonArmy` at the Dark Angel's level
10 and spawns three level-1 Skeletons near the target on the caster's side.
Slot 5 (`0x4A5000`) sets `ArmourTimer` (`+0x442`) straight from `Data1`;
slot 10 (`0x4A50B0`) sets
the invulnerability word `+0x444` to `Data1 * cadence`; slot 11 (`0x4A5100`)
plays the freeze effect and calls `0x4850A0` with `Data1 * cadence`, which
stores that word in `FreezeTimer` (`+0x446`); slot 12 (`0x4A5050`) plays sound
id `0x29` and notifies the player. The `freedkii-kwd` test
`the_impact_handler_slot_names_the_effect` pins the `+0xc7` slots, the `+0xa0`
masks and the six unselected slots.

`Data1` (`+0x13c`) is the shot's damage — the impact subtracts it — and `Data2`
is a second number no damage path reads. Both are dwords, and the thing's
`Data1` comes from the compact definition's `+0x37`, i.e. record `+0x98`.

`FUN_004a1c60(record, facing)` then builds the thing from a slot: the thing's
health at `+0x40` is the slot's `+0x47` (record `+0xbc` of `Shots.kwd`, so a
shot has 1 to 128 there and the Fireball 60), `+0x4f`/`+0x50` take the slot's
`+0x37`/`+0x3b`, and `+0x11d` the slot's `+0x4d`. Every hit, heal and trap in
the game funnels through one function: `FUN_004a98b0(amount, tile, flags)`,
which does `thing->health += amount` with a level-scaled cap on positive
amounts, refuses work on busy, unconscious or immune things, and treats a
negative amount as damage. It has 72 call sites.

## Recovered: how a shot hurts a thing

The collision handler is `FUN_004a2d30`. It reads the compact definition's byte
`+0x6b` (record `+0xc5`) and when it is **7** calls `FUN_004a33f0(hit, tile)`,
the damage. That function is short and its whole body is now read:

* the amount is the shot thing's `+0x13c` (`Data1`), **doubled when `+0x164`
  (`SniperMode`) is set**; nothing happens unless it is positive and the
  target's virtual `+0x34` answers nonzero, the "can be hit" test that a
  creature already dying fails;
* a creature whose word at `+0x444` is nonzero takes nothing. That offset sits
  between `ArmourTimer` (`+0x442`) and `FreezeTimer` (`+0x446`), the third of
  that timer trio, and `CreatureSpells.kwd` row 15 is named `Invulnerable`;
* when the shot definition's byte `+0x51` is 4, the target is a creature, the
  tile definition's dword at `+0x17b` has bit 7 clear, and the creature's
  health is at or under 21% of its level-scaled maximum (`health * 100 /
  max <= 20`), `FUN_00486be0(target, 10, shot owner)` runs before the damage.
  It writes `OnFireCounter` (`+0x45c`) = 10 and `OnFirePlayerId` (`+0x45e`) =
  the shot owner. It is not a Combat Pit yield: the timer block ticks the
  counter down, posts the fire effects when it expires, calls `0x4ab1c0`,
  and clears the owner word; the expiry itself applies no health damage;
* a thing of class 2 whose byte `+0x12b` is `0x4a` has the amount quartered
  when the shot definition's byte `+0x51` is 4 or 6 and zeroed otherwise; any
  other class-2 thing on the impact tile is skipped;
* a thing of class 4 on the impact tile is skipped as well;
* the (possibly reduced) amount goes to `FUN_004a98b0` as `-amount`.

`Data1` is the compact definition's dword `+0x37`, which the copier fills from
`+0x120`, so the shipped damage column is record `+0x98`:

| shot | damage | shot | damage |
| --- | --- | --- | --- |
| Fireball | 50 | Firebomb | 250 |
| Arrow | 100 | `Fire Bomb Explosion` | 250 |
| Guided Bolt | 100 | Cannon Ball | 50 |
| Salamander Spit | 50 | Thunderbolt | 25 |
| Tremor | 64 | Inferno | 100 |
| Create Reaper Shot | 20 | Knives | 0 |

`Knives` is the odd row: it is a solid projectile by the `+0xc5` test and still
carries 0 in `+0x98`. That zero is only the shot definition's default: the
Dark Elf's creature spell (record 18, power 450) overwrites `Data1` at cast
time (`0x490777`), so its impact still passes 450 to `FUN_004a33f0`.

The magic shots carry 0 in `+0xc5` and do not come through the collision
handler: `FUN_004a8c00` walks the line from the shot's start towards its target
in at most sixteen steps, testing each tile and the thing standing on it, and
calls the same `FUN_004a33f0`, so a beam applies `Data1` once per victim. The
step count is `min((length >> 14) + 1, 16)` from the delta the prologue stores
through `this+0x10f`/`+0x113`/`+0x117`, and a zero delta returns 0 at once.
Each step first asks the level's `[+0x200]` whether its point is inside the map
(`0x4fda70` compares the `>>12` tile coordinates with the width at `+0x9e6`
and the height at `+0x9ea`), then, while the shot's `+0x12` is zero, compares
two cell bytes with `4`: the byte at the aim point (`POINT *` in the caller's
`[esp+0x20]`, `0x4a8e69`) and the byte on the step's own tile (`0x4a8e8e`).
Both reads index the map object at `[level+0x9f2]` directly - width at `+8`,
base at `+0x10` - so neither is bounds-checked. With `T` the first, `C` the
second and `B` the inside-map answer, the flag is
`T == 4 ? B : (B == 0 ? 0 : (C != 4))`. Flag 0 stops the beam - `[esp+0x14]`
is set at `0x4a8f0c`, the shot's `[+0x84]` and `[+0x60]` run, and `0x4aa140`
handles the impact. Flag 1 instead reads the tile's `+0x17b` bit 0 and then
the `0x44b4f0` / class `+0x8b` `0x40` test, so a beam also ends on diggable
ground or on a creature carrying that trait.

`FUN_004a98b0` scales the amount by a factor over 128 before adding it. 128 is
the base; `FreezeTimer` (`+0x446`) raises it to 160; `ArmourTimer` (`+0x442`) or
being possessed (`+0x3e5` bit 7) takes 64 off; a further check (`FUN_00487360`)
adds 128; and a Combat Pit fighter (`+0x3e5` bit 15) adds
`word[0x6dda7e] - 128`. The disassembly is `lea edi,[edi+ecx-0x80]`, so the
word joins the running scale rather than replacing it. That word is built by
`0x511451` from `GlobalVariables.kwd` variable 239 (shipped 20, no shipped
level overrides it) as `20 * 128 / 100 = 25`, so the branch adds
`25 - 128 = -103`; with the base, trap and pit terms together the factor
is 153.
Positive amounts are capped by the level-scaled health, and damage is refused
outright while the creature is in hand (`+0x3e5` bit 0), dying (`+0x3e5` bit
21), being dragged (`+0x3c6`, returned by vtable `+0x94` at `0x4ac980`),
invulnerable through its definition, or has no health left to take.

The port applies that scale in `Creature::take_damage_with_flags` and
`Hero::take_damage_with_flags`: base 128, freeze 160, `ArmourTimer` -64, the
possessed bit (`+0x3e5` bit 7) -64, the trap-victim brain message (`0xce`,
`0xfc`, `0xfd`, `0xfe`) +128, and a Combat Pit fighter's additive `25 - 128`.
The factor is clamped at zero, the multiply truncates toward zero and the
result clamps at zero. Each `Creature` mirrors the bit from `World::possessed`
while the spell is active. Definition bit `0x4000` refuses every health change
(Horny alone ships it) and bit `0x400000` refuses damage. The port keeps a
carried creature out of the world and the interface drags tiles rather than
creatures, so the in-hand and being-dragged gates have no reachable spell
state; zero health carries the dying refusal. `Creature::take_shot_damage` and
`Hero::take_shot_damage_with_flags` add the `InvulnerableTimer` refusal and
the element-4 on-fire trigger. Known shot elements are passed for creature
spells, keeper spells and traps; each shot tests the target tile's authored
`Terrain.kwd` code, where the `+0x190` dword copied to the definition at
`+0x17b` leaves bit 7 clear on every row except Water (row 4). The
`+0x402` cap is the same level scaling the port already computes in
`Creature::max_hp`, and a creature already at zero takes nothing more.

The trap victim's test is `FUN_00487360`, twelve bytes of work: it reads the
dword at `creature+0x25d` and answers yes for `0xce`, `0xfc`, `0xfd` and
`0xfe`. That field is an id into the message table at `0x6cd5a8`, not a thing
type. It is the `+0x10` of the sub-object embedded at `creature+0x24d`, and
`FUN_004712f0` indexes the same table the same way, `0x6cd5be + id * 25`,
which is row+6: it rejects an id whose row+6 byte is 1 or whose row+7 byte is
2. The rows are written by the start-up constructors, and `FUN_004712f0`
also compares the id with `0xcf`, `0x104` and `0x105` — values past 255, so
the field is a full dword. The message handler `0x483da0` splits the four:
`0xce` and `0xfc` take its damage tail at `0x484208`, which stamps
`creature+0x4ae` with the
current tick, applies `-(definition+0x61a)` through `0x4a98b0`, calls
`0x491be0(creature, 5, 0, 0)` and sends message `0x3c` to the object at
`creature+0x2a`; `0xfd` and `0xfe` fall through to the ordinary room and
facing path every other id uses. So the predicate groups two damage messages
with two ordinary ones. The ids still have no names, but their rows and
handlers are known now (see the message-table section below). The next probe
is the sub-object's own state setter, the only writer, since no instruction
stores to `[thing+0x25d]` directly.

The reaction helper `0x489760` posts its message, and when accepted starts
action 52 (`0x34`, timer 1, empty bits/target, clears `+0xf0` bit 0) and
raises condition 15. Action 52's handler `0x4913f0` sets `+0xf0` bit 3 and
returns 1 only while current `0x25d` is `0xfc`. The `0xce`/`0xfc` damage tail
`0x484208` applies `-word[record+0x61a]` through `0x4a98b0` (the message
health cost) and calls `0x47bd50`; with current `0xfc` and `+0xf0` bits 1-2
set, that starts action 53 (`0x35`, timer 1) and posts `0xfe`. Damage into a
trap-victim message also runs `0x47bcf0`: with delay `d` from `+0xed0`
scaled at three port ticks an engine turn, variable 181's 25 percent and a
passing `0x45ded0` group-fear ring check, it rewrites the enter stamp to
`start + (sum > delay ? elapsed : adjust)` where `remaining = delay - elapsed`
and `adjust = trunc(remaining * 25 / 100)`. The port mirrors all of that in
`MessageBrain::adjust_trap_enter_tick` and the context damage paths.

The posting sites pin the events even though the names do not. `0xfd` is the
hit reaction: the shot routine posts it to the victim after applying damage
(`0x497def`) unless the creature's current row byte 0 is 1 or `+0x3e5` bit
`0x80` is set, and the same routine skips a creature whose current message is
`0xfd` (`0x497cc5`), so the reaction makes it immune to further hits from that
shot. Both `0xfc` and `0xfd` go through the shared helper `0x489760`, which
posts the id it is given, then starts action 52 with
`0x48e700(creature, 0x34, 1, 0, 0, 0)` and raises condition 15 with
`0x491be0(creature, 0xf, 0, 0)`; its four call sites are `0x46d859`,
`0x497df6` (the hit reaction above), `0x4a621e` and `0x4a6544`. `0xce` is
posted while walking a chain of linked creatures (`0x49b74b`), to each one
whose definition has bit 1 of `+0x686` set. `0xfe` is the failure reaction of
the thing-creation path at `0x47bb7c`: when creating type `0x65` fails after
job `0x35`, the creature gets `0xfe` and its `+0x3ca` is cleared.

The cap itself is a table lookup, not a formula. `FUN_004a98b0` branches on the
creature's Level byte (`+0x402`): level 1 takes the definition's word at
`+0x692` unchanged, and every other level takes
`def+0x692 × word[DAT_006cf048 + 0xe1 + level*2] / 100`, a signed truncating
divide. The same block holds the fear table at `+0xf3` and the threat table at
`+0x105`, and a second, parallel curve on the definition word `+0x6a2` at
`+0x183` is what the creature tick at `0x476600` uses. None of it ships in a file:
the initialiser at `0x4fe54f` clears the block at `0x6dd5d8` (1192 bytes) and
then fills 100s across `+0xd3` to `+0x313`, so every level starts at 100%. The
grid's only writer is trigger action 65 (`0x511972`), which no shipped map
uses, so health is flat across levels as shipped; FreeDKII matches.

Health is also recomputed when the level changes, and the two directions are
not symmetric. The helpers are a pair of fixed-point primitives: `0x43ab00`
is `out = (this << 12) / divisor` (a 64-bit `SHLD`/`SHL` pair feeding `IDIV`,
truncating), and `0x42f650` is `out = (a * b) >> 12`.

The level-**up** helper `0x483630` uses them the way the fraction rule wants.
It gives up at once when the level byte is 10; otherwise it takes the maximum
at the current level (level 1 → `def+0x692`, anything else the `+0xe1` lookup),
shifts it by twelve, does the same to health (`+0x40`), and divides to get
`ratio = floor(health * 4096 / max(L))`. It then increments `+0x402` and reads
the maximum at the **new** level, so `hp' = (ratio * max(L+1)) >> 12`, applied
as a positive delta through the health entrance `0x4a98b0`. Three side effects
ride along: `+0x3ae` grows by whatever `FUN_00483840` returns, a thing of type
`0x349` built from `def+0x6e3` is spawned at the creature's position through
`DAT_0074b100`'s `+0x20` with an effect call (`0x153`) at the same spot, and
when `+0x3e5 & 0x8000` is set and the level has reached
`DAT_006dd9fc._2_1_`, `FUN_00471c10(1, 0)` fires.

The `+0x3ae` gain is shipped data and it is zero. `FUN_00483840` is a one-line
reader, `out = this[+0x797]`, and the caller passes the **definition** pointer
(`0x48376e` loads `ecx` from `creature+0x36f` before the call), so the amount is
`def+0x797`. The copier `FUN_0048a150` fills that from settings block `+0x10e2`
(`0x48bf9a`), and the row filler takes the block word from `Creatures.kwd` row
offset **`0x0cf2`** (`0x55f865`: `mov eax,[ebx+0xcf2]` then
`mov [ebp+0x10e2],eax`). All 44 shipped rows carry 0 there, so levelling gives
no WorkModifier in the campaign for any creature; the port stores the field
with the constructor default 0xCCC and leaves the level-up gain at zero,
matching the shipped rows.

The level-**down** helper `0x4834b0` looks identical but is not: it reads the
old maximum, computes the same ratio, decrements `+0x402`, and then computes
the second maximum from the byte it incremented straight back — that is, from
the **old** level again. The two maxima therefore cancel and the delta it
passes to `0x4a98b0` is zero or a rounding loss of at most one point. So a
demotion in the original never shrinks a creature's health; it leaves it where
it was, above the new maximum, and clears `+0x3fe`. FreeDKII now scales health
on the way up (`Creature::add_xp`) and has no demotion path to disagree about.

Both helpers also bail out when the creature's virtual `+0x28` returns nonzero,
which is the same "is it leaving the dungeon" test the impact code makes before
touching health.

Experience is `+0x3fe` (`ExperiencePoints`), and the function that grants it is
`0x4501b0(amount)`. It reads the threshold for the creature's level from the
definition's `+0x6b5` word, scaled the same way health is: level 1 takes it
raw, anything else multiplies it by `word[DAT_006cf048 + 0x1b9 + level*2] / 100`
(a *second* level table, at `+0x1b9` rather than health's `+0xe1`) and clamps the
result to `0xfffe`. A threshold of zero short-circuits the whole function, so
that creature never gains levels at all.

The rest of the function is one-shot by design:

- a positive grant adds to the counter and, if the total now reaches the
  threshold, calls the level-up helper `0x483630` **once** and then stores 0 in
  `+0x3fe` — the surplus above the threshold is discarded, and one grant can
  never be worth two levels;
- a negative grant subtracts only when the counter can cover it; otherwise the
  counter is zeroed, with no demotion;
- a creature whose flags at `+0x3e5` carry `0x8000` and whose level is already
  at `DAT_006dd9fc._2_1_` is skipped entirely, so that flag marks a kind that
  stops gaining experience at some level.

The threshold is real shipped data. `FUN_0048a150` copies a 0x1939-byte
settings block into the definition one field at a time, each behind its own
"present" dword: `source+0x12fc` to `+0x692` (health), `source+0x130c` to
`+0x69a` (damage), `source+0x12f0` to `+0x6b5` (this threshold), and so on. The
filler at `0x55f1xx..0x55f4xx` fills that block straight from the `Creatures.kwd`
row - `0x0F00` to `0x12f0`, `0x0F04` to `0x12f4`, `0x0F06` to `0x12f6`, `0x0F08`
to `0x12f8`, `0x0F0C` to `0x12fc`, `0x0F1C` to `0x130c` - so the threshold is the
row word at `0x0F00`. All 44 shipped rows carry **3000** there, and the level
multiplier at `+0x1b9` - in the same `0x6dd5d8` block as health's `+0xe1`,
initialised to 100 by `0x4fe54f`, with its only writer being trigger action 65 -
leaves the threshold at 3000 for every level of every creature. Health reads
its `+0xe1` row the same way and is flat for the same reason. An earlier reading of this document tied definition fields
to the row with a fixed 0x87A shift; that shift happens to hold for health and
damage, but the copier re-orders the row, so the shift is retracted - the word it
predicted for `+0x6b5` (`0x0F2F`) is a rate, as are `0x0F5D` and `0x1011`.

Experience sources are much narrower than the port assumed. `0x4501b0` is the
**only** function that adds to `+0x3fe`; the other three writers zero it (the
respawn reset at `0x47f8cf`, and the level-down helper) or seed it from settings
(`0x48acd6`, inside the copier). Damaging or killing a creature never touches
the counter - a negative result strong enough that FreeDKII removed the
damage- and kill-based grants it used to invent, leaving work rooms as the only
source in the port as in the original. Its two callers are:

- `0x457650(amount)`, which caps a grant so it can never overrun a level: if
  `amount + xp` exceeds the threshold it passes exactly `threshold - xp`. Its own
  caller `0x457620` passes `-DAT_006dd98c`, an experience *penalty*, whenever
  `FUN_00472f30()` is not `0xd`, and the cap is what stops a large penalty from
  draining past the level;
- `0x48eb10`, reached through a vtable, which grants the settings word
  `DAT_006dd9e4._2_2_` while `FUN_0044c860()` is nonzero and has an Imp-only
  branch that also touches `+0x3b2` WorkEnhancement.

The *cap* on levelling is shipped data, unlike the amounts:
`TRAINING_ROOM_MAX_EXPERIENCE_LEVEL` (variable id 126) reads 4 in the global
table, so the training room can only teach a creature as far as level 4. Levels
above that come from the combat pit, from experience-granting objects and from
the Increase Level special, which is why the port caps the room and leaves the
pit uncapped.

Both amounts **are** shipped data, in the variable table rather than in code.
`0x6dd9e6` is written by the one-instruction stub at `0x511147` and `0x6dd98c`
by the identical stub at `0x510f43`, and those two stubs are entries 176 and 129
of the `0x511478` jump table — so they serve variable ids 179 and 132. The
shipped table answers both directly:

- id **179** = **8**: eight experience per training tick, the value `0x48eb10`
  passes to `0x457650`;
- id **132** = **0**: the penalty never subtracts anything in the campaign.

No shipped level's action list uses an unknown action type or carries these ids
as parameters, so nothing overrides the global table. FreeDKII now grants the
eight per tick, and the earlier reading that these globals "sit at zero until a
script sets them" was wrong: they sit at the table's values, which the loader
applies at startup like any other scalar.

### Where the global table comes from

The block at `0x6dd5d8` lies beyond `.data`'s raw size, so the image stores no
values there: the section is zero-filled at load and the initialiser at
`0x4fe54f` then writes the defaults (the 32 nine-word tables, then the 32 single
words). The only thing that fills the block from a file is `GlobalVariables.kwd`,
loaded by the level class at `0x537880`: it builds `dir + "GlobalVariables.kwd"`
with `sprintf` (`0x626ce0`) and hands the path to `0x53ee80`, which applies the
records. The name occurs **once** in the image (`0x6aa840`) and is referenced
from **one** place (`0x5378a7`), so there is no second game-only path — the same
table serves the editor and the game.

A level's own `Variables.kld` does not restate the globals. Across the 56 shipped
maps the records carry only script variables (a sample file lists ids 1, 2, 66,
74 and 215), and **no** map sets 126, 132 or 179. The global table's values are
therefore the ones the campaign runs with.

The XP word has exactly one writer in the whole image: `0x511147`, the variable
179 setter (`mov ds:0x6dd9e6,ax`). All ten other references to `0x6dd9e6` are
reads. And the grant is not training-only: nine sibling functions in the
`0x48ebxx..0x48fexx` range — `0x48eb10`, `0x48eec6`, `0x48f1b6`, `0x48f366`,
`0x48f656`, `0x48f7b6`, `0x48f8e6`, `0x48fae6`, `0x48fe16` — each pass the same
word to `0x4501b0`, so one variable sets the experience of every work room that
pays out. Each granter is gated on a terrain-definition flag pair read from
`DAT_006cd1a0[tile terrain] + 0x17b` (bit 0 set, bit 1 clear) for the tile the
action targets, not for the creature's own tile or its room.

### The action table that pays experience

The nine granters are not functions the AI calls by name. They are entries of one
per-action table at `0x6cf088`, and the creature update reaches them through a
single dispatcher:

- `0x48e7d0` is called once per creature from the creature update at `0x481f47`.
  It walks the action list and, for the selected action id, reads
  `entry = 0x6cf088 + id * 0x1d`;
- the entry is 29 bytes: `+0x00` the per-tick handler, `+0x04` an offset added to
  the creature before the handler runs (so the handler's `this` is
  `creature + entry[+0x04]`, and the initialiser leaves it 0 on every entry),
  `+0x08` and `+0x0c` two dwords nothing reads (`+0x08` is always 0, `+0x0c` is
  `-1` exactly on the ids with no handler), `+0x10` the action id (a copy
  of the index), `+0x14` a byte thing/animation type, `+0x15` an int (3 on 36
  entries and 0 on the other 44), `+0x19` a `u16` sound id, `+0x1b` a `u8`
  timed-action duration (0 = untimed) and `+0x1c` a `u8` flag the initialiser
  sets to 1 on all 80 entries;
- the entries that hand out experience are the work actions **1, 2, 4, 5, 7, 8,
  10, 11 and 12** - the handlers listed above. Id 3 is a stub (`0x6172d0`), and
  ids 6 (`0x48f4e0`) and 9 (`0x490890`) grant nothing, so "work" alone does not
  imply experience: the terrain-definition flag decides, per terrain kind.

The initialiser at `0x48ce30` writes every entry field by field - all 80
entries (ids 0..79, `0x00..0x4f`) get all ten fields - so the table is fully
known.
Handlers exist for ids **1..18**, **30, 31, 32, 36, 37, 38, 40, 45, 50, 52, 60
and 61**; every other id has none. A missing handler does not make an entry
blank: the other fields are still written, and duration is nonzero only on ids
0 (1), 20 (8), 25 (4), 33 (8), 34 (8) and 42 (48), all handler-less. The nine
XP actions are exactly the ids listed above. Their `+0x1b` duration byte is
**0**, and no entry that has a handler carries a nonzero one, so 0 means
"untimed", not "instant".

The dispatcher reads that byte as a timeout from the same `+0x3a4` stamp the
cast action waits on: at `0x48e811` it takes `now`, subtracts
`creature+0x3a4`, and clears the action block once the difference is greater
than `entry[+0x1b]` (`0x48e826`). It then calls `entry[+0x00]` with
`ecx = creature + entry[+0x04]` (`0x48e83c`) and keeps the action when the
handler returns nonzero. The untimed path switches on `entry[+0x15] == 3` (`0x48e858`): a handler
that returns 0 sets bit 0 of `creature+0x3ac`, and bit 1 then needs
`entry[+0x14]` nonzero *and* either `creature+0xdc == 0` or the `+0x3ad`
countdown (`0x48e895` region). Only with both bits set does the action
block clear, which is what those two fields are for: `+0x15` selects the
tile-work path, `+0x14` arms its finish.

Each of the nine follows the same two-step shape, and the second step is what
sets the rate. It calls `FUN_0044c860()` first - the `+0x17b` bit 0 / bit 1 test
recovered above, whose decompilation is literally those two masks over
`DAT_006cd1a0[creature[+0x0a]] + 0x17b` - and only then passes the settings word
to `0x4501b0`. After granting it tests the same predicate again and **returns
0** while the tile is still diggable, which sets bit 0 of `+0x3ac`; the block
(and the creature's pay) only resets once the animation gate sets bit 1 and
both bits clear `+0x38c..+0x3ad`. So the grant is **one per action
cycle**, not one per tick: the AI has to re-establish the action before the
creature is paid again. Any fixed tick interval is therefore a stand-in for how
often the original re-issues the action, not for the grant itself.

#### The per-level percentage tables

The damage a creature deals, its maximum health and the experience it needs all
read a per-level percentage from the same settings block:

```text
settings = DAT_006cf048            (set once, to 0x6dd5d8, at 0x4fe595)
damage%  = word[settings + 0x129 + 2 * level]     FUN_00483bc0
health%  = word[settings + 0xe1  + 2 * level]     e.g. 0x407bb5
needed   = word[settings + 0x1b9 + 2 * level]     FUN_004501b0
```

`DAT_006cf048` is a pointer to the block at `0x6dd5d8`; the only other write to
it is a teardown that stores 0 (`0x4fedfa`). All three are nine-word per-level
rows — level 1 is special-cased in each reader (health uses `def + 0x692` at
`0x407b9c`, damage and experience divide by 100) — and `settings + 0xe1`,
`+0x129` and `+0x1b9` are rows 1, 5 and 13 of the grid the block starts at
`+0xCF` (`0x6dd6a7`, indexed as `row + 9*level`).

Every entry of that grid is **100** after the settings object is constructed:
`0x4fe566` walks 32 rows of 18 bytes writing `0x00640064` dwords and a trailing
100. The grid has exactly one writer in the image, `0x511972`:

```text
mov word [6dd6a7 + 2*(record[+0x14] + 9*record[+0x1c])], record[+0x18]
mov eax, 1 / ret 4
```

That is the handler for **global variable 65**, whose descriptor lives at
`0x697960` (id `0x41` at `0x697964`, installed by the initialiser at
`0x50f087`), and it reads the record it is handed: `+0x14` is the stat, `+0x18`
the percentage and `+0x1c` the creature level. `FUN_00515170` is the loader
callback that feeds it: it reads a record id at `+0x10`, bounds it at 241
(`0xf1`), and calls `*(Level + 0x1ed4 + id*16)` with the record pointer. That
callback is installed in the variables-file section table at `0x511ea7` and the
parse itself is driven by `0x562ca0` at `0x511f3f`, so **every id-65 record in
a loaded variables file is applied to the grid**. It is not a trigger action:
no trigger path reaches `0x511960`, and the campaign's largest action id is 51.

The shipped `Data/editor/GlobalVariables.kwd` is therefore not empty of
curves. Its tag-231 record opens
`[608][1][0][0][0x07cf0000][0x018e0608][0x011a2b0a]` and is followed by a
tag-232 block of 9728 bytes: **608 sixteen-byte cells**, each
`[id][stat][value][level]`. 288 of them carry id 65, covering rows 0..31 at
levels 2..10. The three rows the readers care about are:

```text
row 1  health     125 150 175 200 225 250 300 400 600   (levels 2..10)
row 5  damage     105 110 115 120 130 140 150 180 250   (levels 2..10)
row 13 experience 130 180 250 350 470 600 720 850 1000  (levels 2..10)
```

So levelling **does** change the stats in the shipped game: a level-10 creature
has six times the hit points and two and a half times the damage of a level-1
one, and its last level costs 1000 % of the definition's `+0x6b5` instead of
100 %. A level's own `Variables.kld` may override any cell. FreeDKII applies
rows 1, 5 and 13 (`LevelCurves`), including to heroes placed at a level.

Other rows are read the same way (`word[DAT_006cf048 + off + 2*level]`) and
scale other creature statistics:

```text
row 2   +0xf3   definition +0x696 (fear)      FUN_0045df40
row 3   +0x105  definition +0x698 (threat)    FUN_0045d8f0
row 4   +0x117  creature +0x5c4               FUN_0048ca70
row 6   +0x13b  definition +0x69c             FUN_00462b10 (a gold check)
row 16  +0x1ef  definition +0x6b9 (training)  0x475f90, the training tick
row 17  +0x201  definition +0x6bb (research)  0x475ce0, the library tick
row 18  +0x213  definition +0x6bd (manufacturing) 0x475e50, the workshop tick
row 29  +0x2d9  definition +0x626 (scale)     0x4a80fe, 0x487db0
```

FreeDKII applies row 17 as well: a researcher's skill is multiplied by the
level's percentage, so the four kinds that can study bank 125..700 % of one
point a second from level 2 to 10.

Rows 9 (`+0x171`) and 10 (`+0x183`) are also read with a level index, at
`0x4540fb` and `0x47678c`, and both take the same shape as the rows above:
level 1 uses the definition field unchanged, and every other level uses
`def × word[DAT_006cf048 + off + level*2] / 100`, the `0x51eb851f`/`sar 5`
signed divide by 100.

Row 9 scales the **byte** at `+0x66d` — the creature's hunger step — at
`0x4540fb`. The byte comes straight from shipped data: the row filler reads
`Creatures.kwd` `+0xF4E` at `0x55f358` and stores it in settings `+0x133e`
(`0x55f364`), and `0x48a465`..`0x48a46b` copies that to definition `+0x66d`
when the settings flag at `+0x160` is set. The behaviour object's own dump
names the counter it feeds: `+0x4c` is `HungerNeed`, `+0x48` `LastAteTime` and
`+0x50` `LastAttemptedHunger` (`0x689b24`, `0x689b3c`, `0x689b04`, printed at
`0x473f84`..`0x473fbc`). One hunger period adds one step to that counter
(`0x472c05`..`0x472c0d`), the check at `0x45415a` compares the counter with the
level-scaled step, and `FUN_00472a10` is just `HungerNeed += arg`
(`0x472a10`..`0x472a19`), so action 29 `Make Hungry` adding the same step
(`0x492097`) makes a fed creature hungry at once. The routine entered at
`0x454095` (`esi = ecx`, the creature at `this+0x8`) is that check: once the
counter has reached the step, and `[0x6dd620] + this+0x50` is still at or below
what `0x50b3c0` returned for `this+0xc`, it stores that value in `this+0x50`
and calls `0x471c10(this, 0x75, 0)`. `0x471c10` is the routine the level-up
path also calls for its extra action. The shipped byte is 0 for the Imp, the
undead and the Stone Knight, which switches the check off, and runs 1 to 5 for
the rest, highest for the Bile Demon, the Giant and the Unique Bile Demon. The
Prima guide prints the same byte as **Chickens to Fill** — "how many chickens
it takes to give this creature a square meal", with `-` for the creatures that
never eat — and all 31 published values match the shipped column (Bile Demon
and Giant 5, Troll 3, the princes and King Reginald 3, the Imp, the undead,
Horny and the Stone Knight `-`).

Row 10 scales the **word** at `+0x6a2` at `0x47678c`, in the routine entered at
`0x476600` (`esi = ecx`, the creature at `[esi+0x8]` in `ebx`), and clamps the
result to a signed 16-bit range — `0xffff8000` when it falls below, `0x7ffe`
when it reaches the top — before handing it to `0x4b7c90` and adding it to the
dword at `+0xff2` of the object reached through `creature+0x2a`. When the
creature's `+0x3e9` flag has bit 0x10 set, the result is uplifted first by
`([0x6dd978] & 0xffff) + 100` percent.

**`+0x6a2` is the creature's mana contribution.** Three chains meet on it. The
row filler copies the `Creatures.kwd` word at `+0xF18` into settings `+0x1308`
(`0x55f3ec`/`0x55f3f9`, presence flag `+0x13c`), and `0x48b1e0`..`0x48b1ee`
copies that into the definition word `+0x6a2`; all 44 shipped rows hold 250
there, and it is the only column that holds 250 in every row. The definition
attribute setter's id 10 (`0x48c888`) writes the same word. The consumer is the
per-creature tick at `0x476600`, throttled by the byte `+0xaf` (set from
`[0x6dd618]` when the tick runs): it first tops the creature's health up to its
level maximum through `0x4a98b0`, then pays the scaled word to `0x4b7c90` and
`+0xff2`.

That object is the owner player and the pool is mana. `creature+0x2a` is stored
beside the owner id word at `+0x28` (`0x4ab863`/`0x4ab895`, after the lookup at
`0x4b1560`). `0x4b7c90` adds to `player+0x82` and clamps it to
`[0, player+0xfee]`, and `0x5006cd`..`0x5006dd` sets `+0xfee` to the dword at
`0x6dda54` — variable **222** of the table at `0x511478`, the port's
`MAXIMUM_MANA_THRESHOLD` and 200000 in the shipped globals. The dispatch at
`0x510af0` takes `[record+0x10]`, subtracts 3, bounds it at `0xec` and jumps
through the table, so id 222 lands on the setter at `0x51137d`; ids 166 and 167
(the heart's mana) resolve to `0x5110e9` and `0x5110f7` the same way, which
checks the indexing. The mana tick at `0x4b7380` does the same work in bulk: it
sums `+0xfe6`, `+0xfea` and `+0xff2`, clamps the sum to the word at `0x6dda76`
(variable 235), subtracts what `0x4b7a60` reports, scales the remainder by
`player+0x86` and by the difficulty code at `0x74aa3a`, adds it to
`player+0x82`, and clamps to `+0xfee`. It zeroes `+0xff2` and `+0xff6` at
`0x4b73d1`, so those two are the running totals between ticks rather than the
pool itself.

The value is therefore the mana one creature hands its owner on each tick of
that behaviour: 250 per tick at level 1, the row-10 percentage above it, and
`(variable 112 + 100) %` of that when `+0x3e9` bit 4 (`HasBeenConverted`, from
the dump below) is set.

The executable's own player dump names the rest of the chain. The routine at
`0x4b422a`..`0x4b42bd` prints seven fields of the player object through the
format strings at `0x691cc4`, `0x691ca0`, `0x691c7c`, `0x691c60`, `0x691c50`,
`0x691c38` and `0x691c20`:

| player field | name in the dump | role in the tick |
| --- | --- | --- |
| `+0xfe6` | `ManaGainPerSecond` | generation the heart and its kin supply |
| `+0xfea` | `BasicManaPerSecond` | flat income |
| `+0xff2` | `OneShotManaGain` | creature contributions land here |
| `+0xff6` | `OneShotManaLoss` | temporary losses |
| `+0xfda`, `+0xfde` | `MaintainImpManaPerSecond`, `MaintainTrapManaPerSecond` | upkeep |
| `+0xfee` | `MaxMana` | ceiling, variable 222 |

With those names the mana tick at `0x4b7380` reads plainly. `0x4b7a60` sums the
two upkeep terms, the situational drains inside that routine and `+0xff6`; the
tick adds `+0xfea`, `+0xfe6` and `+0xff2` to that sum, clamps the total to the
word at `0x6dda76`, subtracts the upkeep sum again, scales by `player+0x86` (and
the difficulty term at `0x74aa3a`), and hands the result to `0x4b7c90`, which
clamps `player+0x82` to `[0, +0xfee]`. The HUD forecast at `0x4b7a20`, drawn
from `0x42183d`, shows the same total before the subtraction.

That clamp word is **variable 235**, written by its setter `0x51138a`. The
shipped value is 500, so a player's gross mana income is capped at 500 per
iteration of the mana clock; its own field names say "per second", and the tick
runs on the `0x6dd618` cadence. The other new variable is **112**: its setter
`0x510e9f` writes the word `0x6dd978` that `0x4767de` reads, so it is the
percentage a converted creature adds on top of its contribution. Its shipped
value is 0, and `(0 + 100) %` changes nothing, which is why the shipped game
never pays that bonus. No shipped `Variables.kld` in `Data/editor/maps`
overrides either id, so the globals are what every level sees; the
`freedkii-level` test `shipped_mana_variables_are_the_ones_the_tick_reads`
pins both values and the absence of overrides.

Row 9's `+0x66d` is the shipped hunger step (`Creatures.kwd` `+0xF4E`): one
hunger period adds it to `HungerNeed`, the counter must reach it before the
creature wants food, and `Make Hungry` adds it. Row 10's field is identified
too, and FreeDKII applies it: each of the Keeper's creatures pays the shipped
250 scaled by row 10 once a second (`MANA_PER_CREATURE`), and the gross is
capped at variable 235's 500 (`MANA_INCOME_CAP`). The port still has no
per-creature `HungerNeed` counter and no entity for the behaviour tick
itself, so the counter and row 9's level scaling remain its own 0..100 clock;
the shipped byte does decide which kinds never eat and how many chickens a
full meal takes (`CreatureKind::hunger_step`).

The row number is the **attribute id** of the definition-attribute setter
(`FUN_0048c7e0`, table at `0x48c9e4`): row 1 is `+0x692` (health), row 2
`+0x696` (fear), row 3 `+0x698` (threat), row 5 `+0x69a` (damage), row 13
`+0x6b5` (experience threshold). That is why the same three rows the port
models are also the three attributes the game's own scripts could set. FreeDKII
now reads the shipped per-stat fear and threat rows, the id-65 ladders and
the recovered dread/panic loop; a creature's own `fear` field remains only
for old saves while the dread sample lives in `World::dread`.

The grant itself scales the same way: `FUN_004501b0` computes the level's
threshold as `def + 0x6b5` at level 1 and as `def + 0x6b5 * needed / 100`
otherwise, adds the amount, calls the level-up at `0x483630` when the total
reaches it, and then stores **0** back into `+0x3fe` — surplus is discarded and
one call can only ever gain one level. It also returns immediately, adding
nothing, when the creature's `+0x3e5` flag word has bit 15 set and its level has
reached the settings byte at `0x6dd9fc + 2`.

**Where the flag value is.** The gate is a **tile** predicate:
`FUN_0044c860` tests `DAT_006cd1a0[tile+0x0a] + 0x17b` for bit 0 set and bit 1
clear. `tile+0x0a` is the terrain byte the accessors `0x44b910`/`0x44bab0` use.
The array is built by `0x44e7e0` (called from `0x4476e4`), which clears `0x100`
pointers at `0x6cd1a0` and then, per entry, asks the terrain manager `0x6cd19c`
for the kind (vtable `+0x60`) and the 0x1cc-byte definition (vtable `+0x70`). The
work handlers do not pass the creature's own tile: `0x48eb2d..0x48eb4b` takes
`creature+0x38c` (the action block) through the level object's vtable `+0x1d4`,
so the bit is read from the tile being worked.

The value is `Terrain.kwd` row `+0x190`, and the chain is complete.
`Terrain.kwd` opens with tag 110 (`0x6e`), sub-tag 111 (`0x6f`, 28 bytes, 38
entries) and tag 112 (`0x70`, 20976 bytes). Its loader `0x511d70` installs the
tag-110 reader `0x565390` — the dispatcher `0x562ed0` case `0x6e` — with callback
`0x512820` and the level object as data (`0x511ebb`). `0x565390` reads each entry
into `0x736d20` and expands it with `0x565020` before calling the applier
`0x4eb330`. `0x565020` is the row-to-record converter: `row+0x1d6` becomes
`record+0x28e` (the kind), `row+0x190` becomes `record+0x248`, and `record+0xb0`
is set unconditionally, so `0x4eb330`'s `if (*(int *)(record+0xb0) != 0)` guard
always passes and `def+0x17b` receives the row's `+0x190` dword. The 736-byte
record the callback checksums is built by that converter from a 552-byte row.
`0x512820` also copies bits 7 and 8 of the same dword to `level+0x8c2e/0x8c2f`.

In the 38 shipped rows, bit 0 set with bit 1 clear holds for **Rock (kind 2,
`0x00840009`), Gold (6, `0x11840009`) and Reinforced Wall (9, `0x1003286d`)**
only. All room floors have bit 0 clear: most room rows carry `0x30000034`,
Library/Training Room/Prison `0x10000034` and Portal `0x20000034`. The predicate
therefore means "this tile can be dug", and it never pays inside a room.

The same dword pins the two liquid bits the cell writer uses: bit 7 (`0x80`)
is set on Water alone and bit 8 (`0x100`) on Lava alone, which is why
`0x448a40` turns them into the cell codes `1` and `3`.

Bit 1 (`0x2`) is set on seven rows only - 1 Impenetrable Rock (`0x11050043`),
4 Water (`0x11101082`), 5 Lava (`0x11081102`), 7 Gems (`0x1100000b`), 27 Fog
Of War (`0x0000000b`), 30 Edge of Map (`0x01050043`) and 38 Claim Scan
(`0x1000000b`) - and all nine tests of it treat the tile as ground the engine
must not stand on, path over or grow across: `0x44c860`'s dig predicate
requires bit 1 clear, `0x48ef55` loads setting slot 20 (`0x6dd61c`, fed by
variable 20 and shipped as 25) for the impassable case while the passable
path works through `0x436980` and setting slot 7 (`0x6dd5e8`, the
mine-gold power, shipped -300), `0x500b65` skips its accumulator, `0x46ee96` and `0x4ef5b9` set
a flag, and `0x4f699c`/`0x4f6a12`/`0x4f6a7b` stop growing their box. Bit 4
(`0x10`) is set on the 17 room rows (10-26) and on rows 28, 29, 33, 34, 36
and 37, and on nothing else; it is read at `0x4375ce`, `0x44b7f3`,
`0x50d2e4` and `0x512955`. The last three follow the `[vtable+0x70]`
terrain-definition lookup and gate a call to `0x5001c0`, which scans the
level's list at `[level+0x15bc]` for an entry whose `+0x44e` byte equals the
tile's terrain code and returns its `+0x44d` byte; the first sits in a
different function and makes no such call. Bit 4 is therefore the room-floor
marker, not a claim permission: the claim path reads bit 2 instead
(`0x4a7408`).

Once the rows are read by name the remaining bits form a property lattice, not
38 unrelated sets. Rows 10-26 all carry `0x30000034`, except Portal 12
`0x20000034` and Library, Training Room and Prison (15, 16, 20) `0x10000034`.
The markers that separate row groups are:

- `0x8` solid or undiscovered: Rock (2), Gold (6), Gems (7), Reinforced Wall
  (9), Fog Of War (27), Claim Scan (38) - exactly the six rows the two
  placement tests (`0x436d20`, `0x44a662`) reject;
- `0x40` impassable wall: Impenetrable Rock (1), Reinforced Wall (9), Edge of
  Map (30) - the three rows the occupancy test `0x44b8dc` rejects;
- `0x20` claimed: Claimed Path (8), Reinforced Wall (9), every room (10-26),
  Claimed Vault (32), Hero Gate [FrontEnd] (34), Hero Stone Bridge (36) - 22
  rows, and the engine never tests it;
- bits 10-24 are per-row detail: `0x400` on 8 and 35, `0x800` on 9, `0x1000`
  on 4 and 5, `0x2000` on 8, 9 and 35, `0x8000` on 3, 8, 31, 32 and 35,
  `0x10000` on 1, 9 and 30, `0x20000` on 9, `0x40000` on 1, 2, 6 and 30,
  `0x80000` on 5, `0x100000` on 4, `0x800000` on 2, 6 and 33, and `0x1000000`
  on 1, 4, 5, 6, 7 and 30;
- `0x10000000` on 27 rows - all but Rock (2), Portal (12), Fog Of War (27),
  Edge of Map (30) and the hero gates (28, 29, 33-37) - and `0x20000000` on the
  sixteen proper rooms and gates (10-14, 17-19, 21-26, 28, 29).

A strict count of the byte's test sites - a mask on the same `test` line, or a
`test al` immediately after the load - gives: bit 0 (`0x1`) 54 sites, bit 1
(`0x2`) 9, bit 2 (`0x4`) 7, bit 3 (`0x8`) 31, bit 4 (`0x10`) 4, bit 6 (`0x40`)
1, bit 7 (`0x80`) 27 plus 3 combined `0x81` tests, bit 17 (`0x20000`) 1
(`0x44bb46`), bit 19 (`0x80000`) 1 (`0x4eb606`), bit 24 (`0x1000000`) 2
(`0x44155f`, `0x485497`) and bit 29 (`0x20000000`) 28. Bit 5 (`0x20`) and
bits 8, 10-16, 18, 20, 23 and 28 have no test in the image, so the engine
never branches on them directly; the two `0x20` hits an earlier sweep
reported are `[cell+0x9] & 0x20`, not terrain.

What the tested markers do: bit 2 gates the placement path - `0x44ca2f` uses
`[def+0x1ad] >> 1` as a height, `0x4ec2fe` compares `+0x1ab`/`+0x1ad` and the
bytes at `+0x1c4`/`+0x1c5`, `0x4489ff` substitutes the default word
`[0x6dd5d0]` when it is clear, and `0x4a7408` counts one terrain code over a
rectangle. Bit 3 being solid is what the two placement tests reject, and
`0x441529` keeps a `0x2000` status bit set when it is present. Bit 6 being an
impassable wall is what `0x44b8dc` tests - the tile counts as occupied when
the terrain manager's `[+0x21c](x, y, 0)` answers zero. Bit 7 is water (27
tests) and bit 8, lava, has no direct test because the cell writer reads both
as liquid codes. Every other marker is data the engine carries but never
branches on.

The training payout is a creature AI state, not a room object: `0x475f90` reads
the creature at `this+8`, checks the cap in `0x6dd984`, scales definition `+0x6b9`
by level row 16 (`0x6cf048+0x1ef`), and passes the result to `0x457650` →
`0x4501b0`. It does not call `0x44c860`.

The other XP path, `0x4a5550`, is a shot effect. It is slot 7 of the shot
impact-handler table described under "Recovered: the shot definition map"
above; no shipped shot selects that slot, so it never runs.

The training handler is a slot in the creature's job/utility descriptor table,
not a direct call. The table sits at `0x689c10` with 0x40-byte entries filled by the
initialiser `0x4745b0`; entry 13 keeps `0x475ef0` at `+0x04`, `0x475f90` at
`+0x14` and `0x4765d0` at `+0x24`. `FUN_00471e90` calls the `+0x14` slot on each
AI think (`FUN_00471c10` calls `+0x04` on state entry and `+0x24` on exit), and
`FUN_00471e90` itself has one call site, `0x482545` in the creature update
`FUN_00480e40`, gated only by bit 7 of `creature+0x3e5`. `FUN_00480e40` is
referenced only by the code pointer at `0x65e4b0`, a slot of its class vtable,
so the award is once per creature update rather than on a timer of its own.

A level file can override `+0x17b` through the same `0x512820` callback. This
install's `DK2.vol` is a 0-byte stub, so no level override is observable here,
and the retail exe runs only as far as the end of front-end start-up here (see
"Running the retail executable"), so no in-level override was observed. The
shipped `Terrain.kwd` defaults above are the values a level without overrides
runs with.

The rule tables are also not opened by name. The loader class around `0x5370a0`
enumerates `*.kwd` (string at `0x6aa81c`) in the table directory and only
`GlobalVariables.kwd` (`0x6aa840`) is named separately, which is why no
`Rooms.kwd` path string exists in the image. That scan is also why the folder's
**eleven** tables are all rule tables: `EffectElements.kwd` (572 records of 182
bytes) ships beside `Effects.kwd` and holds the spawned effect kinds that the
latter composes.

### The action descriptor table and the property setters

Every script action resolves through a static descriptor table: 20-byte entries,
handler at `+0x8` and id at `+0x4`, filled by the initialiser at
`0x50e860..0x50eaad`. The layout is verified against the one entry the port
already knew: action 66's handler, `0x5119b0`, sits at `0x69797c` with 66 in the
word before it.

The 237-entry table at `0x511478` is a jump table of **variable setters**: the
dispatcher at `0x510af0` reads a variable id from the action at `+0x10` and a
value from `+0x14`, subtracts 3 and jumps (`cmp ecx,0xec; ja default` guards it,
so ids 3..239 are valid). Each target is a one-instruction stub that stores the
value into a dword of the `0x6dd5d8` block and returns 1. In the descriptor table
the same dispatcher is registered for many action ids, so a single generic
action carries the id and value; which ids those actions use was not recovered,
and it does not matter, because the id space is the one `GlobalVariables.kwd`
uses:

- variable **179** stores into `0x6dd9e6`, the experience-per-tick grant;
- variable **132** stores into `0x6dd98c`, the experience penalty.

### What the block actually contains, and what it does not

`0x4fe54f` builds the block in two steps, which pins its layout:

1. `rep stosd` zeroes 298 dwords, `0x6dd5d8..0x6dda7f`;
2. a loop starting at `0x6dd6ab` writes nine words of 100 per iteration,
   stepping `0x12` bytes until `0x6dd8eb` - **32 tables of nine words, all
   100** - while writing one more word of 100 to `0x6dd8eb + 2*i`, 32 of them.

The region is therefore `0x6dd6ab..0x6dd92a`, and the property setters cannot
reach it: the fields they write run `0x6dd5d8..0x6dd6a5` and then resume at
`0x6dd92f..0x6dda71`, the 646-byte gap covering exactly those tables. Health's
array (`+0xe1` = `0x6dd6b9`) and experience's (`+0x1b9` = `0x6dd791`) are twelve
tables apart (216 = 12 x 18), consistent with them being two of the 32 nine-word
tables. Health is row 1: the variable-65 setter's base, `0x6dd6a7 + 2*(stat +
9*level)`, puts stat 1 level 2 at `0x6dd6bd`, exactly where the health reader's
`0x6dd6b9 + 2*2` looks, and the same identity holds at level 10. Every cell
starts at 100, and the only writer afterwards is that setter, reached from the
variables loader (`FUN_00515170`); the base pointer itself is written only
twice in the whole image, to `0x6dd5d8` at startup and to NULL in the shutdown
destructor.

The 32 tables have the dimensions of the shipped creature-stat table, which
strengthens that reading without proving it.

### The shipped creature-stat table

`GlobalVariables.kwd` record id 65 is a 32-by-9 table of level multipliers: one
row per creature stat, one column per level 2..10, with level 1 implicitly 100.
Stat 0 is flat 100 at every level. Stats 1..4 run 125, 150, 175, 200, 225, 250,
300, 400 and then 600, 500, 500, 600 at level 10; stat 5 is the damage row
(105..250), stat 13 the experience row (130..1000), stats 17 and 18 reach 700
and the rest move between 100 and 250. The runtime **does** read it: the
variables loader's section callback `FUN_00515170` dispatches every id-65 record
to `0x511960`, which writes the record's stat, value and level into the settings
grid (see the tables above), and the health, damage and experience readers then
multiply their definition values by rows 1, 5 and 13. FreeDKII parses the table
(`VariablesFile::creature_stats`) and applies those three rows through
`LevelCurves`, matching the loader.

A keeper spell names its shot in `KeeperSpells.kwd`. The table has thirteen
records of 406 bytes, and the byte at `+0xF0` is the only column that lines up
with `Shots.kwd`'s 1-based ids: Thunderbolt 21, Tremor 24, Inferno 15,
OneShotReaper 46, each the shot of that name.

The keeper spell's own amounts are the pairs at `+0xD0`/`+0xD4` and
`+0x114`/`+0x118`, and the cast **overrides the shot's damage with one of
them**. `CPlayer::CastSpell` (`FUN_004b2a40`) asks `FUN_004b1b00` whether the
click named a thing: with none it reads the runtime spell's `+0x42`/`+0x43`
(record `+0xD0`), and with a target it reads `+0x4B`/`+0x4C` (record
`+0x114`). It writes the shot id (`+0x42` or `+0x4B`) as the shot's type and
the amount into both `Data1` (`+0x13c`) and `Data2` (`+0x140`), so what
`FUN_004a33f0` subtracts is the spell's number, not the shot table's.
Thunderbolt is therefore 200 thrown at a creature and 150 on a bare cast;
Tremor and Inferno are cast on the floor and use 5 and 100.

**The targeting rule.** `FUN_004b2a40` delegates the target test to the
session's spell-validation table (`0x6e6e80`, 0x11-byte rows built by
`0x50b3c0`), indexed by the runtime spell's byte `+0x76`. The callbacks read
there — among them `0x50b730`, `0x50b860`, `0x50b8c0`, `0x50b900`,
`0x50b9f0` and `0x50baa0` — test that the named thing exists, is of a
permitted kind, and passes an ownership test: the hostile casters require
another, non-neutral player (`0x50b730`, `0x50b860`, `0x50baa0`), while the
beneficial ones require the caster's own creature. **No callback tests distance,
line of sight, tile visibility or fog.** A keeper spell is therefore limited
by what the Hand can name and by the spell's own target category, not by a
range or a rendered-tile test; the floor-cast spells take the clicked tile.
The untargeted column is a real cast, not a legality path: it is the 150/5/100
tier of the same shot.

Tremor's impact handler (`0x4a6230`, slot 27 of the table at `0x690ee0`)
and Inferno's (`0x4a6550`, slot 30) both read the shot thing's own position
(`+0x1a`) and run the area walk at `0x4a9e20` around it; neither walks the
world's hero list. The port's world-wide Tremor/Inferno damage is therefore
a port policy, recorded as a deviation, until the area radius and its
per-target damage split are recovered.

`FUN_004a33f0` only ever calls `FUN_004a98b0(-amount, ...)`, so a positive
amount cannot heal through the damage path. The cast refuses instead: when
the shot's category byte (`+0x6C`; record `+0xC6`, 3 for `Modify Health`) is 3
and the amount is positive, `FUN_004b2a40` computes the target's level-scaled
health and returns without casting while the target is already at it. That is
`Heal`'s "nothing to mend" guard. Its amount is the same pair — 16000 on a
bare cast, 25000 at a creature — and `Heal` casts `Modify Health` itself
(`KeeperSpells.kwd` `+0xF0` = 4), so the number is added by that row's own
impact handler, slot 3 at `0x4a4a80`, not by the damage path. There it takes
the target's level-scaled maximum health, subtracts the current health to get
the deficit, clamps `Data1` to the deficit, plays the heal effect through
`0x483240` and calls `FUN_004a98b0` with the positive delta. The bar never
overfills, a smaller `Data1` heals exactly that many points, and 25000 fills
any creature. A second branch of the same handler, taken when the shot's
`+0x123` field is `0x2b`, sets the target to five percent of its level-scaled
health instead. `OneShotReaper`'s targeted pair is 0 because the row is
unfinished and the original never offers the spell.

Two rows carry no damage because they name creature effects, not shots.
`Possession` (record 2) names shot 32, `Possess Creature`, whose `+0x98` is 0
and whose effect word at `+0xae` is 102; `Create Imp` (record 4) names shot 2,
`Create Creature`, also 0 damage, and its targeted pair at `+0x114` is
`(1, 4)`. Both records are priced like the rest (500 and 1500 at `+0x11C`),
and the shipped level availability tables grant them: row 2 appears in 91
player records and row 4 in 100. The port casts both without a shot, at the
shipped prices. Possession takes the creature on the clicked tile; Create Imp
puts an Imp on the clicked free floor tile, or beside the heart on a bare
cast. No record states the imp's placement rules or whether the tile must be
claimed, so those are port policy, as is the cast naming a bare tile at all.

## Verified: the creature's runtime fields, from its own dump

`FUN_00488270` (`0x488270`..`0x4894fa`, 4747 bytes) is the executable's own
creature-state printer. It walks one creature and calls
`FUN_00550f00(log, format, value)` once per field: a shipped format string names
the field, and the argument reads a fixed offset in the creature. Both halves are
shipped — the strings are in `.rdata` and the code indexes them — so the pairs are
authority for what lives where.

It names 164 fields. Two of them are dwords of flags and the executable itself
breaks those into bits, so they become two tables after the main one. The width
column is the cast the dump uses.

| offset | width | field |
| --- | --- | --- |
| `+0x235`, `+0x237` | u16 x2 | RoomNode |
| `+0x239`, `+0x23b` | u16 x2 | PlayerTorturedCreatureTypeListNode |
| `+0x23d`, `+0x23f` | u16 x2 | BattleNode |
| `+0x249`, `+0x24b` | u16 x2 | FreeNode (%d,%d) |
| `+0x36e` | u8 | TypeId |
| `+0x379` | u32 | IsInBattleFlag |
| `+0x37d` | u32 | CanLeaveBattleAt |
| `+0x3ae` | u32 | WorkModifier |
| `+0x3b2` | u32 | WorkEnhancement |
| `+0x3b6` | u16 | LairId |
| `+0x3b8` | u16 | RoomId |
| `+0x3ba` | u32 | MovementMode |
| `+0x3be` | u32 | ReloadSpeed |
| `+0x3c2` | u16 | CarryingId |
| `+0x3c4` | u16 | DraggingId |
| `+0x3c6` | u32 | BeingDragged |
| `+0x3ca` | u16 | PrisonOwner |
| `+0x3cc` | u32 | SkipScaleSetting |
| `+0x3d0` | u32 | Idle |
| `+0x3d4` | u16 | ReportingTo |
| `+0x3d6` | u32 | FearlessUntil |
| `+0x3da` | u32 | MovementEnd |
| `+0x3de` | u16 | MyLeadersId |
| `+0x3e0` | u8 | PositionInParty |
| `+0x3e1` | u32 | GetPaid |
| `+0x3ed` | u32 | NextPossessionInfluenceTick |
| `+0x3f1` | u16 | CasinoBigWinnerGameTickRemaining |
| `+0x3f3` | u16 | CasinoBigWinnerWinnings |
| `+0x3f5` | u8 | CasinoBigWinnerSlappedCount |
| `+0x3f6` | u16 | HighPriorityBody |
| `+0x3f8` | u16 | AttackingId |
| `+0x3fa` | u32 | GoldHeld |
| `+0x3fe` | u32 | ExperiencePoints |
| `+0x402` | u8 | Level |
| `+0x403` | u16 | CreatedAtMapX |
| `+0x405` | u16 | CreatedAtMapY |
| `+0x407` | u8 | KillsInCombatPit |
| `+0x408` | u32 | GoodJob |
| `+0x40c` | u16 | GoodAttackPlayerId |
| `+0x40e` | u32 | GoodJobData |
| `+0x412` | u32 | GoodTimeDelay |
| `+0x416` | u8 | PartyId |
| `+0x417` | u8 | WanderRadius |
| `+0x418` | s16 | TriggerRoot |
| `+0x41a` | u32 | TimeLastFiredSpell |
| `+0x426` | u32 | TimeLastUsedMelee |
| `+0x42a` | u32 | RebelDelay |
| `+0x42e` | u16 | RebelTag |
| `+0x430` | u32 | RebelPos |
| `+0x434` | u32 | NumberOfFollowers |
| `+0x438`, `+0x43a` | u16 x2 | AlarmPosition |
| `+0x43c` | u16 | TrapTagId |
| `+0x43e` | u32 | DurationUntilAttemptingAnotherTrapDisarm |
| `+0x442` | u16 | ArmourTimer |
| `+0x444` | u16 | InvulnerableTimer |
| `+0x446` | u16 | FreezeTimer |
| `+0x448` | u16 | ConcealedTimer |
| `+0x44a` | u16 | ChickenTimer |
| `+0x44c` | u16 | ScapegoatTimer |
| `+0x44e` | u16 | InvisibleTimer |
| `+0x450` | u16 | ObedientTimer |
| `+0x452` | u16 | TurncoatTimer |
| `+0x454` | u16 | TurncoatPlayer |
| `+0x456` | u16 | AngrySpecialTimer |
| `+0x458` | u16 | SpeedChangeTimer |
| `+0x45a` | u16 | CreatureAlertTimer |
| `+0x45c` | u16 | OnFireCounter |
| `+0x45e` | u16 | OnFirePlayerId |
| `+0x460` | u16 | LastDroppedCounter |
| `+0x462` | u8 | Flags |
| `+0x463` | u32 | PaymentNeeded |
| `+0x467` | u8 | PaymentAttempts |
| `+0x46b` | u8 | NBloodFootprints |
| `+0x46c` | u8 | NWaterFootprints |
| `+0x46d` | s16 | FlyingHeightModifier |
| `+0x46f` | u16 | MoveFromWorkCounter |
| `+0x471` | u32 | FollowingPossessedDelay |
| `+0x475` | u16 | PossessedCreatureFollowing |
| `+0x477` | u32 | FollowingPossessedPos |
| `+0x47b` | u32 | PossessedNumberOfFollowers |
| `+0x47f` | u8 | PossessedMovementFlags |
| `+0x480` | u16 | ThrownDirection |
| `+0x482` | u32 | DamageFromWallHit |
| `+0x486` | u32 | WallHitFlipIt |
| `+0x48a`, `+0x48e`, `+0x492` | u32 x3 | OldForceVelocity |
| `+0x496` | u16 | SneakingAs |
| `+0x498` | u16 | SkeletonCreationTime |
| `+0x49a` | u16 | HypnotisedCreature |
| `+0x49c` | u16 | HypnotisedPrevOwner |
| `+0x4a6` | u32 | CountDownStartTick |
| `+0x4ae` | u32 | LastSlapTick |
| `+0x4b2` | u32 | PickupTick |
| `+0x4b6` | u32 | LastReactionTime |
| `+0x4ba` | u16 | LastReactionTarget |
| `+0x4bc` | u32 | HornyTick |
| `+0x4c0` | u8 | CurrentElectrocuteArtDescriptorIndex |
| `+0x4c1` | u16 | DrunkenTimer |
| `+0x4c3` | u16 | PossessedTargetTag |
| `+0x4c5` | u32 | PossessedTargetAttackTime |
| `+0x4c9` | u8 | SuckedByInferno |
| `+0x4ca` | u16 | WorkFasterTimer |
| `+0x4cc` | u16 | AttackCreatureHits |
| `+0x4ce` | u16 | NHypnotisedAttacks |
| `+0x4d0` | u16 | SpeedBlurTimer |
| `+0x4d2` | u32 | Scale |
| `+0x4d6` | u16 | LightningTimer |
| `+0x4d8` | u32 | LastHelloTime |
| `+0x4dc` | u16 | ReaperTimer |
| `+0x4de` | u16 | PortalGeneratedFromId |
| `+0x4e0` | u16 | NameIndex |
| `+0x4e2` | u8 | BloodGroupIndex |
| `+0x4e3` | u32 | CasinoBigWinGameTick |
| `+0x4e7` | u16 | CasinoGamblingDuration |
| `+0x4e9` | u16 | TorturedDuration |
| `+0x4eb` | u8 | NotUsed |
| `+0x4ec` | u8 | TriggerRootRepeatCount |
| `+0x4ed` | u32 | GameTickInitialised |

`+0x3e5` is a flag dword, one bit per field:

| bit | field |
| --- | --- |
| 0 | InHand |
| 1 | ContributesToPortalLimit |
| 2 | AttackAbnormalTargets |
| 3 | RebelActive |
| 4 | RebelLeader |
| 5 | DeadBodyOnDestroy |
| 6 | LeaveNoTrace |
| 7 | Possessed |
| 8 | HeldByPossessed |
| 9 | ThrownByPossessed |
| 10 | BeingElectrocuted |
| 11 | VampireIsBat |
| 12 | Creeping |
| 13 | Praying |
| 14 | Leaving |
| 15 | CombatPitFighter |
| 16 | CannotLeaveHealthLoss |
| 17 | IgnoringDoors |
| 18 | IgnoringLockedRegion |
| 19 | CheckingAllDoors |
| 20 | CallToArmsOn |
| 21 | CreatureDying |
| 22..25 | FightProcessCounter |
| 26 | WasLastDroppedOnARoom |
| 27 | ShouldDelayGetUp |
| 28 | FlyingCreatureMovingUp |
| 29 | LeavingLava |
| 30 | SkeletonFromSkeletonArmy |
| 31 | SniperMode |

`+0x3e9` is a flag dword, one bit per field:

| bit | field |
| --- | --- |
| 0 | IsHypnotised |
| 1 | AnimBackwards |
| 2 | CantBeResurrected |
| 3 | InfluencedByPossessed |
| 4 | HasBeenConverted |
| 5 | SkipNextPayment |
| 6 | IsAttackable |
| 7 | DestroysRooms |
| 8 | IsTool |
| 9 | DieInstantly |
| 10 | PlayInstanceAnimation |
| 11 | CasinoGamblingFearless |
| 12 | TortureVoluntary |
| 13 | IsHasted |
| 14 | IsSlowed |
| 16 | IsOneShotReaper |
| 17 | ReaperComplete |
| 18 | Fleeing |

## Verified: `Create Creature`'s fourth parameter is a flag byte

Action 1's handler (`0x50c980`, case 1) unpacks `*param_1` as
`[creature][player][level][flags]`. The flags byte is not a list of attributes:
the case shifts it bit by bit into eight one-argument setters, each of which
flips one bit of the new thing's state.

| flags bit | setter | target |
| --- | --- | --- |
| 0 | `0x486040` and `0x4861c0` | `thing+0x462` bit 0, `thing+0x3e9` bit 7 |
| 2 | `0x486200` | `thing+0x3e9` bit 9 |
| 3 | `0x4860d0` | `thing+0x462` bit 3 |
| 4 | `0x486190` | `thing+0x462` bit 4 |
| 5 | `0x486100` | `thing+0x462` bit 5 |
| 6 | `0x486130` | `thing+0x462` bit 6 |
| 7 | `0x486160` | `thing+0x462` bit 7 |

Bit 1 is not read. The same setters serve the single-flag actions
(`FUN_00486040` is `Set Fight Flag`, action 36), so a created creature can
arrive with authority flags already set. The two `+0x3e9` bits the byte reaches are now
named: bit 7 is `DestroysRooms` and bit 9 is `DieInstantly` in the creature dump
above, so `Create Creature`'s parameter bit 0 sets `DestroysRooms` and its bit 2
sets `DieInstantly`. The meaning of the individual bits is
not established, so the core spawns the creature without them; the comment at
`script_perform` now says that instead of calling the byte an attribute list.

### Bit 0 of `thing+0x462`: what `Set Fight Flag` writes

Action 36's case (`0x49217d`) computes its argument from the record's first
dword, not from a parameter byte: `dec al` / `neg al` / `sbb eax,eax` /
`inc eax` turns only a value of exactly 1 into 1, so the flag is
`params[0] == 1`. `FUN_00486040` then sets or clears bit 0 of the subject
thing's flags byte at `+0x462` (`0x48604e` / `0x486059`) and returns; the
subject is the thing whose trigger tree fired, the same subject actions 20, 35
and 43 act on.

The thing constructor at `0x47faf6` writes the byte's initial `0x09`, so bit
0 and bit 3 are on for every created thing and `Set Fight Flag` is normally a
clear. The only readers found are in the fear/panic routine `FUN_0045df40`:
`0x45e416` continues past its early return when bit 0 is set (or bit 2 of
`+0x3e5`), and `0x45e5b1` skips a long block when it is clear. Both tests sit
in the dread-versus-fear sample that `World::run_dread` stands in for, so the
bit gates that check rather than naming a movement or combat rule of its own;
the values the check then compares are described under the panic notes above.
The port performs the action on a creature or hero subject, writing bit 0 of
its `brain.flags_462` (which the kind-22 handlers read as their fighter flag);
its `run_dread` stand-in still carries its own gate.

## Verified: the definition-attribute setter

`FUN_0048c7e0(attr, value)` is a two-argument setter on a creature
definition (`this` in `ECX`) that switches on the attribute id and writes the
matching definition field. Its only caller is `0x511a4f`, inside the handler
at `0x5119b0`: it takes the definition from a virtual call (`*0xc0`) on the
thing at `[action+0x14]`, then passes `[action+0x18]` as the attribute and
`[action+0x1c]` as the value. That handler is registered as action id 66 in
the descriptor table filled from `0x50f000` on (`0x697974` base, id at `+4`,
handler at `+8`), so the pair is the executable's own "set creature attribute"
action. No shipped script uses a 66, which is why the core never needed it.

The id table, as decompiled:

| id | field | id | field | id | field |
| --- | --- | --- | --- | --- | --- |
| 0 | `+0x648` | 0xc | `+0x787` (byte) | 0x18 | `+0x76c` (byte) |
| 1 | `+0x692` | 0xd | `+0x6b5` | 0x19 | `+0x75c` |
| 2 | `+0x696` | 0xf | `+0x6b7` | 0x1a | `+0x760` |
| 3 | `+0x698` | 0x10 | `+0x6b9` | 0x1b | `+0x764` |
| 4 | `+0x5c4` | 0x11 | `+0x6bb` | 0x1c | `+0x6a6` |
| 5 | `+0x69a` | 0x12 | `+0x6bd` | 0x1d | `+0x626` |
| 6 | `+0x69c` | 0x13 | `+0x6bf` | 0x1e | `+0x77f` |
| 7 | `+0x69e` | 0x14 | `+0x5e0` (byte) | 0x1f | `+0x5c6` |
| 9 | `+0x66d` (byte) | 0x15 | `+0x5b4` | | |
| 10 | `+0x6a2` | 0x16 | `+0x5b8` | | |
| | | 0x17 | `+0x68e` | | |

One of the ids is also traced back to a shipped record field: id `0x13`
(`+0x6bf`) is filled from `Creatures.kwd` `+0xF22` through settings `+0x1312`
(`0x55f61c`..`0x55f629`, then `0x48b678`..`0x48b67f`), and the shipped values
are 200 for most creatures, 5000 for the Dark Angel (row 22) and 500 for its
unique (row 43), and 0 for the Imp, Vampire, Skeleton, Stone Knight and the
unique Skeleton and Vampire. Its only behavioural reader is the graveyard's
decompose meter above, which treats it as each corpse's contribution.

Id `0x1d` (`+0x626`) also has a shipped column: the loader moves record
`+0xFCD` into settings `+0x13bd` (`0x55f82d`..`0x55f839`, presence flag
`+0x220`) and the settings-to-definition copier stores its low word at
`+0x626` (`0x48a222`..`0x48a228`). The value is 12-bit fixed point: `0x1000`
is 1.0 on every row except Prince Tristran, Prince Felix, Prince Balder and
Lord Of The Land (`0x1333`, 1.2), King Reginald (`0x1400`, 1.25) and Horny
(`0x1666`, 1.4). The spawn setup `0x480011`..`0x480064` and the reset
`0x487dd6`..`0x487e2b` scale it by the same per-level table at `game+0x2d9`
(level 1 skips the scaling) and pass it through `0x42f650`, which returns
`(a*b) >> 12`; the result lands at `+0x4` of the record the spawn path fills
(`0x480087`) and at the creature's `+0x48`/`+0x4c` on reset (`0x487e52`).
The port stores the transient `scale` and `scaled_size` fields on
`MessageBrain`, seeds them from the definition, and recomputes them in
the kind-0 `f2` handler with level row 29. What else the size drives is
not established, and the port does not model it.

Ids `0x15`, `0x16` and `0x17` divide the value by `game+0x40` (the level
cadence, 4 in every shipped level) before storing, so they are
per-tick rates rather than totals. `0x11` lands on `+0x6bb`, the research
skill proven above, and `9` lands on `+0x66d`, the hunger step that both
`Make Hungry` (action 29) and the hunger tick scale, and that the row filler
`0x55f358` takes from `Creatures.kwd` `+0xF4E`, so the list is the same field
family the rest of the executable reads rather than a setter-only enum.

The two definition copiers pin five of those ids to shipped
`Creatures.kwd` fields:

| record | block | definition | attribute |
| --- | --- | --- | --- |
| `+0xF0C` | `+0x12fc` | `+0x692` | 1 |
| `+0xF0E` | `+0x12fe` | `+0x694` | — |
| `+0xF10` | `+0x1300` | `+0x696` | 2 |
| `+0xF12` | `+0x1302` | `+0x698` | 3 |
| `+0xF1C` | `+0x130c` | `+0x69a` | 5 |
| `+0xF1E` | `+0x130e` | `+0x69c` | 6 |

(`0x55f213..0x55f284` load the record words, `0x48a239..0x48a2d0` store them
into the definition behind their flags`.)` `+0xF0C` is the health the core
already reads and `+0xF1C` the pay it already reads, so attributes 1 and 5 are
health and pay. Attribute 3 — record `+0xF12` to definition `+0x698` — is
**threat**: the DK2 stat tables printed in the game's lifetime quote Threat 120
for the Bile Demon and 213 for the Black Knight, and no other even offset of
the record holds both numbers (the shipped ladder runs Imp 2 to Horny 560).
`+0xF0E` has no attribute id in the setter's jump table; it is the eating
heal, **health per chicken**, covered in the fear and health section above.
Attribute 2 — record `+0xF10` to `+0x696` — is **fear** (the section on fear,
threat and dread above has the proof), and attribute 6 — `+0xF1E` to `+0x69c`
— is still unnamed: no attribute-name list survives in the executable or in
`Data/Text`, so the core keeps its own numbers for armour and the rest rather
than guess from the id order. Threat is consumed by `FUN_0045d8f0`, which
broadcasts a creature's level-scaled threat to its neighbours as dread.

## Recovered: the `PSFB` sprite-sheet loader

Two routines read the magic. `0x5ac6f0` is only a probe: it opens the file
through the resource vtable (`+0x18` size, `+0x10` seek, `+0x14` tell, `+0x8`
read), demands at least four bytes, reads the first dword and returns true only
for `"PSFB"`. `0x5ac780` is the loader, and it settles the entry layout the
port documents:

```text
+0x04  u32  frame count n
+0x08  8 * n  { u16 width, u16 height, u32 offset }   offset from file start
```

After reading the whole file it records the table pointer (`buffer + 8`) at
`+0xc`, the count at `+0x10` and the file size at `+0x8`/`+0x14`, then walks
the table in place (`0x5ac833`..`0x5ac864`). Each 8-byte entry is rewritten to
`{ u32 buffer + offset, u32 height << 16 | width }`, so the in-memory form is
a pointer plus packed height/width and the offsets are relative to the buffer,
not the entry. The walk trusts the offsets; the engine does not range-check
them here, and the port's own bounds checks are what reject a bad sheet.

No palette is read, stored, or passed in: the decoded bytes stay palette
indices, and the loader has no colour-table argument. The table therefore
belongs to the draw path, which is still unfound (see open question 2 in
`PORTING.md`). The frame RLE the port decodes is untouched by this routine; it
only fixes up the table.

## Camera paths (`Paths.WAD`)

The `EnginePath%d.kcs` format string lives at `0x688364` and is reached from
`0x443360` in the path starter `0x4432f0`: `sprintf("EnginePath%d.kcs", id)`,
then `0x445ce0` loads it. That loader reads the `u32` count at `+0`, skips the
16-byte header, allocates four per-frame tracks and copies each 56-byte
keyframe into: positions (`(x, y, z)`), a rotation (nine floats, transposed
and with the y/z signs flipped), a field of view and a distance scalar.

Playback is the state case at `0x444efd`. Each update computes
`elapsed_ms * 0.03` (`0x65e128`), floors it into the frame counter at `+0xec6`,
adds the remainder to the fraction at `+0xeca`, and rolls the fraction at 1.0
(`0x65e12c`/`0x65e130`). A path therefore runs at 30 keyframes per second.
When the counter reaches `count - 1` it calls `0x446620`, which sets the final
camera from the last keyframe, copies the return state at `+0xed2` into
`+0xda8`, and resets the counter at `+0xec6` to zero (`0x446827`). The
restored state is the **previous** controller state: entering state 0x12 goes
through the transition table case at `0x4436d5`, which stores the outgoing
state in `+0xed2`. The end routine never tests the `once` bit 5; it branches
on bit 3 (finish the last frame) and bit 4 (recentre), then restores the
recorded state. Bit 5 is read only by the busy query at `0x443ae0`, so there
is no automatic loop. The start routine `0x4432f0` compares the path id
with 50 and 100 and starts ids 50..99 on keyframe 7 (`0x4433d6`); every path
starts with fraction `0.5` at `+0xeca` (`0x4433f2`).

The sampler `0x58e401` (and the front-end copy at `0x446f4c`) reads frame `i`
and `i + 1`, adds the action-point offsets at `+0xeb2`/`+0xeb6`, mixes the two
positions with `0x41ad40` by the fraction, slerps the two rotations, and mixes
their fields of view. `0x446620` converts the position with `4096` (12.12
fixed point), mirrors z as `1 - z` (`0x65e12c`) and writes x, y, `1 - z` in
that order, so the file's y is the ground plane and its z is height. The
field of view reaches the lens as `viewport_width / (2 * tan(fov / 2))`
(`0x58e5a4`, `0x746d4c`). The second scalar is multiplied by 500 and
floored/clamped to 8 at `0x44670f`, then stored as a 12.12 distance.

`0x4432f0` also passes two doubles to the path object; the loader code shows
`fild` + `fsub -0.5` (`0x65e120`), so the path's coordinates are offsets from
the action point's centre plus half a tile. That is the mapping the GUI uses.

## Recovered: wall health and the creature spell rows

The map keeps a wall's remaining health in the word at tile `+6`. The terrain
loader `0x565020` copies the `Terrain.kwd` record's `+0x1FF` word into the
terrain definition's `+0x2B7` at `0x56504f`, and `FUN_0044bab0` subtracts a
signed amount from the tile word, clamps a negative result at zero, clamps an
addition at `0x7D00`, and on zero reads the collapse byte at `+0x1DA` to decide
what the tile becomes. In the shipped rows Rock, Gold and Dirt carry 660,
Gems 100 and Reinforced Wall 900; the Dig action and Destroy Walls both arrive
through this same function.

The `CreatureSpells.kwd` copier `FUN_005608a0` maps each 266-byte record: the
spell id byte at `+0xE6` (1 to 39), the power dword at `+0xC8`, the
category at `+0xCC`, the buff kind at `+0xEE`, and the shot and impact slots
near `+0xDA` (see "A creature spell's number is its own power" below). The record has no creature field, and no creature list in
`Creatures.kwd` was found; for 27 of the 39 rows the name begins with the
caster's name. FreeDKII therefore links only the named rows (Warlock, Dark
Elf, Mistress, Salamander, Dark Angel) and documents its caster policy in
`PORTING.md`.

## Recovered: the engine's own creature spell selection

A creature does not pick from `CreatureSpells.kwd` directly. At `0x459f17` a
loop over `ebx < 3` calls `0x48c160(player, ebx)` to read one of the player's
three creature-spell rows — 19-byte records at `player+0x5e1`, with the live
count in `player+0x789` — and selects one like this:

- skip the row when its `+0` spell id is zero (an unused slot);
- skip it when its `+1` minimum creature level is greater than the caster's
  level at `creature+0x402`;
- skip it when bit 0 of the spell definition's `+0x27` byte is clear, read
  through the game vtable's `+0xe8` and indexed by the spell id;
- otherwise remember the row's index at `creature+0x398` and keep going, so
  when two rows qualify the **last** one is the spell the creature casts.

The row loader `0x48a150` converts the shipped 12.12 cooldown at source
`+0x10` into engine turns once: `source * cadence >> 12`, stored as the dword
at row `+2`. Action 16 then waits that many turns, so the wait is floored
before conversion, not rounded up in port ticks.

Each slot also has a repeat gate at `0x484d40(creature, def, slot)`. It calls
`0x48c160` for the slot row, refuses when the spell id is zero, maps the id
through `game+0xe8`, and reads `TimeLastFiredSpell` at
`creature+0x41a+4*slot`. A zero timestamp passes immediately; otherwise it
calls `0x436980` for the live `WorkModifier + WorkEnhancement`, maps the
definition through `0x4ec680`, and computes
`delay = (rec[0x2d] << 12) / work` in engine turns. It passes only when
`now > last + delay` (clock `0x50b3c0`). `0x4ec4a0` builds `rec[0x2d]` from
the row's `+0xEA` word as `+0xEA * cadence >> 12`; for Warlock Fireball that
is 20 turns, so at work factor `0xCCC` the gate is
`(20 << 12) / 3276 = 25`, or 75 port ticks. The caster routine stamps
`+0x41a+4*slot` with the current clock at `0x508f19`, including its immediate
`0x20`/`0x40` branches and the no-target fallthrough; the action-16 start is
separately gated by the same check.

The whole choice is skipped when the caller's flag is set and the player's
`+0x67e` byte is not 4. The cast itself is `0x490550`, the per-tick handler of
creature action ids 16 and 31 (see "What the creature-spell cast action
targets" below): it waits until `now > creature+0x3a4 + row[+2]` (the row's
turn cooldown), and a shot is spawned through `0x4ae830(game+8, ...)` from
the row's muzzle offset at
`+6/+0xA/+0xE` (12.12 fixed point) rotated by the creature's facing at
`+0xf3` with the sin/cos tables at `0x6b59e8` and `0x6b61e8`. The shot carries
`Data1`/`Data2` from the shot definition's `+0x1f`/`+0x23`, the caster's
`CastByThingId` and the target at `+0x146`; a row whose definition's `+0x44`
is zero logs "Creature Spell %d has no Shot Type associated"
(`0x6902ec`, code at `0x490631`) instead.

The definition behind `+0xe8` is recovered. `0x6cfee0` is the game object:
`0x4ac5a6` stores the game pointer there when a game is set up and `0x4acba4`
clears it on teardown, and the game's vtable is `0x65f31c`. Its `+0xe8` slot is
`0x5029e0`, a descending search over a table of **70-byte spell definitions**
at `game+0x1614` (count at `game+0x161c`), keyed by the 1-based id byte at
record `+0x43`. `0x4ec440` builds each definition from the 0x140-byte object of
`FUN_005608a0`: the definition's `+0x27` dword is copied from the object's
`+0x124`, which the copier ORs from the `CreatureSpells.kwd` record dword at
`+0xD4`. All 39 shipped rows set bit 0 of that dword (`0x101`, `0x109`,
`0x104`, `0x84`, `0x102`, `0x122`, `0x142`), so the selection's `+0x27` test is
a static "definition valid" marker and never drops a shipped spell; the only
real gates are a nonzero row id and the minimum creature level. The source of
the three rows themselves is recovered below.

## What the creature-spell cast action targets

`0x490550` is never called directly. The initialiser registers it as the `+0x00`
handler of creature action id **16** (`0x6cf258`) and id **31** (`0x6cf40b`),
and the dispatcher calls it once per tick while the creature's action id
(`creature+0x3a8`) is one of those. Everything the cast needs is already on the
creature:

- the slot index is `creature+0x398`; `0x48c160` maps it to a row of the
  three-entry table, and the handler re-walks the table (`settings+0x789` is the
  entry count) only to find the row whose id byte matches, so a slot that names
  no row casts nothing;
- the target is `word [creature+0x39c]`. It must exist in the thing table
  (`0x6d85c8[id]` nonzero, pointer at `0x6d95c8 + 4*id`), and a thing whose
  `+0x12` dword is **9** is refused (`0x4906fd`, `0x490712`). That same id is
  then copied to the shot's `+0x146` `TargetThing`, and the caster's own id
  (`creature+0x4`) to `+0x144`;
- the cooldown gate is `now > creature+0x3a4 + row[+2]` (`0x50b3c0` supplies
  `now`), bypassed entirely when bit **0x80** of `creature+0x3e5` is set
  (`0x4905bb`). The action starter `0x48e430` stamps `+0x3a4` with `now`
  (`0x48e64c`), so the wait is measured from when the action was issued, not
  from the previous shot;
- the definition's `+0x44` shot type must be nonzero, else the handler logs
  `"Creature Spell %d has no Shot Type associated"` (`0x6902ec`) and returns
  0, so no shot spawns and the action ends. The read is `0x49062d`, after
  `[+0xe8]` has mapped the slot's spell id to its record. `+0x44` is a byte of
  the 70-byte (`0x46`) runtime spell record - array at `settings+0x1614`, count
  at `+0x161c`, spell id at `+0x43` - and   the record loader `FUN_004ec440` fills it from byte `+0x137` of its source row,
  guarded by the row's `+0x30` presence word (`0x4ec612`..`0x4ec61f`). That
  source row is the `CreatureSpells.kwd` record itself: `FUN_005608a0` copies it
  into a `0x15A`-byte object at `+0x50`, so `+0x50 + 0x10A = 0x15A`, and maps
  row `+0xE6` (spell id) to object `+0x136` and row **`+0xE7`** to object
  `+0x137` (`0x5609a3`). The Shot Type column is therefore the byte directly
  after the spell id, and every shipped row may be read from it: `Warlock
  Fireball` 1, `Mistress Freeze` 8, `Mistress Lightning` 30, `Dark Elf Arrow`
  12, `Warlock Heal Creature` 53, `Mistress Hail Storm` 37, `Salamander Spit`
  47. The only zero is `Imp Teleport` (row 36), the one spell the handler's
  `+0x44` test refuses. A spell that casts through action 16
  cannot do anything without one, and the beneficial rows have no other path
  (see the flag table above), so a shipped heal carries a shot type just as a
  Fireball does - which is why the port models a heal as a shot whose impact
  delivers the heal.

### A creature spell's number is its own power, not the shot's damage

The shot definition does not decide what a creature spell does. The chain is
three copies long, and each link is visible in the executable:

1. `FUN_005608a0` copies the `CreatureSpells.kwd` record's `+0xC8` dword to
   its object's `+0x118` (`0x5609b2`).
2. The spell-record builder `FUN_004ec440` copies that to the 70-byte spell
   record's `+0x1F` (`0x4ec62f`), guarded by the row's `+0x34` presence word.
3. At the cast, `0x490550` writes `[record+0x1f]` and `[record+0x23]` into the
   spawned shot's `+0x13C` (`Data1`) and `+0x140` (`Data2`) — the store is at
   `0x490777`, after `0x4ae830` has returned the new shot.

So the shot's own `Data1` (`Shots.kwd +0xB4`), and its `+0x98` damage, are
overwritten before the impact. What the impact applies is `-Data1`: the generic
impact path passes the negated field to the health entrance `0x4a33f0`, and the
effect handlers read the same field as their magnitude — the freeze handler
multiplies it by the cadence into the freeze timer, and the Drain handler reads
it as a percentage of the caster's health. The field is therefore the spell's
effect size: Fireball 300, Firebomb 600, Lightning 300, Guided Bolt 300, Arrow
300, Knives 450, Salamander Fireball 225, Dark Angel Firebomb 600,
Salamander Spit 150, Disruption 990, Reaper Fireball 300, Drain 25 (percent),
Heal Creature 1000.

Two consequences the port follows:

- a creature spell never deals its `Shots.kwd` row's `+0x98` (50/250/25/100);
  only the two Hail Storm rows are ambiguous, because their `+0xC8` is 10 and 12
  while the cloud they spawn fires instant-hit shots whose row carries 25, so
  the port keeps 25 and says so;
- `Heal Creature` mends by 1000, clamped at the target's maximum, not to full;
- `Freeze` multiplies its power by the cadence (`ds:0x6dd618`, 4) into the
  creature's freeze timer, so the Mistress's 10 is 40 turns — ten game seconds
  at four turns a second — and the Fairy row's 15 would be fifteen.

The same handler freezes for a *trap*. Its path reads `Data1` off the shot
(`[shot+0x13C]`, `0x4A5150`), and the trap fire routine `0x49F000` overwrites
that field from the trap definition after it spawns the shot: `[def+0x7C]` to
`[shot+0x13C]` and `[def+0x80]` to `[shot+0x140]` (`0x49F142`..`0x49F15B`). So a
trap's shot carries no data of its own — `Shots.kwd` `+0xB4`, the column the
shared shot constructor `0x4A1C60` copies into `Data1`, is zero on all eleven
trap rows — and the freeze lasts the value the trap definition holds there. The
`Freeze Trap Shot` row's damage column is **12** and that is the number the port
uses for the blast and for the freeze, so the trap holds an intruder for 48
turns, twelve game seconds. Where the definition's `+0x7C` is filled is not yet
traced past the definition copier (`0x565C25`.. copies its source block's
`+0x38` to `+0x7C`); the port takes the number from the shot row the trap
names, which is the only shipped column that carries it.

Trap shots are not casts: they carry `+0xB4` = 0, so a trap's effect duration
must come from somewhere else — unfound at the time of writing.

The dispatcher reads the handler's return in the opposite way one might guess: a
**nonzero** result keeps the action alive (`0x48e962` jumps to the epilogue),
**zero** clears the whole action block (`0x48e90f`). The cooldown gate returns 1,
so a waiting caster keeps its action; a shot that spawns returns 0, ending it.

`+0x39c` comes from the action starter's own argument: in `0x48e430` the argument
at `[esp+0x3c]` is stored to `+0x39c` beside the action id at `+0x3a8`. Who
chooses it is recovered below.

## Who starts creature action 16, and what it aims at

The caster's own spell routine starts the action at `0x508e21`, once its picker
has produced a thing id:

```text
508e07  cmp  WORD PTR [ebp-0x14],0      ; the picker's answer
508e0c  je   0x508e2d                   ; no target: point, action 15
508e11  push 0                          ; arg4
508e15  mov  eax,[ebp-0x14]
508e18  and  eax,0xffff                 ; thing id
508e1f  push eax                        ; arg3 = the shot's target
508e20  push ebx                        ; arg2 = slot index
508e21  push 0x10                       ; arg1 = action 16
508e23  call 0x48e430
```

`0x48e430` is `ret 0x10` and stores its four arguments as the action state: the
id to `+0x3a8` (`0x48e633`), the slot to `+0x398` (`0x48e65c`), the thing id to
`+0x39c` (`0x48e656`), the fourth to `+0x3a0` (`0x48e662`), and `now` to
`+0x3a4` (`0x48e64c`). So the thing the cast handler later fires at is exactly
the caller's third argument.

That argument is the spell picker's answer, not a choice of the cast handler:
`0x508c8d` calls `[edx+0x334]` on the object at `[ebp-0x10]` (the spell system
the routine was handed), passing the creature, the muzzle point and facing
angles it just fetched through `[+0x338]` (`0x508bb4`..`0x508bc5`), and bit 2
of the spell record's `+0x27`, and stores the returned 16-bit id at
`[ebp-0x14]` (`0x508c96`). The same object's `[edx+0xe8]` (`0x508c4e`) maps the slot's spell
id to the spell record; the `+0x27` dword it tests is the `CreatureSpells.kwd`
record's `+0xD4` value, the same one the slot choice tests:

- bit `0x04` becomes the picker's fourth argument (`0x508c78`-`0x508c84`);
- bit `0x20` diverts to a separate path (`0x508ce7`) that builds a vector and
  calls `0x4bc240(player, 5, &position, &room, 0)` to find the owner's nearest
  kind-5 Dungeon Heart room, then builds the room centre point, posts events
  `0x141`/`0x142` and moves the creature with `0x4ac0d0`; it never reaches
  action 16;
- bit `0x40` applies the effect at once instead: `0x508dda` passes
  `[record+0x1f]` and `[record+0x23]` to `0x485010`, and when
  `[record+0x1f] > 100` stores it in `creature+0x4d0` (`0x508df5`); both
  immediate paths converge on the `0x508f19` repeat-clock stamp;
- bit `0x80` overwrites the picker's answer with the caster's own id
  (`0x508c9f`-`0x508ca3`: `+0x39c` becomes `creature+0x4`), which is how the
  invisibility spells target their caster.

Only the Imp's two shipped rows carry `0x20` and `0x40` (`Imp Teleport` `0x122`,
`Imp Haste` `0x142`), and the two `0x84` rows (`Thief Invisible`, `Rogue
Invisible`) carry `0x80`; every other row, including `Warlock Heal Creature`
(`0x104`), is a plain action-16 cast, so a heal is a shot like a Fireball and
its effect arrives with the shot's impact. With no target the routine jumps to
`0x508e2d`, which builds a direction point from the caster and starts action
15 at `0x508efd` unless shot type `record+0x44` is `0x1e`, which skips that
start; the action-16 starter at `0x508e23` is not reached. What the picker
itself weighs is recovered in the next section.

## Recovered: what the spell target picker weighs

`[edx+0x334]` is slot `0x334` of the spell system's class vtable at `0x65f31c`
(229 slots; the neighbours `+0x330` and `+0x338` are `0x508f80` and
`0x5098a0`), so the picker is `FUN_00509080`. It takes four arguments -
`(creature, casterPos, facing, beneficial)` - and returns a 16-bit thing id,
or 0 when nothing qualifies. The third argument is **not a position**: it is a
pair of 16-bit angles at `[arg+0]` and `[arg+2]`.

It measures neither distance nor health nor threat. It builds one facing from
those two angles with the sin/cos tables (`DAT_006b61e8`, `DAT_006b59e8`):
`(sin a0, -cos a0, -cos a2)`, normalised to 12.12 at `0x50913d`..`0x50918f`.
Then it scores every candidate by how far **in front** of that facing it lies:

- `score = 0x1000 - dot(toTarget, facing)` in 12-bit units, so 0 is dead ahead
  and lower is better;
- the scan starts from `DAT_006dd9f6 * 0x800 / 0x168` (`0x5090a1`..`0x5090c5`).
  `DAT_006dd9f6` is set from `GlobalVariables.kwd` record 187 by the setter at
  `0x5111b1`, and the shipped row carries **45**, so the seed is 256 of 4096: a
  candidate must beat `0x1000 - 256 = 0xC00` of alignment, which is about
  twenty degrees either side of the facing;
- the best score wins, so the picker returns the most nearly straight-ahead
  eligible thing, not the nearest and not the strongest.

Eligibility, as the scan applies it:

- it walks the map's per-thing list at `+0x7a`, then the three lists at `+0x6`,
  `+0xc` and `+0xe`, and a `+0xa`-rooted list restricted to things whose byte
  at `+0x12b` is `'^'`;
- two squared-distance gates bound the search in 12.12 tile units: `0x5b000`
  on the wide lists (91 tile-squared, about 9.5 tiles) and the tighter
  `0x31000` (49, exactly 7);
- a tile-bit test on the map cell under the thing, `thing+0x108 == 0`, and
  `thing+0x10b & 0x30 == 0` drop things that cannot be targeted at all;
- `FUN_004b58c0(id)` decides friend or foe, and its answer is **inverted when
  `beneficial` is set** - that argument is bit 2 of the spell record's `+0x27`,
  the `0x04` of the shipped flag words - so a hostile spell skips its own side
  and a beneficial one skips the enemy;
- `FUN_0050a480(param_3, param_2, &pos)` is a bearing gate, not a path test:
  it takes the direction from `param_2` to the candidate (`0x6500d4`), folds it
  into the facing by a half turn and accepts only `facing - 0x155 .. facing +
  0x155` of the 2048-unit circle, about sixty degrees either side
  (`0x50a4bd`..`0x50a4ef`).
- `FUN_00449e70(from, &pos, 0, 1)` walks the cells between the two 16.16 points
  with a DDA and asks `FUN_00449d20` about each. That query reads a second,
  byte-per-cell map the level keeps beside its 16-byte cell table, at
  `[level+0x18] + 4` (width `+4`, height `+8`, one byte per cell at `+0xc`).
  Bit `0x8` of the low nibble is the cell's "blocks the walk" flag and is
  tested first (`test byte[cell],0x8`, `0x449d43`), before any thing is looked
  at. The low nibble is a small code rather than a set of independent flags:
  the tile writer `0x448a40` picks 0, `8` (`[thing+0x17b] & 1`), `1` (bit 7) or
  `3` (bit 8) and stores it (`0x448a83`, `0x448a9b`), and the creature hook
  `0x49d590` ors on `0x4` when the class trait byte has `0x40` or
  `[creature+0x110]` is set, then `0x2` when the tile cell's `+0xb` bit 0 is
  set (`0x449b50`). The shipped terrain table pins the two codes the tile
  writer adds: bit 7 (`0x80`) is set only on `Terrain.kwd` row 4, Water, and
  bit 8 (`0x100`) only on row 5, Lava, so `1` marks a water cell and `3` a
  lava cell. Neither they nor the `0x2`/`0x4` the creature hook ors on change
  the walk: every indexed byte test in the image masks `0x8` (17 sites), the
  occupancy accessor `0x4c7b60` masks `0xf0`, the pathing notification
  `0x4c4970` applies no mask, and the only whole-byte comparison is an
  equality with `4` in the magic-shot line walker `FUN_004a8c00` (`0x4a8e69`,
  `0x4a8e8e`; its callers are `0x482715`, `0x492ee7` and `0x4a231e`). The byte
  map also keeps a raw cell lookup: its initialiser `0x4c7230` registers
  `0x4c77f0` through `0x4c8900`, which stores the function and the map in the
  globals at `0x6d8490`/`0x6d84a0`, and the code around
  `0x4c9765`..`0x4c9c8e` calls that pair and passes the byte on to a helper at
  `[0x6935c0]`. The `0x4c780f` load reported earlier as a callerless getter is
  the body of `0x4c77f0`, just past its virtual `+0x1fc` in-map test, not a
  function of its own. So `0x1`..`0x4` of the low nibble never
  change the walk; only `0x8` does. The high nibble is the
  occupant's owner number: `FUN_004a75f0` reads `[[thing+0x2a]+0x1000]` into a
  comparison with a player index (`0x4a760a`..`0x4a7617`), and `+0x2a` is the
  owner pointer kept beside the owner id at `+0x28` - `0x4ab7a0` stores both
  from a 16-bit id looked up in the table at `0x6d95c8`, and `0x4ab8b0` clears
  both. That id resolves to one of the seven player records the player list
  constructor `0x4b80f0` allocates (7 x `0x1029` bytes at `[list+0xa]`, `0x7123`
  bytes in all, the count 7 in the block's header), and the same
  constructor writes the 1-based player number into `+0x1000` of each record
  (`0x4b8192`), so 0 is the only value that means unowned. A creature writes
  that same byte shifted up by four bits, so the nibble doubles as the occupant
  test: `0x4c7b60` returns `(byte & 0xf0) != 0`, and `0x44b430` (the
  "creature at (x, y)" lookup) and the area scan `0x4490c0` both answer
  "nothing here" without reading the thing chain when it is zero. The resting
  `8` the level constructor leaves has a zero high nibble, so an empty cell
  reads as unoccupied. Neither field is a `.kld` column - the shipped maps
  write only 1..7 into the tile flag byte, so bit `0x8` is never set in the
  file - which makes the map runtime state. It is written through two setters on that object:
  `0x4c7a70`, which stores and then notifies `0x4c4970` so the pathing map can
  follow, and `0x4c7ab0`, which stores silently; `0x4c7980` allocates the byte
  array and zeroes it. Three callers supply every byte. The level constructor
  `0x447fa0` writes `8` into every cell (`0x447ffa`) before anything is
  carved, so "blocks the walk" is the resting state. Placing a map thing
  rewrites the byte from the thing's `+0x17b` bits
  (`0x448a40`..`0x448a83`): bit 0 gives `8`, bit `0x80` gives `1`, bit `0x100`
  gives `3`, and the level flag `[level+0x62b9] & 0x40` picks the silent
  setter. A creature owns its cell on spawn and despawn (`0x49d590`, called
  from the constructor at `0x49c077` and the `Things.kld` path at `0x49d4c7`):
  with a nonzero argument it stores `[[creature+0x2a]+0x1000] << 4` (the
  owner's player number, so an unowned cell stays clear), ors `0x4`
  when `[class+0x8b] & 0x40` or `[creature+0x110]` is set, and ors `0x2` when
  `0x449b50` answers yes; with a zero argument it writes `0` over a cell whose
  high nibble is set, and `0x49d660` later toggles just bit `0x4` as
  `[creature+0x110]` comes and goes.

  The byte map's other three registrations, and the helper the raw lookup
  feeds, serve one per-tile lighting pass. `0x4c7230` stores four functions
  with the map in `0x6d8484`/`0x6d8494`, `0x6d8488`/`0x6d8498`,
  `0x6d848c`/`0x6d849c` and `0x6d8490`/`0x6d84a0` (through the setters
  `0x4c88a0`, `0x4c88c0`, `0x4c88e0`, `0x4c8900`): `0x4c72d0` walks the square
  around a thing's `+0x1a7` position and calls a visitor with each class-0
  thing on a cell; `0x4c7410` does the same for qualifying class-2 creatures
  (`[creature+0x12c]+0xf4` bits `0x4000`/`0x1000000`, `[creature+0x12b] ==
  0x64`) and for the heart tile (terrain `0xe`), passing two extra flags;
  `0x4c7720` returns the sum of `[thing+0x1ff]` over class-0 things in a
  square; and `0x4c77f0(x, y, level)` is the raw byte. The pass that consumes
  them lives at `0x4c7c00`..`0x4caeff`: it searches for the lights near a tile
  (visitors `0x4c7bf0`, `0x4c7c80`, `0x4c8cb0`, `0x4c8920`), keeps the winner's
  position and `+0x1ff` value in `0x6d7af0`/`0x6d7af4`/`0x6d7af8`
  (`0x4c7c52`..`0x4c7c69`), and calls the map services from `0x4c7e5b`,
  `0x4c7e77`, `0x4c8af4`, `0x4c9028`, `0x4c93e3`, `0x4c968f`,
  `0x4c9765`..`0x4c9c8e` and `0x4ca030`. `[thing+0x1ff]` is written in one
  place only, `0x47fe59` in the map-thing constructor, as
  `(virtual [+0x3c]() >> 1) << 4` stored as a word, beside
  `[thing+0x205] = virtual [+0x90]() << 4`; its seven reads all sit in this
  pass, where two things' values are added and handed to `0x4c8360` with both
  positions. That makes it a light radius, not a health or size field.

  The pass is driven from the renderer at `0x40dd63`: a draw routine saves the
  thing's `+0x1a7`/`+0x1ab` position, replaces it with the tile coordinates it
  is about to draw (`<< 4`), calls `0x4c7cf0` with the tile's two coordinates,
  the thing, two out pointers and the possessed bit
  (`([thing+0x3e5] >> 7) & 1`),   restores the position, and tests the two out values against the level object
  (`[+0x20c]`, then `[+0x240]`, both described below). So
  the query runs once per drawn thing at that thing's tile, and its last
  argument is the possessed bit. `0x4c7cf0` builds the vector from the thing's
  position to the tile, normalises it with `0x4c7ff0`/`0x4c7f40`, converts the
  squared length with `0x650060`, compares `distance + [thing+0x1ff]` against
  the running best, and calls the four services to collect candidates;
  `0x4c8360` is the 3-D distance helper - it loads six floats, scales them by
  the double at `0x65ea18`, and answers `0x7fffffff` when the pair is out of
  range. The winner's position and value land in `0x6d7af0`/`0x6d7af4`/
  `0x6d7af8`, and `0x6d7b08` is raised for the duration of the search
  (`0x4c7e55`) and cleared after it (`0x4c7e8a`), which keeps the visitors from
  re-entering the search.

  The two slots hang off the object at `[view+0x53]`, which is the level object
  itself: it is `[[view+4]+0x14]`, the same pointer as global `0x6cd15c`, which
  `0x43fa4d` fills from `[[0x6cd158]+4]+0x14` just after the thing constructor
  installs `CBridgeThing`'s vtable at `0x43fa3b`. Its vtable is `0x65f31c`,
  RTTI `.?AVCWorld@@` (installed by the level constructor at `0x4fd5e4` and
  `0x4fe34d`; it is also the vtable the spell section above calls the game's,
  so the game, level and cell grid are one object, not three); the abstract
  `CWorldInterface` (`0x65f6cc`) declares the same
  two slots as `return 0` stubs (`0x50b250`, `0x50b230`), which `CWorld`
  overrides.

  `+0x20c` = `0x4fdae0` takes one pointer to the two fixed-point values the
  query returned (29 call sites in the image). It shifts both down by 12,
  indexes the byte map at `[this+0x9f2]` (whose header holds a stride at `+8`
  and a base at `+0x10`), and answers bit `0x8` of the tile byte - the solid
  bit the tile writer and the light predicate already use - so a nonzero
  answer skips the draw (`0x40dd90` jumps to `0x40e282`). `+0x240` =
  `0x4fdde0` takes the two tile coordinates (`x >> 12`, `y >> 12`, pushed at
  `0x40dda8`/`0x40ddaf`), forwards them to `0x449b00` on the cell grid at
  `this+0x9da`, and answers 1 when the 16-byte cell record's `+0x108` and
  `+0x10c` are both null; nonzero skips the draw the same way (`0x40ddb8`).
  `+0x240` has no other call site, so it belongs to this path alone.

  That pass decides whether light crosses a cell edge with `[0x6935c0]`,
  which is the predicate `0x4bec70(cell_a, cell_b)`. It returns 0 for a
  blocked edge and `(cell_b & 3) + 1` (1..4) otherwise. An edge is blocked
  when `cell_b & 8` is set (a wall blocks light as well as walkers); when
  `cell_b`'s owner nibble differs from the viewed player (`0x6d7a60`) and
  `cell_b & 2` is set; when the owner matches, `0x6d7a70` is set and
  `cell_b & 4` is set; when the `0x6d7a64`/`0x6d7a70` test leaves `0x4` set;
  when the step enters lava (`cell_b & 3 == 3`) or water (`== 1`) from a cell
  that is not already in it while `0x6d7a6c`/`0x6d7a74` is clear; or when the
  two cells differ in bit `0x4` while `0x6d7a68` is clear. Those globals are
  refreshed by `0x4c70c0` from the creature under the camera: its owner into
  `0x6d7a60`, `[creature+0x3e5]` bits 17/18/19 into
  `0x6d7a64`/`0x6d7a68`/`0x6d7a70`, and the definition's `+0x686` bits 5/4 —
  read through `creature+0x36f` at `0x4c7134`/`0x4c714c` — into
  `0x6d7a6c`/`0x6d7a74`.

  So `0x2` and `0x4` are not dead: they are visibility bits for this pass,
  read through the predicate rather than by any walk test. `0x2` is set on a
  creature's cell when `0x449b50` answers yes and hides that cell from a
  player who does not own it; `0x4` is toggled from `[creature+0x110]`
  (`0x49d590`, `0x49d660`) and hides the cell from its own owner while
  `0x6d7a70` is set. Combining the writers, a cell can read exactly `4` in
  shipped data only from the creature hook: the tile writer emits `0`, `8`,
  `1` or `3` and the constructor fills `8`, so `4` means the byte started at
  `0` (unowned, unblocked, no liquid, `0x2` clear) and the hook ors `0x4`
  while `[creature+0x110]` is set. That is the value the beam walker singles
  out. The port models the read side in   `reach_cell_byte` (owner nibble,
  solid bit, liquid code and the `Grid::cell_dynamic` `0x2`/`0x4` bits)
  and `reach_transition` (the exact `0x4bec70` edge test above, with
  compressed flags and liquid permissions). `Grid` exposes `cell_cover`,
  `set_cell_cover`, `cell_dynamic`, `set_cell_dynamic` and
  `write_occupant_marks` for the `0x49d590` write and zero paths; there
  is no automatic spawn or movement hook and the `+0x110` speech state
  is not ported. `reach_cell_passable` filters solid bit `0x8` and the
  liquid bit `0x1`, so dynamic bits do not affect the walk. The level
  format has one 2D floor per tile and the walk A* ignores tile height,
  so `path_is_reachable` stays a 2D four-neighbour search and there are
  no multi-floor or elevation layers to model.

  `[creature+0x110]` is a 32-bit state word, not a pointer: the constructor
  stores 0 (`0x49bf97`), the updater compares it with 3 (`0x49cc19`), and its
  one setter is `0x49d6e0` - it takes an argument, starts or replaces a sound
  at the creature's `+0x1a` position through the manager at `[0x74b100]`
  (sound id `0xe9` or `0xea`, the definition's `+0xa9` and the previous
  handle at `+0x2e` as arguments), stores the new handle at `+0x2e` and the
  argument at `+0x110`. A nonzero value is the only way a shipped cell acquires
  `0x4`.

  The manager is the sound system: the object at `0x74b518` carries RTTI
  `.?AVCSoundSystem@@` and vtable `0x6607cc`, and its constructor is
  `0x55d590`. `+0x20` (`0x55dd10`) takes `(position, sound id, definition
  word, previous handle)` and returns the handle of the instance it started
  or replaced; `+0x1c` loads a sound by name, and its callers pass `0x67fccc`
  `"GLOBAL\\"`, `0x67fcbc` `"OPTIONS_SPEECH"` and `0x67fcd4`
  `"OPTIONS_MUSIC"` (`0x402e97`..`0x402ed4`), caching the results at
  `[this+0x46]`, `[+0x4a]` and `[+0x4e]`. An id indexes a 1040-byte per-sound
  record table based at `0x74b108`, `0x410` bytes before the object; the code
  around it reads the counters at `0x74b50c`/`0x74b514` and cycles the
  seventeen entries at `0x660780`, wrapping the counter at `0x74b578`. So the
  ids (`0x32d` at `0x46feca`, `0xe9`/`0xea` at `0x49d6c7` and `0x4d883f`) are
  sound ids, not thing class ids - class ids index `0x6cd1a0` and never reach
  this call.

  `0xe9` and `0xea` are the two halves of one toggle: the same boolean picks
  between them. At `0x49d6b7`..`0x49d6ea` the value being stored at
  `[creature+0x110]` chooses `0xe9` when nonzero and `0xea` when zero
  (`0x49d6c7`, `0x49d6ce`), and that call site sends speech id `0x2e` or
  `0x2f` and animation id `0x38` or `0x39` alongside; at
  `0x4d87e0`..`0x4d88a1` the same pair brackets `[edi+0x59]` going 1 then 0.
  Both sites pass the handle the previous call returned (`[creature+0x2e]`,
  `[edi+0x14]`) and store the new one back, so the pair starts and stops one
  looping sound rather than naming two effect classes.

  The port has no per-cell lighting and no viewed-creature state, so it keeps
  modelling the nibble as `0x8` plus the liquid codes.

  Past the cell flag the query asks the level's `[+0x1d8](x, y)`
  for the 16-byte cell record, reads the word at its `+0` as a thing handle,
  follows the `+0xc` link through the table at
  `0x6d95c8`, and stops the line on a class-4 thing (`[thing+0x12]`) whose
  class record byte `[thing+0xf6]+0x8b` has bit `0x40`. That byte is a
  per-class trait byte (`0x20` and `0x80` are tested at other sites); `0x40`
  is pinned to the behaviour, not to a name: `0x44b4f0` replaces its per-shape
  footprint test with a plain `<= 0x1800` (1.5-tile) radius when the bit is
  set, `0x4ac370` refuses to treat such a creature as an ordinary critter, and
  the constructor branches on it (`0x49bffb`) to pick the `+0x36` or `+0x6c`
  footprint block. No shipped creature can carry it. The class record is built
  with the byte cleared, inside the `0x8a`..`0x96` block the loader zeroes
  (`0x4ed0b5`), and nothing in the image sets bit `0x40` on a `+0x8b` byte: no
  instruction ors it, and the only other stores to that offset belong to path
  records, which keep coordinates there (`0x4f0fa2`..`0x4f658f`). The port's
  `line_is_clear` therefore ignores creatures entirely, as the original does
  for shipped data, and blocks undug rock and closed doors.

  The level object's class vtable is `0x65f31c`, installed at `0x4fd5e4` by
  the constructor that also sizes the cell table (`+0x9e6` width, `+0x9ea`
  height, `+0x9ee` 16-byte records) and the byte map (`+0x9f2`). Three slots
  are the terrain queries used above: `+0x1d8` = `0x4fd9e0`, returning the
  cell record at `+0x9ee + 16*(width*y + x)`; `+0x1fc` = `0x4fdab0`, the
  in-map test on two integer coordinates; and `+0x200` = `0x4fda70`, the same
  test on a `POINT`, shifting each field `>> 12`. A separate table at
  `0x65f6cc`, installed at `0x50b229`, keeps `xor eax,eax; ret` stubs in all
  three slots, so a stub answer reads as "outside the map".

`FUN_00509080` is also what pins the facing convention. Its third argument
points at the pair of angle words the spell routine takes from `[+0x338]`, and
the first word indexes the sine and cosine tables at `0x6b59e8` and `0x6b61e8`
- 2048 signed 16.16 entries, `0x800` to the circle, `0x200` a quarter turn. The
cosine table holds `0x10000`, `0xb504`, `0`, `-0xb504`, `-0x10000` at 0,
`0x100`, `0x200`, `0x300`, `0x400`. The routine builds the horizontal direction
as `(sin yaw, -cos yaw)` (`0x50912c` and `0x509132` negate the cosines), so yaw
0 looks north and `0x200` east. A map-placed creature starts on yaw 0: the
constructor `0x49bf10` writes `0x200` into `+0xf3` only when its third argument
byte is zero (`0x49c043`), and the `Things.kld` spawn path at `0x4ad3e8` pushes
`1` for it after storing the record's creature id at `+0xf5`.

The port stores the step, not the angle, and loses nothing either gate reads,
because both are homogeneous in the facing: `0x50a480` compares `cross^2` with
`3 * dot^2`, and `0x509080` divides by the normalised length. Any positive
multiple of a step therefore names the same ray as the unit vector the sine and
cosine tables build from the angle word.

`FUN_00509080` normalises with four bits of length past the tile grid. It
squares the direction, shifts the square left by four (`0x50915e`), roots it
and shifts the root back right by four (`0x50916f`) before dividing the shifted
components, so one tile comes out as `0x1000`. Flooring the length to whole
tiles instead makes short diagonals read straighter than they are: `(5, 4)`
scores 683 that way and 898 as the engine does.

So the engine's target choice is "the most straight-ahead eligible thing inside
the 45 setting's cone, within seven to nine and a half tiles, on the right side
of the friend/foe test". A beneficial cast therefore mends whichever ally lies
most nearly straight ahead, not the most wounded one; with nothing in the cone
the routine jumps to `0x508e2d`, which starts action 15 (except shot type
`0x1e`) and still stamps the repeat clock at `0x508f19`, so the slot is spent.

The caster does not feed its own position as the facing: the routine first calls
its object's `[+0x338]` (`0x5098a0`) with two out buffers (`0x508bb4`,
`0x508bb8`) and passes those to the picker at `0x508c8d` - a point to measure
from and the creature's facing angles. `[+0x338]` is `0x5098a0`, so the picker
aims with the direction the caster is actually looking rather than one the
caller invented; the shot itself spawns from the row's separate muzzle offsets
at `+6/+0xA/+0xE`, read by the handler `0x490550`. `FreeDKII` stores that
direction on the creature (`Creature::facing`), turning it on each step and on
the hero it engages, aims along it, and saves it with the creature.

The cone cell is per level. `DAT_006dd9f6` is `GlobalVariables.kwd` record 187
overlaid with the level's own `Variables.kld`, and the shipped `Sec` and
`Secret2` maps set it to **0**: the seed becomes zero, no score can be smaller,
and the picker refuses every candidate. The port reads the merged table in
`to_world` and saves the value with the world.

## Recovered: possessed ability commands and shot speed

The possessed creature command table decodes the ability and movement
commands beyond the spell-slot click handler. Command `0x27` (`0x50b090`)
toggles SniperMode (bit 31 of `creature+0x3e5`) for a Dark Elf or Elven
Archer; a shot fired while it is set doubles its `Data1` in the hit routine
(`0x4a33f0`). Command `0x1e` (`0x50b050`) toggles VampireIsBat (bit 11 of
`+0x3e5`) on a Vampire, command `0x1f` (`0x50b0e0`) toggles Praying (bit 13)
on a Monk or Fairy, and command `0x22` (`0x50b1d0`) toggles Creeping (bit
12) on a Rogue or Thief.

Command `0x1c` (`0x50ad70`) is Dwarf Chucking. With the player's held word
`+0x136` clear it scans the caster's own creature chain for a creature whose
definition `+0x686` has bit 0 set, within one tile of the clicked tile, and
skips stunned, busy or invalid candidates (`0x47dbd0`). It stores the pick in
`player+0x136`, sets bit 8 (`HeldByPossessed`) of the target's `+0x3e5` and
clears bit 9. A second click resolves the held word through `0x486d10`, which
clears bit 8, sets bit 9, writes the command's angle word to
`ThrownDirection` `+0x480` and zeroes the wall-hit fields at
`+0x482`/`+0x486`, then clears `player+0x136` and stamps the cooldown at
`player+0x426`. The
thrown creature's brain state `f4`/`f5` (`0x47dc00`/`0x47ddf0`) then flies on
a velocity vector, bounces, and damages itself or what it hits.

Command `0x1d` (`0x50b130`, `0x486ea0`) is the disguise target command for a
Rogue or Thief: it rejects a cell owned by the caster side or the neutral
side and stores the target owner in `SneakingAs` `+0x496`. Command `0x21`
(`0x50b180`) is not an ability at all: it calls `0x480ce0(creature,
cmd[0] != 0, 0)`, storing the run/walk mode in `+0x3ba` and selecting
`definition+0x5b4`/`+0x5b8`/`+0x5bc` as the active speed word. The port
uses those shipped words for direct possessed step pacing: walk selects
`+0x5b4`, run selects `+0x5b8`, and movement mode two selects `+0x5bc`.
Command `0x20`
(`0x50b170`) is a one-answer stub.

Command `0x1b` (`0x509ef0`) is Hypnotise. It filters candidates on bit 16 of
`definition+0x686`, stores the charmed creature in `creature+0x49a` and its
old owner in `+0x49c`, sets bit 0 of `+0x3e9` (IsHypnotised) and rewrites
the target's owner. A second press restores the saved owner; the port also
restores it when possession ends or either creature dies.

Action-15 blind casts spawn a real shot in the original rather than an
instant hit. The shot's speed comes from `Shots.kwd` record `+0x94`, in
1/1024 tile per tick. The shipped rows give Fireball 3686, Firebomb 2048,
Freeze and Gas Cloud 4096, Guided Bolt 2867, Knives and Arrow 4915 and
Grenade 1228; instant or cloud rows carry zero. `FreeDKII` spawns a
`Projectile` at the caster's tile centre, steps it in 12.12 fixed-point
substeps at four times the `+0x94` value, and resolves hits on a tile
against walls, doors, heroes, creatures and dead bodies after ten tiles.
Rows with zero speed use 2048 as a fallback so every blind cast travels.
The port's collision is tile-grid based and doors block even when open;
shots, SniperMode and the charm flags are transient.

Dwarf Chucking is ported in `World::possessed_chuck` and
`World::advance_thrown_creature`: the pick uses the same definition-flag,
ownership and one-tile range gates, and the throw creates a transient
`ThrownCreature` at the held tile centre with `vx`/`vy` from the click ray
and `vz = 0x4000`. Each port tick advances the 12.12 velocity in eight
substeps against walls, flips the blocked axis, rolls the per-level LCG
`% 2000 - 1000` into `WallHitFlipIt`, adds the Imp's current health to
`DamageFromWallHit`, deals `max(|vx|,|vy|) >> 6` to a hero or creature on
its tile and reverses both axes, and on `z <= 0` deals
`50 + DamageFromWallHit` before clearing the flight. Gravity is a port
choice (`-8 << 8` per turn), and the exact original collision box is not
recovered. The GUI maps `Space` to firing the selected attack or spell,
`Shift`/`Ctrl` while moving to the movement-mode and Creeping fields, and
`Insert` to a zoomed sniper camera. `Shift` selects the run speed word
`+0x5b8` for direct steps, while `Ctrl` sets the Creeping bit only:
command `0x22` does not select `+0x5bc`, which belongs to AI movement mode
two. The held word and flight are transient like the other possessed state.

## Recovered: what fills the three creature-spell rows

The rows at `player+0x5e1` are filled per **creature definition**. `0x48a150`
is called from `0x512ea0` once for each `Creatures.kwd` record, so all
creatures of a species share the same three rows; an earlier note in this file
said "per player" and was wrong. The rows are not read from
`CreatureSpells.kwd` at run time: they are copied from a three-entry table in
the per-creature settings block.

- **Presence**: the dword at `definition+0x26c + 4*i` for `i = 0..2`
  (`0x55ffe0` returns it). A zero dword leaves the row empty.
- **Source records**: 24 bytes each at `definition+0x11b4 + 24*i`. Field
  readers: `0x560000` (`+0x16`, spell id), `0x560020` (`+0x17`, minimum
  creature level), `0x560040` (`+0x10`, shot cooldown as a 12.12 value),
  `0x560060` (a pointer to `+0x0/+0x4/+0x8`, the three muzzle offsets) and
  `0x560090` (`+0x0d`, the trailing byte).
- **Destination rows**: 19 bytes each at `player+0x5e1 + 19*i`, with the live
  count in `player+0x789`. The copy is `0x48b36f`..`0x48b403`, which writes
  `0x560000(i)` to row `+0`, `0x560020(i)` to row `+1`, the product
  `0x560040(i) * scale >> 12` to the dword at row `+2`, the three muzzle
  dwords to `+6/+0xa/+0xe`, and `0x560090(i)` to row `+0x12`.

The same routine fills two neighbouring tables the selection does not read:
two 3-byte entries at `player+0x5da` (count `+0x788`) from `0x55ff80`,
`0x55ffc0` and `0x55ffa0`, and four 2-byte entries at `player+0x61c` (count
`+0x78a`) from `0x5600b0`, `0x5600f0` and `0x5600d0`. The constructor clears
all three tables (`0x489d21`, `memset(player+0x5e1, 0, 0x13 * 3)`), and the
destructor frees them (`0x48a109`).

The shipped source of the 72 bytes is **`Data/editor/Creatures.kwd`,
record offset `+0xDC4`**. The file's records are 5449 (0x1549) bytes apart
and there are 44 of them; each holds three 24-byte entries at
`record+0xDC4+24*i`, and the fields line up with the readers above:

- `+0x16`: spell id, a **1-based** record number in `CreatureSpells.kwd`.
- `+0x17`: minimum creature level.
- `+0x10`: shot cooldown as a 12.12 value.
- `+0x00/+0x04/+0x08`: the three dwords `0x560060` points at.
- `+0x0D`: the trailing byte `0x560090` reads.

Every one of the 44 records holds a plausible triple. The Warlock (record 4)
has ids `[1, 14, 2]` at levels `[1, 2, 8]`, which are Fireball, Heal Creature
and Firebomb in `CreatureSpells.kwd` order; the Mistress (record 3) has
`[4, 3, 11]` at `[4, 8, 10]`, which are Lightning, Freeze and Hail Storm.
The Imp `[37, 36, 0]`, Bile Demon `[5, 6]`, Dark Elf `[12, 18, 7]`, Vampire
`[8, 10, 20]`, Salamander `[39, 26]`, Wizard `[25, 27, 28]`, Fairy
`[34, 15, 21]` and Dark Angel `[19, 31, 22]` triples also name spells that
fit each species, and the 1-based reading gives the Warlock/Mistress rows the
same spells the port already assigns them by name. Two rows are easy to
confuse: the Dark Angel's middle id 31 is its own `Dark Angel Hail Storm`,
distinct from the Mistress's 11, and the Dark Angel's rows 2 and 3 carry a
cooldown word of 0 where its first row has 4505 — the port paces all three at
4505 rather than firing every tick.

Two of those triples name effects the file does not size. The Bile Demon's ids
5 and 6 are `Gas Cloud` and `Gas Missile`; the Gas Missile's effect word at
`Shots.kwd +0xae` is row 66 of `Effects.kwd`, whose name is literally
`Snorring z's`, so its hit is a sleep, and its `Shots.kwd` row carries 0 at
`+0x98`, so it deals no damage. The Vampire's id 8 is `Slow`, likewise 0
damage. Neither record holds a duration, and no global or level variable was
found to supply one, so FreeDKII implements both as ten-second port-policy
statuses; the gas reuses the stun clock, and Slow gives back the movement tick
its cooldown just lost. See `PORTING.md`.

What is still unlocated is the instruction that copies `record+0xDC4` into
`+0x11b4`. `0x55f170` copies many other fields of the same record into the
block (`+0xf4b`→`+0x133b`, `+0xd3b`→`+0x112b`, `+0xea0`→`+0x1290`,
`+0xf08`→`+0x12f8`), so that routine is the likely path, and the readers above
line up field for field with `record+0xDC4`. The copy instruction itself has
not been read out, so the file offset is established but the transfer is
inferred. The port keeps its name-linked caster policy; this offset is
recorded so the engine's own table can replace it.

The AI settings dump at `0x4f91c1..0x4f94f8` (`esi+0x4b2` bits `0x17..0x19`
`SpellPreference`, `0x1a..0x1b` `UseKeeperSpells`) belongs to the
computer-player controller and is unrelated to this per-creature choice.

## Recovered: the `Players.kld` AI settings block and its policy bytes

Every `Players.kld` record carries a 158-byte computer-player settings block
at record offset **8**. The level's player applier `0x512d00` reads starting
gold from record `+0` and the AI flag from `+4`; when the flag is set it calls
`0x4b22b0` on the player object, copies `0x27` dwords plus one word (158
bytes) from record `+8` to a stack buffer, and calls `0x4b22d0`, which forwards
the block to `0x4ed3b0`. That applier reads block offsets `0x00..0x9d`, so the
block ends exactly where the record's trigger id begins at `+0xa6`. The same
applier function's field list is dumped by `0x4f8dxx..0x4f9591`, which prints
source and destination side by side.

Some of the mappings `0x4ed3b0` makes, with the dump's own names (`source
block byte/word/dword` → `player field`, and the bit range the dump decodes):

| block | player field | name |
|---|---|---|
| `+0x01` | `+0x4df` | `TendancySpeed` |
| `+0x02` | `+0x4e0` | `Openness` |
| `+0x66` (word) | `+0x4e1` | `GoldValue` |
| `+0x58` (word) | `+0x4e3` | `ManaValue` |
| `+0x86` (word) | `+0x4ab` | `TendancyMoney` |
| `+0x90` | `+0x4be` | `TilesPerImpRatio` |
| `+0x9a` (low 2 bits) | `+0x4ae` bits 17..18 | `ProbabilityOfMovingCreatureForResearch` |
| `+0x9b` | `+0x4c1` | `SpecialSearchChance` |
| `+0x9c` | `+0x4d1` | `SpecialFindChance` |
| `+0x9d` (low 2 bits) | `+0x4b2` bits 28..29 | `ImprisonedCreatureAction` |

The block's **first** byte is the personality, which is also the record's
`ai_type` byte and the value `0x4ed8c0` indexes into the nine-row AI
preference table at `0x65ee48` (22 bytes a row, not the 44 previously
recorded), then into two further per-personality tables the same function
reads: 12-byte rows at `0x65ef10` and 31-byte rows at `0x65ef80`. Table bytes
`2..4`, `6..8` and `12..14` are padding the applier never reads. The first
table decodes to `MinimumRandomTimeBeforePlacingReseachedRoom`,
`DefaultRoomSize`, `TilesLeftBetweenRooms`, `SellRecentlyTakenOverRoom`,
`PlaceRoomsNextToIdeal`, `BuildLostRoomAfterMinimumTime`, `CorridorStyle`,
`BuildNewRoomWhenMoreSpaceRequired`, `NeutralRoomRangeFromHeart`,
`NeutralRoomRangeFromClaimedArea` and `Flexibility`, plus two unnamed
`+0x4ae` flag bits; `AiPersonalityProfile` and `AI_PERSONALITIES` carry the
nine rows and a unit test pins every one. The block's **last four** bytes (`+0x9a..+0x9d`) are the four
bytes FreeDKII calls the AI policy: they sit at record `+0xa2..+0xa5`, exactly
43 bytes before the end of a 205-byte record. In shipped `Players.kld` files
the tuple `(0,1,90,0)` is the default, and the other tuples correlate with the
personality byte: 2 carries `(0,1,50,1)`/`(1,1,20,1)`, 4 carries the
`(0,1,50,x)` family, 5 carries `(1,1,20,1)`, 6 carries `(0,0,0,0)` and 8
carries `(2,0,0,1)`/`(2,1,20,1)`.

Two of the four now have a recovered reader. `+0x4ae` bits 17..18 are the
gate at `0x4f59af`: `0x4f59a6..0x4f59bc` rolls `random % 3`, shifts the
setting down 17 and masks it with the same 3, then jumps past the step when
the roll is below the setting. The shipped 0/1/2 therefore means 0, 1/3 or
2/3, and the engine's own dump name is
`ProbabilityOfMovingCreatureForResearch`. `+0x4b2` bits 28..29 are read at
`0x4f5221` (`shr eax,0x1c; and eax,3`) and drive a three-way switch on what
happens to an imprisoned creature: 0 jumps to `0x4f5421`, 2 to `0x4f5334`,
3 falls through to `0x4f5247`, and 1 returns without acting. Shipped rows
carry only 0 and 1. The port implements the decoded policy in
`run_rival_imprisoned_policy`, including the Prison selection gate and
the destination-room move/ownership effects. The four bodies have been
decoded from `0x4f5160`: the routine selects one creature held in a
rival-owned Prison
room (`0x4bc4b0` room kind `0xb`), requires `LastDroppedCounter` `+0x460
> 0x12c`, no existing player-list entry (`0x4b3590`), current state not
`0x4c` or the `0xce`/`0xfc`/`0xfd`/`0xfe` states (`0x487360`), and the
eligibility gate `0x4866c0`. It then checks `0x4b58c0` against the
creature's owner. A friendly creature chooses Lair (room kind `2`); a
hostile one uses the policy: `0` picks the Torture Chamber (`0xc`), `2`
the Combat Pit (`0x10`), `3` the Temple (`0xd`), and `1` does nothing.
The creature is queued and moved through `0x4b2fb0`/`0x4b60f0` and
`0x4b31c0`, which assigns the rival as owner and places it at the target
room centre plus `0x100`, clearing its old state.

The other two bytes, `+0x4c1` `SpecialSearchChance` and `+0x4d1`
`SpecialFindChance`, are **inert in this build**. They are written by the
applier, summed into the settings checksum at `0x4f85ba` and printed by the
dump at `0x4f93c5`, but no shipped instruction branches on either value.
`+0x4c1` and `+0x4d1` must not be confused with the same offsets in other
classes: a creature has a word countdown at `+0x4c1` (`0x482f30` decrements
it), and the creature-chain walk at `0x44f4d4` reads that word.

The block's middle is a **job order**. `0x4ed497` copies block bytes
`0x1b..0x29` into the player's `+0x4c2..+0x4d0`, and the chooser at
`0x4eded0` walks those 15 bytes in order: each byte is a job id, `0x4b1610`
looks the id up in the player's 9-byte job table (`[player+0x5a]`, count at
`+0x56`, id at `+0x00`, dword at `+0x01`), and the first id that resolves to
3 and passes the target checks becomes the player's `+0x95` job. The values
are a permutation of 15 of the ids 1..16, so they are a preference order, not
weights. The campaign default is `1,2,3,4,6,7,8,9,10,11,12,13,14,15,16`
(id 5 omitted); across the 224 shipped player rows there are eight distinct
orders, and `Level17Players.kld` and `level11APlayers.kld` carry variants
beside the default. The chooser loops ids 1..24 (`cmp al,0x18`) and always
skips ids 5, 8, 9 and 17, and it treats ids above 15 literally rather than
reading them from the priority table.

The executable stores the job icon paths as 69-byte records from file offset
`0x29840d`, in this order: `Idle`, `Fight`, `Busy`, `Arming_Trap`, `Blank`,
`Busy`, `Claiming`, `Digging`, `Fighting`, `Gambling`, `Getting_Item`,
`Idle`, `Imprisoned`, `Manufacturing`, `Mining_Gold`, `Praying`,
`Reinforcing`, `Researching`, `Sleeping`, `Tortured`, `Total`, `Training`.
Taking the job id as the index fits the chooser: the four ids it always
skips are `Busy`, `Fighting`, `Gambling` and `Researching`, each of which
another path assigns, and the campaign's default order omits exactly id 5,
`Busy`. That correspondence is an inference from order, not a decoded table
lookup, and ids 22..24 have no icon here. `AI_JOB_NAMES`, `AI_JOB_SKIPPED`
and `ai_job_name` carry the list and the skipped set.

## Recovered: the `Rooms.kwd` room record

`Data/editor/Rooms.kwd` is a 56-byte header followed by 23 records of 1055
(`0x41F`) bytes: the header's row count is the dword at `+0x14` and its `+0x34`
word is the payload size, 24 265 = 23 × 1 055. `0x5642d0` copies one record
(`ebx`) into the runtime room object (`ebp`), so the record's tail is mapped by
the copy itself rather than guessed from the values:

| record | size | room object | observed |
|---|---|---|---|
| `+0x000` | name | — | `Treasury`, `Lair`, … |
| `+0x020` | `0x54` | `+0x0f4` | `gui\rooms\treasury` and the rest of one art block |
| `+0x074` | `0x54` | `+0x148` | `RoomIcons#0`, … |
| `+0x0c8` | `0x54` | `+0x19c` | the row's own name again |
| `+0x11c` | `0x54` | `+0x1f0` | not identified |
| `+0x170` | `0x54` | `+0x244` | not identified |
| `+0x1c4` | `0x54` | `+0x298` | not identified |
| `+0x218` | `0x54` | `+0x2ec` | not identified |
| `+0x26c` | `0x54` | `+0x340` | not identified |
| `+0x2c0` | `0x54` | `+0x394` | not identified |
| `+0x314` | `0x54` | `+0x3e8` | not identified |
| `+0x368` | `u32` | `+0x43c` | 0 in every shipped row |
| `+0x36c` | `u16` | `+0x440` | 40 899 in rows 1–19, 0 in rows 20–23 |
| `+0x36e` | `u8` | `+0x442` | 180, 160, 150, 128 or 70 (0 on the hero stone bridge) |
| `+0x374` | `u16` | `+0x448` | 2 433…2 471, usually one above `+0x376` |
| `+0x376` | `u16` | `+0x44a` | 1 631…2 468 |
| `+0x378` | `u16` | `+0x44c` | **tile cost**: 200, 300, 600, 750, 1 500, 3 000, 2 000 |
| `+0x37a` | `u16` | `+0x44e` | 0 in every shipped row |
| `+0x37c` | `u16` | `+0x450` | 2 169…2 197 on most rows, 0 elsewhere |
| `+0x37e` | `u16` | `+0x452` | not identified |
| `+0x380` | `u16` | `+0x454` | 6 144, 4 096 on rows 18–19, 0 on row 22 |
| `+0x392` | `u8` | `+0x466` | the row's own 1-based number |
| `+0x393` | `u8` | `+0x467` | 100, and 0 on the four hero-gate rows 18–20 and 23 |
| `+0x394` | `u8` | `+0x468` | 10…37, one per row |
| `+0x395` | `u8` | `+0x469` | not identified |
| `+0x396` | `u8` | `+0x46a` | not identified |
| `+0x397` | `u8` | `+0x46b` | not identified |
| `+0x398` | `u8` | `+0x46c` | not identified |
| `+0x399` | `u8` | `+0x46d` | not identified |
| `+0x3a2` | `0x20` | `+0x476` | script type name, `ROOM_TREASURE` … |
| `+0x3c3` | `u32` | `+0x497` | not identified |
| `+0x3c7` | `0x54` | `+0x49b` | torch mesh, `Torch1` |

The eleven 84-byte blocks are the room's art resources; the copier reads them
with `rep movs` of `0x15` dwords from `record + 0x20 + 0x54 * i` (the last from
`+0x3c7`) into `room + 0xf4 + 0x54 * i` (the last at `+0x49b`). The cost the
port already uses is the `u16` at `+0x378`, which is 200 for Treasury, 300 for
Lair and Hatchery, 500 for Training and the stone bridge, 600 for Library, Guard
Room, Work Shop and the front-end gate, 750 for Prison, Casino and Combat Pit,
1 500 for Torture Chamber, 2 000 for Graveyard and 3 000 for Temple; Portal,
Dungeon Heart and the hero gates carry 0 because the game never sells them.

`+0x3a2` names the object type the level scripts use: `ROOM_TREASURE`,
`ROOM_LAIR`, `ROOM_PORTAL`, `ROOM_HATCHERY`, `ROOM_DUNGEON_HEART`,
`ROOM_LIBRARY`, `ROOM_TRAINING`, `ROOM_GUARD_POST` (the guard room is a post),
`ROOM_WORKSHOP`, `ROOM_PRISON`, `ROOM_TORTURE`, `ROOM_TEMPLE`,
`ROOM_GRAVEYARD`, `ROOM_CASINO`, `ROOM_PIT` (the combat pit), `ROOM_BRIDGE`
for both bridges, `ROOM_HERO_GATE` for the plain and front-end gates, and
`ROOM_HERO_GATE_BIRDLESS` for the 1x1, 2x2 and 3x1 hero gates.

One caution worth recording, because the values invite the wrong guess: the
three bytes at `+0x397`…`+0x399` look like an RGB triple (Treasury is
94/200/50) but are not one. In the room object, `+0x46b` and `+0x46c` are
decremented counters (`0x481ecc`, `0x481f02`) that reset to zero, and `+0x46d`
is compared against `0x168` (360) and rotated by `+0x78` (120) at `0x482e58`.
No reader of any of the three has been tied to a shipped rule, so the port
claims no meaning for them.

The fields this leaves unidentified are carried into the room object but no
gameplay rule has been tied to them: room effects (healing, food, training)
are the exe's own handlers, not record fields, so the port keeps its own rates
for those. The offsets are recorded here so the engine's own values can
replace them once a handler is read out. Mana is different: it is not a room
field at all, and the rate is shipped in `Terrain.kwd` — see the next section.

## Recovered: the per-tile mana rate

Mana comes from claimed tiles, and the tile's rate is in the shipped table.
`Terrain.kwd` record `+0x19c` is a `u16`; only three of the 38 rows are
non-zero:

| row | terrain | `+0x19c` |
|---|---|---|
| 7 | `Claimed Path` | 1 |
| 8 | `Reinforced Wall` | 1 |
| 31 | `Claimed Vault` | 100 |

Every other row is 0, the `Treasury` row 9 among them, so a treasury tile adds
no mana in the original. Bridges are the exception the table cannot express:
their rows 17 and 26 ship 0, but `0x44e630` — the routine that changes a tile's
terrain — adds 1 whenever the new tile carries a bridge thing (its definition's
`+0x1c4` is the bridge type 17 or 26) and takes the 1 back when the bridge
goes, so a claimed bridge pays 1 a second like a claimed path. The chain from
the record to the player is short:

1. `0x565020` copies a record (`ebx`) into the runtime terrain definition
   (`ebp`) and puts the word at `+0x254` (see the next section for the copy).
2. `0x4eb1b0` zeroes a tile-type table entry and `0x4eb330` merges the
   definition into it; `definition +0x254` is written to `entry +0x187`, and
   that copy is the entry's only writer.
3. `0x44e4e0` changes a tile's owner. It takes the tile's terrain code from the
   low 12 bits of the word at `thing +0x8`, indexes the entry table at
   `0x6cd1a0`, reads `entry +0x187` with `movsx`, subtracts it from the old
   owner's `player +0xfe6` and adds it to the new owner's.

So the number is a per-tile *rate* carried on the player, not a one-off award:
`+0xfe6` is the field the shipped player dump names `ManaGainPerSecond`. The
tick at `0x4b7380` spends it — it sums `+0xfe6`, `+0xfea`
(`BasicManaPerSecond`) and `+0xff2` (`OneShotManaGain`), clamps the sum to
variable 235, subtracts the upkeep sum from `0x4b7a60`, scales by `player
+0x86` (`ManaIncreaseRate`) with the difficulty factor at `0x74aa3a`, and
hands the result to `0x4b7c90`, which clamps `player +0x82` (`CurrentMana`) to
`[0, +0xfee]` (`MaxMana`). The cadence comes from `0x6dd618`, and every field
name involved says "per second".

Only four routines write `+0xfe6`: the player resets `0x4af2f0` and `0x4afda8`
zero it, the ownership change `0x44e4e0` and the terrain change `0x44e630`
adjust it by the rates above, and `0x4b7dc0`…`0x4b7e90` move value between it
and the imp and trap upkeep buckets as those things come and go. **No room
handler writes it, so no room generates mana.** FreeDKII used to give every
treasury a hundred units per ten ticks and every claimed vault five hundred;
both were stand-ins. The port now pays the shipped rate once a second: 100 per
claimed mana-vault tile, 1 per claimed path tile, and nothing for a treasury.
`Reinforced Wall` ships 1 too, but the port folds reinforced wall terrain into
rock, which is never owned, so those tiles pay nothing.

## Recovered: the `Terrain.kwd` record layout

`Data/editor/Terrain.kwd` is the same 56-byte header followed by 38 records of
552 (`0x228`) bytes. `0x565020` copies one record (`ebx`) into the runtime
terrain definition (`ebp`), so this mapping is the copy itself:

| record | size | definition | observed |
|---|---|---|---|
| `+0x000` | 32 | `+0xb8` | row name, `Impenetrable Rock`, … |
| `+0x020` | `0x54` | `+0xd8` | art block |
| `+0x074` | `0x54` | `+0x12c` | art block |
| `+0x0c8` | `0x54` | `+0x180` | art block |
| `+0x11c` | `0x54` | `+0x1d4` | art block |
| `+0x170` | `0x18` | `+0x228` | six dwords |
| `+0x188` | `u32` | `+0x240` | 0 in every shipped row |
| `+0x18c` | `u32` | `+0x244` | 6144, 2048 or 0 |
| `+0x190` | `u32` | `+0x248` (OR'd in) | flag word |
| `+0x194` | `u16` | `+0x24c` | 100 on water and lava, −67 on hero lair, 0 elsewhere |
| `+0x196` | `u16` | `+0x24e` | 2…499, one per row; not identified |
| `+0x198` | `u16` | `+0x250` | 504 on most rows, the row's own smaller number on others |
| `+0x19a` | `u16` | `+0x252` | 3000 on the gold and gem rows, 0 elsewhere |
| `+0x19c` | `u16` | `+0x254` | **the mana rate**: 1, 1, 100, else 0 |
| `+0x19e` | `u16` | `+0x256` | 32 000 on three rows, 0 elsewhere |
| `+0x1a0`…`+0x1ac` | 7 × `u16` | `+0x258`…`+0x264` | sprite ids, e.g. 2477/2476 |
| `+0x1ae` | 16 × `u16` | `+0x266` | id list |
| `+0x1ce` | `u8` | `+0x286` | flag byte |
| `+0x1cf` | 3 | `+0x287` | three bytes |
| `+0x1d2` | `u8` | `+0x28a` | flag byte |
| `+0x1d3` | 3 | `+0x28b` | three bytes |
| `+0x1d6` | `u8` | `+0x28e` | terrain code used to index the entry table |
| `+0x1d7` | `u16` | `+0x28f` | 1, 100, 165, 660, 900, 2000 or 10 000 |
| `+0x1d9`…`+0x1de` | 6 × `u8` | `+0x291`…`+0x296` | flag bytes |
| `+0x1df` | 32 | `+0x297` | string |
| `+0x1ff` | `u16` | `+0x2b7` | same shape as `+0x1d7` |
| `+0x201`…`+0x203` | 3 × `u8` | `+0x2b9`…`+0x2bb` | flag bytes |
| `+0x204` | 32 | `+0x2bc` | string |
| `+0x224` | `u32` | `+0x2dc` | 4628 on most rows, 0 on rock, gold, gems, portal and the hero gates |

`0x4eb330` also sums the first `0x2e0` bytes of the definition into the
entry's own `+0x84`, which is how the entry table can be checked for drift.

## Recovered: the `Rooms.kwd` definition object

The room table is not read field by field at its use sites. `0x5642d0` copies
one record into a definition object, setting a "changed" flag word per field,
and the room code reads the object. The loader that drives it is `0x564600`: it
checks the stream markers `0x79` and `0x7a`, stages each record in the global
buffer `0x736d20`, calls `0x5642d0`, and hands the object to a per-table
callback. Its record stride is `0x41f` (1 055) bytes, which is exactly
`Rooms.kwd`'s: 56-byte header plus 23 × 1 055 = 24 321 bytes. For comparison a
creature record is 5 449 bytes (`0x1549`), and 56 + 44 × 5 449 = 239 812, the
shipped `Creatures.kwd` size.

The record-to-definition map, with the definition object's own offsets:

| record | width | definition |
| --- | --- | --- |
| `+0x368` | `u32` | `+0x43c` |
| `+0x36c` | `u16` | `+0x440` |
| `+0x36e` | `u8` | `+0x442` |
| `+0x370` | `u32` | OR-ed into `+0x444` |
| `+0x374` | `u16` | `+0x448` |
| `+0x376` | `u16` | `+0x44a` |
| `+0x378` | `u16` | `+0x44c` |
| `+0x37a` | `u16` | `+0x44e` |
| `+0x37c` | `u16` | `+0x450` |
| `+0x37e` | `u16` | `+0x452` |
| `+0x380` | `u16` | `+0x454` |
| `+0x382`…`+0x391` | 8 × `u16` | `+0x456`…`+0x464` |
| `+0x392`…`+0x399` | 8 × `u8` | `+0x466`…`+0x46d` |
| `+0x39a`…`+0x3a1` | 8 × `u8` | `+0x46e`…`+0x475` |
| `+0x3a2` | 32 | `+0x476` (script type name) |
| `+0x3c2` | `u8` | `+0x496` |
| `+0x3c3` | `u32` | `+0x497` |
| `+0x3c7` | 84 | `+0x49b` (the eleventh art stem) |
| `+0x41b` | `u8` | `+0x4ef` |
| `+0x41c` | `u8` | `+0x4f0` |
| `+0x41d` | `u16` | `+0x4f1` |

The ten art stems at record `+0x20`, `+0x74`, `+0xc8`, `+0x11c`, `+0x170`,
`+0x1c4`, `+0x218`, `+0x26c`, `+0x2c0` and `+0x314` copy to definition
`+0xf4`…`+0x43c` in 84-byte steps of `0x54`, each with its own "changed" word.
A creature definition object keeps its health the same way: record `+0x0f0c`
lands at definition `+0x12fc` in the copier that contains `0x55f213`, and
`+0x0f0e` at `+0x12fe`.

These offsets are the handles for the room effects that are still open, but
sweeping them is not a plain offset grep. Two things get in the way.

First, a room *instance* carries the same numbers as its definition, so an
absolute-offset search cannot tell a definition reader from instance state. The
room-instance constructor `0x47f730` is the clearest case: it stores the type
object at `+0x36f` and then reads that object's `+0x686` flags and its `+0x690`
and `+0x692` words, the last one scaled by the level table at
`DAT_006cf048 + 0xe1 + 2*level`. Second, code reaches a definition through a
pointer field (`+0x36f` on the room instance, `+0x19` on the room-info struct),
so a two-step read, not a flat displacement, is what marks a real reader.

`scripts/ghidra/Fields.java` does the second half of that work: it indexes every
instruction that names a displacement, with its function, operand position and
text, so one offset can be triaged in a single pass. Run over the offsets above
it leaves one clear consumer, `0x4de3e0`, and that one is presentation: the room
info panel formats its description strings from the type record at
`*(room + 0x19)`, switching on the room kind byte at `+0x18` and reading `+0x44e`,
`+0x43c` and `+0x448` for the numbers it displays. No room effect is claimed as
recovered from these display fields. The two economies this note once listed
as still open came from the room ticks instead and are now recovered: the
workshop tick `0x475e50`, whose manufacturing word and level-18 percentage are
recorded with the training rows above, and the casino's `FUN_004cd1d0` (see
"Recovered: the room descriptor table, and how a casino pays"). Creature repair,
which this note once expected to find here as a lair rate, turned out not to
be a room effect at all (see "Recovered: the creature repair tick").

## Recovered: what a thing's definition slot holds

`*(thing + 0xf6)` is a pointer into a table of small per-kind definition slots.
The table lives in the world object at `+0x15d4` (count `+0x15dc`) and each slot
is `0xB5` (181) bytes; the player-level loader `0x512fa0` copies those slots by
the same stride when it duplicates a level's definitions. A thing looks its own
slot up through virtual slot `+0x138` of the object of `DAT_006cfee0`, keyed by
the thing's kind byte at `+0xf5`:

```c
/* 0x49bf10, the thing constructor */
thing->def = (*(code **)(*DAT_006cfee0 + 0x138))(thing->kind);  /* thing->kind at +0xf5 */
thing->health = *(u16 *)(thing->def + 0x91);                  /* full health */
```

The sibling constructor `0x49e770` uses virtual slot `+0x160` for its own kind
family and takes the same full-health word from `+0xa2` instead. `0x49deb0`
zeroes a slot; `0x49df70` is the only routine that fills one, and it does so
from a converted record whose per-field "changed" flags sit at `+0x04`,
`+0x08`, `+0x0C`, `+0x10`, `+0x18`, `+0x1C`, `+0x24`, `+0x28`, `+0x2C`,
`+0x30`, `+0x34`, `+0x38`, `+0x3C`, `+0x40`, `+0x5C`, `+0x60` and `+0x64`:

| converted record | slot | meaning |
| --- | --- | --- |
| `+0x2A0` | `+0x91` | full health (u16), flag `+0x30` |
| `+0x290` | `+0x93` | repair per update (u16), flag `+0x34` |
| `+0x2A2` | `+0x8F` | one more word, flag `+0x28` |
| `+0x2A8` | `+0x95` | word, flag `+0x2C` |
| `+0x2AA` / `+0x2AC` | `+0x99` / `+0x9B` | words, flags `+0x38` / `+0x3C` |
| `+0x2A6` | `+0xAE` | word, flag `+0x64` |
| `+0x28C` | `+0x97` | dword truncated to a short, flag `+0x24` |
| `+0x2B8` | `+0xAD` | byte, flag `+0x04` |
| `+0x2BA` / `+0x2BB` | `+0xB1` / `+0xB2` | bytes, flags `+0x5C` / `+0x60` |
| name at `+0x2BC` | `+0xA9` | sound handle, flag `+0x08` |

Which shipped table feeds that record is settled for the door family. The chunk
reader `0x562CA0` walks a KWD file and reads each row into the staging buffer at
`0x736D20`; the door callback reads `0x268` (616) bytes, and `0x560D80` converts
that row into the record:

| `Doors.kwd` row | converted record | slot |
| --- | --- | --- |
| `+0x22C` | `+0x2A0` | full health |
| `+0x21C` | `+0x290` | repair per update |
| `+0x22E` | `+0x2A2` | gold price |
| `+0x234` | `+0x2A8` | manufacturing points |
| `+0x218` | `+0x28C` | a height-like word (4710 or 1228) |

`Doors.kwd` is exactly 56 + 8 x 616 bytes, and the fields line up: the health
words are 2000, 8000, 6000, 12000, 3000, 3000, 3000 and 8000 (ten times the
port's hit points, which follow the Prima table row for row), the prices are
500, 1500, 1000, 6000, 3000, 400, 1500 and 1500, and the repair words are 2, 5,
3, 20, 10, 1, 16 and 17. The price is a plain `u16` at `+0x22E`, **not** a
16.16 number at `+0x22C`: reading `+0x22C` as 16.16 only looked right because
its fraction lands on the health word (0x1F407D0 is 500.03).

`0x49c4a0` ticks one thing and applies that repair on every update:

```c
if (vtable_call_0x28(thing) == 0 && *(u32 *)(thing + 0x119) < now()) {  /* NextHealthGainTick */
    amount = *(i16 *)(thing->def + 0x93);
    if (amount != 0) {
        limit = *(u16 *)(thing->def + 0x91) - *(int *)(thing + 0x40);
        if (amount > limit) amount = limit;
        if (amount != 0) heal(amount);
        *(u32 *)(thing + 0x119) += DAT_006dd618;
    }
}
```

So a damaged door heals itself by its row's repair word every update, never
past the row's health word; the timer only stops a thing being healed twice in
the same instant, and it starts at zero (set by the constructor), so the first
update after damage heals. `DAT_006dd618` is the clock step: `0x5123a0` writes
it once from a `u16` in the settings object at `+0x12b6`, and the simulation
uses it to advance every timer and as a divisor elsewhere. The port therefore
moves one word of repair per ten ticks (health in tenths, port hit points in
whole numbers), documented at `DOOR_REPAIR_PERIOD_TICKS`.

The game's own dump names the timer: `0x49dd80` prints `NextHealthGainTick %d`
from `+0x119` and `Health %d` from `+0x35`.

## Recovered: the room object's fields, from the engine's own dump

`0x4dc230` is the room-object dump. It prints a common header and then one
per-room-type block, so its `printf` labels map the room structure directly.
The object is packed, not aligned: the per-type blocks overlay the same bytes
from `+0x49` on, which is why the same displacement means different things for
different room kinds.

The common header, as printed:

| offset | width | label |
| --- | --- | --- |
| `+0x4` | u16 | Room_TagId |
| `+0x6`, `+0x8` | u16 x2 | PlayerRoomListNode |
| `+0xa` | u16 | CreatureList |
| `+0xc` | u16 | ObjectList |
| `+0xe` | u16 | AutoPlacedObjectList |
| `+0x10` | u16 | DeadBodyList |
| `+0x18` | u8 | TypeId (the room kind used in every room switch) |
| `+0x1d` | u16 | PlayerId |
| `+0x1f`, `+0x21` | u16 x2 | RoomManagerNode |
| `+0x23`, `+0x25` | u16 x2 | ChangedAreaRoomListNode |
| `+0x27`, `+0x29` | u16 x2 | CentrePos |
| `+0x2b`, `+0x2c` | u8 x2 | NavigationPos |
| `+0x2d`, `+0x2e` | u8 x2 | FirstSlab |
| `+0x2f`, `+0x30` | u8 x2 | LastSlab |
| `+0x31` | u32 | Closing |
| `+0x35` | u32 | Health |
| `+0x41` | u32 | DiscoModeActive |
| `+0x45` | u32 | SData_DiscoModeStartedOnGameTick |
| `+0x64` | u16 | TotalCapacity |
| `+0x66` | u16 | TotalFighterCapacity |
| `+0x68` | u16 | UsedCapacity |
| `+0x6a` | u16 | UsedCreatureCapacity |
| `+0x6c` | u16 | UsedObjectCapacity |
| `+0x6e` | u16 | UsedDeadBodyCapacity |
| `+0x70` | u32 | GameTickLastUpdated |
| `+0x74` | u32 | GameTickStartFight |
| `+0x78` | u32 | GameTickFightDuration |
| `+0x7c` | u8 | MinimumRoomFightDurationSeconds |
| `+0x7d` | u8 | SpecialTileOffset |
| `+0x7e` | u32 | SparkPosition |
| `+0x82` | i16 | SparkPositionUpdate |
| `+0x84`, `+0x85` | u8 x2 | SparkSlab |
| `+0x86` | u8 | SparkEdge |
| `+0x87` | u32 | BeingDeleted |
| `+0x8b` | u32 | GameTickLastFightEffect |
| `+0x8f` | u32 | RoomWallAlignmentMapX |
| `+0x93` | u32 | RoomWallAlignmentMapY |
| `+0x97` | bit 0 | Destroyed |
| `+0x98` | u32 | Orientation |
| `+0x9c` | u32 | GameTickLastOnChangeSize |
| `+0xa0` | u32 | Functional |
| `+0xa4` | u16 | Size |

And the per-type block of each kind the dump covers:

| kind | room | fields |
| --- | --- | --- |
| 1 | Treasury | `+0x49` GoldTally |
| 3 | Entrance | `+0x49` GameTickLastGenerated, `+0x4d` CreaturesGeneratedSinceLastClaim |
| 4 | Hatchery | `+0x49` GameTickLastGenerated, `+0x4d` GenerationSpeed, `+0x51` ChickensGenerated |
| 5 | Dungeon Heart | `+0x49` GoldTally, `+0x4d` Destroyed, `+0x51` SuckGold, `+0x55` EffectCounter (u8), `+0x56` RegenerateHealthCounter (u8), `+0x57` LastGameTickHealth (u32), `+0x5b` GameTickStartedConstructionSequence, `+0x5f` GameTickLastGeneratedDamagedSFX |
| 6 | Library | none |
| 8, 0x11 | Bridge | `+0x49` FlagToBurn |
| 9 | Guard Post | `+0x49` Left, `+0x4b` Right, `+0x4d` Top, `+0x4f` Bottom (four u16) |
| 10 | Workshop | `+0x49` SteamEffectCounter, `+0x4d` SmokeEffectCounter, `+0x51` LavaBubblingEffectCounter, `+0x55` LavaSpillEffectCounter, `+0x59` MaxCrates |
| 0xb | Prison | `+0x49` DripEffectCounter (u8), `+0x4a` FliesEffectCounter (u8), `+0x4b` SafeCreatureCapacity (u16), `+0x4d` PrisonJailBroken, `+0x51` DoorTileX, `+0x55` DoorTileY, `+0x59` Activation, `+0x5d` DoorOpen, `+0x61` DelayAutoCloseDoorCount (u8) |
| 0xc | Torture | `+0x49` DripEffectCounter (u8), `+0x4a` FliesEffectCounter (u8) |
| 0xd | Temple | `+0x49` Sacrifice_Items: 3 x {Type u32, TypeId u8} at a 5-byte stride; `+0x58` QueueHeadIndex, `+0x59` QueueTailIndex (signed bytes), `+0x5a` QueueLength, `+0x5b` MistEffectCounter, `+0x5c` HandIdleEffectCounter, `+0x5d` SplashEffectGameTickLastActivate |
| 0xe | Graveyard | `+0x49` DecomposeValue, `+0x4d` EffectCounter (u8) |
| 0xf | Casino | `+0x49` DripEffectCounter (u8), `+0x4a` ModeSwitch (u8), `+0x4b` PayOutPlacementX, `+0x4f` PayOutPlacementY, `+0x53` Activation |
| 0x10 | Combat Pit | `+0x49` DripEffectCounter, `+0x4a` FliesEffectCounter, `+0x4b` HatchTileX, `+0x4f` HatchTileY, `+0x53` GameTickLastFight, `+0x57` PitLiftId (u16) |
| 0x12 | Hero Gate | `+0x49` EntranceTileX, `+0x4d` EntranceTileY |
| 0x13 | Hero Gate Tile | the same two words |
| 0x15 | Hero Gate Front End | `+0x49` GemHolderSoundHandle, `+0x4d` GemHolderTagId (u16), `+0x4f` NoChains (u8), `+0x50` 8 x ChainTagId (u16, stride 2), `+0x60` FrontEndTick |

The six hero-gate terrain rows map one-to-one to records 18..23: Hero Gate
(28), Hero Gate [ Tile ] (29), Hero Gate [ 2x2 ] (33), Hero Gate [ FrontEnd ]
(34), Hero Stone Bridge (36) and Hero Gate [ 3x1 ] (37). Shipped maps author
these tiles on player 1 (the Good Player), with a few 2x2 tiles on another
owner, and the tile's owner carries into the room list.

Two things follow that matter for the port. Every effect counter in this table is
a *presentation* counter — steam, smoke, drips, flies, lava, mist — and none of
them is a yield or a rate, which is why the earlier sweep found no room economy
rule. The genuine economy state is the two `GoldTally` words (Treasury `+0x49`,
Dungeon Heart `+0x49`), `SuckGold`, the Hatchery's `GenerationSpeed` and
`ChickensGenerated`, the Graveyard's `DecomposeValue`, and the Casino's
`ModeSwitch` plus its pay-out placement tiles. The hatchery's three are now
placed (see "Recovered: how a hatchery makes chickens" below), the Casino's
rule is recovered below, and the Graveyard's is recovered above under
"Recovered: the graveyard's decompose meter".

The player object carries the lair and prison totals the job code reads:
`+0x105` LairCalculated, `+0x109` LairAvailability, `+0x10d` Lair (u16), and
`+0x10f` / `+0x113` / `+0x117` the same three for prison, all printed by
`0x473ed0`. `0x46c050` is the one function that writes the lair pair: it fills
`LairCalculated` as a done-flag and `LairAvailability` with a small status from
the generic availability query `0x4bc050`, caching the count in `Lair` — a
claimability check for the job system, not a capacity formula.

### Creatures do not take this path, but their regen tick is now placed

Creature rows are 5449 bytes and go through `0x55F170` into a much larger
definition object, not through the 732-byte converted record above, so the
creature full-health word is not read from the small slot.
`*(thing + 0xf6)` itself is the definition slot, and the door rows prove what
its `+0x91`/`+0x93` pair means.

### Recovered: the creature repair tick

`0x476600` is the creature's repair step, registered on the creature object's
tick. Its gate is the byte `+0xaf`: `0x47682b` decrements it on every call,
and the step only does its work when the byte has reached zero. When it runs
it stamps the cadence byte `ds:0x6dd618` (the same slot the room ticks divide
by, shipped 4) back into `+0xaf`, emits the six effect slots 0..5 through
`0x473800`, each with the word `ds:0x6dd970` as its parameter, and then loads
the creature pointer from `+0x8`, resolves its level (`+0x402`) and definition
(`+0x36f`), computes the level-scaled maximum health exactly as `0x4a98b0`
does (`definition+0x692`, or the percent table at
`DAT_006cf048 + 0xe1 + 2*level` above level 1), and hands
`min(missing health, ds:0x6dd97e)` to `0x4a98b0`.
So a creature's repair is the word in the global slot `0x6dd97e`, capped by
the missing health, on a five-call cycle: heal, then four decrements. That
step's call rate is the one part not measured directly — the earlier note
called it once per second and the port keeps that reading, which makes a
repair land every five seconds.

`0x6dd970` and `0x6dd97e` are fed by the script-variable setters at
`0x510e4f` and `0x510ec9`, entries **99** and **112** of the 237-entry setter
table at `0x511478`; the dispatcher indexes that table by variable id minus
three, so those setter entries are variables **102** and **115**, not the
entry numbers. Both ids *are* in `GlobalVariables.kwd`: record 102 ships
`-275` and record 115 ships `33`, and a scan of all 56 shipped
`*Variables.kld` files finds neither id, so every shipped level rides the
global pair. An earlier note here claimed the ids were absent and that the
slots therefore stayed zero; that was a misread of the table layout, and it
is contradicted both by the file and by the running game, where
`0x6dd97e` reads `0x0021` (33) and `0x6dd970` reads `0xfeed` (-275) in the
front end and in level 1 alike. So a creature below its maximum regains 33
health every fifth tick, anywhere: the step never touches the creature's room
(`+0x3b8`), so a lair neither gates the repair nor scales it, and because the
step is registered on the creature object itself, rival creatures repair too.
The six effect elements the same step emits carry -275 as their parameter.
The core applies the 33 as `CREATURE_REPAIR_HEALTH` in `World::step`'s income
pass and the earlier lair-count top-up is gone.

`0x4dc230` is not a regeneration module, despite what an earlier note here said.
It is the room dump described above, and `RegenerateHealthCounter %d` and
`LastGameTickHealth %d` are the Dungeon Heart's counters at room `+0x56` (u8)
and `+0x57` (u32), not creature state. In this build the only instruction that
reads the room's `+0x56` byte is that dump; the same holds for the `+0x57` word,
so no heart regeneration rate can be read out of the pair. What it does
tell us is that the heart was meant to heal on a counter, and nothing about how
much or how often.

## Recovered: how a hatchery makes chickens

The hatchery is the first room whose economic timer closed. Its state is the
three fields the dump names: `+0x49` GameTickLastGenerated, `+0x4d`
GenerationSpeed and `+0x51` ChickensGenerated.

`FUN_004d2fc0` builds them. It writes the current game tick to `+0x49`, zeroes
`+0x51`, sets `Functional` (`+0xa0`) to 1, and computes

```
+0x4d = DAT_006dd614 * DAT_006dd618
```

`DAT_006dd618` is the level's cadence (4, record 223 `+0x1182` through
`FUN_005123a0`), so the setting counts in cadence steps. `DAT_006dd614` is game
setting 18: the settings block starts at `0x6dd5d8` (`DAT_006cf048`) and holds
id N at `0x6dd5d8 + (N-3)*4`, which makes id 18 its sixteenth dword.

`FUN_004d3000` is the tick the room manager calls:

```
if (room+0x4d + room+0x49 <= now) {
    FUN_004d3480();          /* lay one chicken */
    room+0x49 = now;
}
return 1;
```

`FUN_004d3480` counts the `Chicken Coop` things (object kind `0x23`) on
the room's tiles as the pattern, creates a new chicken with
`FUN_004ae5f0(0x2f, owner, pos)` and increments `+0x51` when creation succeeds.

`FUN_004d33d0` is what a resize costs. It loads the double at `0x65ea98`
(`0.315477776`, that is `ln 2 / ln 9`, so a full nine-tile hatchery halves the
base time) and computes

```
speed = (int)(DAT_006dd614 / pow(size, 0.315477776)) * DAT_006dd618
```

The cast truncates toward zero: `0x626e60` (`__ftol`) sets the x87 control word
with `or ah, 0x0c`. `FUN_004d3040` is the same recompute reached with the value
already on the FPU stack (`__ftol() * DAT_006dd618`).

Setting slot 18 is the global at `0x6dd614`: the init `0x4d2fc0` reads it at
`0x4d2fd1`, multiplies it by the level cadence and stores the result in
`+0x4d`, and the resize handler `0x4d33d0` reads it at `0x4d33d3` before the
same multiply. The only writer in the executable is `0x510b1d`, the 13-byte
stub `mov [0x6dd614], eax; mov eax, 1; ret 4`, and that stub is table entry
15 — variable 18. Record ids reach the dispatcher unchanged (below), so
`GlobalVariables.kwd` record 18 feeds the slot, the shipped record carries
16, and none of the 280 shipped `.kld` files overrides it. Trigger-table
entry 15 (variable 18) is that same stub; only entries 1..14 (variables
4..17) are the no-op default.

The port carries the arithmetic as `hatchery_generation_ticks(tiles, base)`
with `HATCHERY_BASE` = 16 and keeps its capacity-based food model until
chickens become real objects the timer can lay.

### The upper setter block: variable id to slot

The dispatcher at `0x510af0` is three instructions over the record pointer
(`mov ecx,[esp+4]; mov eax,[ecx+0x14]; mov ecx,[ecx+0x10]`), then `add
ec,-3; cmp ec,0xec; ja default; jmp [0x511478+ecx*4]`: the table is indexed
by variable id minus 3, range-checked to ids 3..239. Reading every stub's
own store gives the map: entry `id-3` writes slot `id` for ids 3..24
(`0x510b10` slot 3, `0x510b1d` slot 18 `0x6dd614`, `0x510b2a` slot 19
`0x6dd618`, `0x510b37` slot 20 `0x6dd61c`, `0x510b44` slot 21, `0x510b51`
slot 22 `0x6dd624`, `0x510b5e` slot 23, `0x510b6b` slot 24), while ids
25..27 run one slot high (`0x510b78` slot 26, `0x510b85` slot 27,
`0x510b92` slot 28) and the tail drifts further (29 → slot 31, 30 → slot
32). Slot 25 (`0x6dd630`) is variable 178, whose table entry routes to
`0x51113a`; it stores the shipped 1000 used by `Increase Gold`. Entries
1..14 (variables 4..17)
are the no-op default, so those ids are stored by the low chain instead.

The routing is identity, not "record N to slot N - 2". Three independent
facts pin it: variable 27 ships 10000, the `0x511478` entry for 27 is
`0x510b92`, and `0x510b92` stores `0x6dd63c`, which `0x49b5a9` loads as the
`Increase Gold` budget; variable 28's 50000 reaches `0x6dd640` the same way
for `Mana Boost`; and variable 86's 12 reaches the gate byte `0x6dd953`
through the entry for 86. The low chain agrees — the dig amounts line up
with the shipped -5000/-130/-8 only when record N arrives as id N, and the
byte writers are variables 174..176, not 176..178. The old "two behind"
note came from matching values to readers: 25 sits at record 20 and also
feeds a hatchery-looking read, but 25 belongs to slot 20, whose mine
handler reader adds it to the owner's counter at `0x48f0b7`.

The `Level+0x1ed4` fill, its routing and its appliers are recovered (below).
The
single-word slots are all zero at startup — the
initialiser at `0x4fe54f` zeroes the block with `rep stosd` (decoded at file
`0xfd94f`: `mov edi,0x6dd5d8; ...; rep stosd`), and an image-wide scan finds
no `mov [slot], imm32` for any slot 3..34 — so every nonzero slot value
must arrive through its setter. The experience word proves that routing
runs: it sits at zero after init, the game pays 8 XP a tick, and its only
writer anywhere in the image is variable 179's stub. Two corrections fall out. First, the hatchery base above is 16, not 25.
Second, setting slot 19 (`0x6dd618`) is not a file setting: variable 19
ships nowhere, and the slot's live writer is the level loader `0x5123d8`,
which stores the `u16` at `level+0x12b6` — the level record's `+0x1182`
cadence word, 4 in every shipped level. That is why 212 sites divide or
multiply by it, and it is the interval `FUN_004d10a0` scales the walk by.
Variable 21's 4 goes to slot 21 (`0x6dd620`, a per-creature cooldown added
at `0x45415f`), not to the walk. The portal walk's interplay with the
arrival charge (`+0xb65`) is traced in the portal section above, while the
port keeps its own draw pacing.

### The chicken-laying gate (`0x4d3726`)

The hatchery tick's second call is the gate: `0x4d3726` calls `0x4da430`,
which maps the room's `+0x1d` owner word through the table at `0x6d95c8`
to a player struct (unclaimed tiles fall through to the human Keeper's
slot, the way the feeding path reads them), then loads byte
`[player + 0x1c1]` and compares it with byte `0x6dd953`. A stale jump
table labeled that byte "IGenerator"; it is variable 86's cell in the
upper block's byte region, written by the stub at `0x510dbb`
(`mov [0x6dd953], al`), which table entry 83 selects for variable 86. The
shipped global is 12 and none
of the 280 shipped `.kld` files overrides it. The tick lays only while the
byte stays below 12, then checks `si == [room + 0xe]` at `0x4d373f` before
calling the creation helper `FUN_004ae5f0(0x2f, owner, pos)`. The eater at
`0x4d38d0` then gates on the same id (`cmpb $0x2f, 0x12b(%esi)` at
`0x4d38ef`, bailing at `0x4d39da` otherwise) — even though `Objects.kwd`
row 47 names id `0x2f` `Egg`, the type byte on a laid chicken is `0x2f`,
while the pattern search below uses kind `0x23` (`Objects.kwd` row 35,
`Chicken Coop`). The meal itself applies through `0x4a8b20`, a
three-dword accumulator (`thing+0x10f += a`, `+0x113 += b`, `+0x117 += c`):
the eater passes `{0x13e8, 0, 0x6dd989<<8 - thing+0x10b}`, so the first
word takes a flat 5096 while the third mixes the byte global `0x6dd989`
with `thing+0x10b`. The three field identities and both operands stay
unrecovered, so the port keeps its whole-chicken bite model. The `+0x1c1`
byte's own setter is `0x4d3470`: the raiser at `0x4b6527` runs only after
`0x493fc0` returns nonzero for the thing, and both lowerers (`0x4b656b`,
`0x4ab9bd`) call it only when `0x493fa0(thing, ...)` accepts it — and
`0x493fa0`/`0x493fc0` both refuse anything whose `thing+0x12b` is not
`0x9` (`0x493fa0` stores its argument at `+0x149` on the row-9 things, which
the hatchery path later copies onto arrivals at `0x4d3777`). The two
callers pass 1 on creation (`0x4b6517`) and 0 on removal (`0x4b6557`),
and `0x493fc0` returns the stored bit — so `+0x149` is a liveness bit
and `+0x1c1` counts the live `Objects.kwd` row-9 things. Row 9 is `Chicken`
(record 8 in the file; every id in these tables is the 1-based row, the
same numbering that makes `0x23` row 35 `Chicken Coop` and `0x2f` row 47
`Egg`), so the counter is the map-placeable chicken object, a different row
from the `0x2f` egg a hatchery lays.
The second gate counts the coops
on the room's tiles (`0x4d3755..0x4d377c` walks the `+0xe` chain through
`+0x129`, counting `+0x12b == 0x23`) and picks the
`(rand % count) + 1`-th as the new bird's pattern
(`0x4d37b7..0x4d37e6`). The room-`+0xe` half of the gate is the coop
list head, still unrecovered beyond that. The port applies the shipped 12
as a per-side live-chicken ceiling (`CHICKEN_CAP_PER_SIDE`) beside the
room's two-per-tile blurb.

The second-half spawn path resolves one step further: `0x44e4c0` is a
pure tile resolver — it masks `roomtile+2` with `0xfff` and indexes
`0x6d95c8` to the thing there (`mov 0x2(%ecx),%ax; and $0xfff,%eax;
mov 0x6d95c8(,%eax,4),%eax; ret`). The `*0x1d8` virtual ahead of it takes
the room's `+0x2d`/`+0x2e` bytes as tile coords, so that pair walks from
tile coords to the thing on a neighbouring tile; the `*0x388` virtual
past it is the same tile-session call shape with one more argument: the
portaler pushes four dwords (three fixed-point coords, then the owner
word from `room+0x1d`) plus a leading small int, and the sibling caller
at `0x4d48a6` passes `0x15d` in that slot where the portal path passes
`[room+0x19]+0x425`. So `+0x2d`/`+0x2e` name the tile, `+0x1d` its owner,
and the leading value selects what to do there; the portal's value and
the object behind `+0x19` stay unrecovered, so the spawn side stays
unmodelled. `room+0x19` is the room definition pointer (the room-info
note names it), so `[room+0x19]+0x425` is per-kind definition data, not
per-instance state — but the definition's `+0x425` word itself is still
unread.

### The chicken placement pick (`0x4d3480`)

`0x4d3480` enumerates the room's tiles (`+0x2e`/`+0x2d` extents through
the `*0x1d8` tile walk) and keeps those where `0x44c330(0x4e)` returns 0.
`0x44c330` walks the passed tile's stacked-thing chain and returns 1
when one entry maps through `0x6d95c8` to a class-2 thing (`+0x12 == 2`; class 2
is the object/furniture class — class 4 is creatures per the `0x44b4f0`
line-of-sight note) with `+0x12b == 0x4e`; id `0x4e` is `Objects.kwd`
row 78, `Hatchery Pillar`, so the shape is a blocker test and the
candidates are the pillar-free tiles. The probe is generic: `0x44c330`
finds the class-2 thing of type `arg` stacked on a tile (0x4e free-tile
probe, 0x23 eater coop probe). The outer `inc esi; test esi,esi; jbe`
tile loop never repeats — `esi` is 1 after the first tile, so the `jbe`
falls through and exactly one tile's chain is walked per call; the chain
walk itself (`jne 0x44c34e` on the `+0xc` link) has no counter.
The pick is uniform: the Numerical Recipes LCG (`imul 0x19660d`,
`add 0x3c6ef35f`, `ror 0xd` at `0x4d3542..0x4d3556`) selects
`(rand % count) + 1`, and a second enumeration walks to that ordinal.
The port picks uniformly over its free tiles with its own generator.

### The portal walk's two halves (`0x4d10a0`)

`0x4d10a0` is the room tick: `ecx` is the portal room thing, which the
entry proves by passing it straight to `0x4da430`, the owner lookup that
reads `+0x1d` into the thing table at `0x6d95c8`. It skips rooms whose
`+0x1d` owner word equals the word at
`0x6dd5d0` (cached once at `0x5079d9` from `[game+0x84]+0x102d`, with
`0x6dd5d4` from `[game+0x84]+0x4` beside it). The displacement has no
writer because it is not a field of the local player at all: the player
manager `0x4b80f0` allocates seven player things of `0x1029` bytes each
(`0x4b810a..0x4b8199`) and writes each element's slot number 1..7 at
`+0x1000`, so `+0x102d` is exactly the next element's `+0x4`. Reading
`[local+0x102d]` therefore returns **player slot 1's thing id** — the
next record's own id — while `+0x4` returns the local player's. Slot 1 is
also the slot the player reset gives the special setup
`Herowall_LevelDefault` (`0x4af690` compares `+0x1000` with 1 and loads it
through `0x4b88f0`), and the level spawner `0x514d35` hands this same
word out as an owner while `0x4fa960` walks that slot's chains through
`+0x102f` (its `+0x6` link). The uses line up with a side no Keeper
controls: the dig step `0x48eb10` charges its rock amount (-5000) when a
tile's owner equals this word, Make Safe `0x49b270` accepts a neighbour
owned by the user *or* by it, and `0x4d0129` substitutes it for every
nonzero room owner. So the word is a player slot that the game treats as
not-a-Keeper's. It is the side the level's hero party belongs to: the
reset writes `Herowall_LevelDefault` into that slot's party name, and
`0x4b88f0` walks nine party slots looking up `Part%s%d` in the level
data, so the party is a real per-player party. The spawns that hand the
word out are the ones that make creatures no Keeper paid for: the level
object at `0x514cf0` (tile `+0x10`/`+0x14`, a creature type byte at
`+0x1e`, a second byte at `+0x1f` and a random 0..0x7ff jitter) passes
it as the new creature's owner, and so does the creature branch at
`0x4804b4..0x4804e5`, gated on the definition's `+0x686` bit `0x8000`.
Its tiles take the non-Keeper branch at `0x43908e` and `0x448f6d`. The
port keeps heroes as its own side and calls the word the neutral word.
`0x43908e` masks an owner field to twelve bits
(`and $0xfff`) before comparing it with `0x6dd5d0`, so the word is an
owner id. The second gate skips any room whose owner thing (`0x4da430`'s
result) has a nonzero word at `+0x132` (`0x4d10be..0x4d10ca`). That word
is recovered: the player dump at `0x4b3d31` prints it as
`KilledByPlayerId` (format string `0x6920e4`), with `+0x134` as
`CreaturePossessed` (`0x6920c8`), and the level reset zeroes it
(`0x4af32c`, and `0x4924de` for the object class). The killed-player
handler `0x4b1d90` starts by returning unless it is nonzero, and
`0x4b6590` is the setter that stores a u16 argument there beside the
clock. So the gate is "a killed player's portal rooms stop walking". The
value is a player thing id, not a counter: trigger kind 47 (`0x4bdbdb`)
reads it, refuses when it is zero, resolves it through `0x6d95c8` to the
killer's player thing and compares that player's byte at `+0x1000` with
the trigger parameter. That byte is the player's slot number 1..7, which
the player manager writes at `0x4b8192` and the reset tests at `0x4af690`,
so the parameter selects a player slot.
Then the function runs two halves.

The word's write path is the Dungeon Heart. The only caller of the setter
`0x4b6590` is `0x49290b`, inside the type-change cleanup `0x4927b0`: when
the leaving thing's type byte `+0x12b` is `0x0d` it stores that thing's
u16 `+0x36` on its owner thing `[thing+0x2a]` and then hands the id at
`+0x137` to `0x4cfac0` together with the owner's fresh killed-by word.
Type `0x0d` is `Objects.kwd` record 13, `Dungeon Heart` (records are
1-based: that offset is what makes the documented `0x23` `Chicken Coop`,
`0x2f` `Egg` and `0x4e` `Hatchery Pillar` line up). `+0x36` itself is
written by `0x4a98b0`, the health entrance — the damaged thing in `ecx`,
the amount, a culprit u16 and a fourth word, returning the current health
when the amount is zero — which stores the culprit at `0x4a98c3` before
it applies the amount. Its callers read the culprit off the *other*
thing's `+0x28`, the owner player id that `0x414b8d` and `0x424b46`
compare owners against, so a hit records the attacker's side; the sites
that damage a thing on its own behalf (starvation and upkeep) read the
target's own `+0x28`. So `+0x36` is the last side to damage the thing,
and a heart that leaves its type stamps that side on its owner as the
killer and then runs the room at `+0x137`. The first fires only at
`last + (count^2 + base) * interval` (count is room `+0x4d`, base
is slot 3 at `0x4d10d3`, interval slot 19 at `0x4d10e3`): `0x4d10f2..0x4d10fb`
computes `now >= deadline` into `[esp+0xc]` and `je 0x4d1114` tests that
flag — the `mov %ecx,0xc(%esp)` between them does not touch the flags, so
the `je` reads the `inc`'s zero result — and so skips only while the clock
is early. The `0x4d1400(1)` call and the `+0x49 = now` restamp at
`0x4d1101..0x4d1111` therefore run on the deadline tick itself and on
every later one.
The clock `0x50b3c0` and the stamp `+0x49` are engine turns; the port
counts twelve ticks a second to the engine's four, so it multiplies the
whole wait by three (`TICKS_PER_ENGINE_TURN`).
The count is the room's own admissions, not the side's army: the same
object is swept by `0x4d1080`, which clears `+0x4d` and restamps `+0x49`
when the room is set up, and `0x4d1a31` increments `+0x4d` on the room
right after `0x4d1de0` returns a built creature (`0x4d1d8f` does the same
for a player thing). So a portal throttles itself on how many it has
admitted, and two portals of one side keep separate schedules. The port
models exactly that: `World::portal_walks` and each rival's copy hold one
`PortalWalk { stamp, admitted }` per connected portal room, keyed by the
room's first tile in scan order, and a room that goes away takes its
record with it. A save stores them as `portal_walks` and
`rival_portal_walks` lines; older saves' single `portal_walk_at` stamp
seeds every room with no admission count.
The second fires only on exact equality at `0x4d1145..0x4d1147` (`sete`):
`now == last + (count^2 + base - 3) * interval` — twelve ticks before the
restamp at shipped values; the `3` is three engine turns at the session
pacer's four turns a second, which is twelve port ticks — then calls
`0x4d1400(0)` and requires a
nonzero word at `[room+0x19]+0x425`, a `*0x1d8` virtual call on the
`+0x2d`/`+0x2e` bytes, and `0x44e4c0` before spawning. The flag in
`0x4d1400` gates the `0x4d1220` attraction refresh: the entry at `0x4d1425`
compares the stack arg with zero and skips the `0x4da430`/`0x4d1220` call
when it is zero, so the first half refreshes every qualifying slot's
`+0xb5d` to `0xa000` (the `movl $0xa000,0x4(%ecx)` at `0x4d13c0`, slot+4
from the `0xb59` base) while the second half draws without refreshing.
The object behind `+0x19`, the `+0x425` flag and the virtual target are
unrecovered, but the branch cannot run anyway: before any of that it tests
`cmp dword [0x749814], 3` / `jb` at `0x4d11d5`, and an image-wide scan finds
nine reads of `0x749814` and no write at all. The global is BSS, so it is
zero in the shipped executable and the twelve-tick-early block is dead there
(only an external multiplayer module could set it). The port therefore walks once the clock
reaches the deadline (`<` guard) with the restamp-first ordering; the split is
not a missing single-player behaviour, since the second block's only draw is
the dead early spawn.
Below-deadline entry to `0x4d10a0` is unrecovered (an image-wide scan
finds no direct `E8` caller; the only pointer is at file `0x2917c7`): room
ticks dispatch through the room-kind table's code pointers, so the caller
is a virtual tick with no static edge. Every early tick runs the
fall-through, but its only draw is that `0x749814`-gated spawn, so with the
cell at zero the early path is inert and the first block's reached-deadline
charge plus restamp is the whole single-player behaviour.

### The room's owner word (`+0x1d`)

The room dump names `+0x1d` `PlayerId` and the pair at `+0x6`/`+0x8`
`PlayerRoomListNode`, while the player dump calls its `+0x36` `RoomList`.
A room therefore belongs to a player through a 16-bit id, not through its
tiles. The id is the owner player thing's own `+0x4` (`TagId`), the same
word the portal tick compares with `0x6dd5d0`. Only four instructions in
the image write it, and they cover construction, hand-over and unlink:

* **Construction.** `0x4d88b0` is the room constructor; it sets vtable
  `0x65eaa4` and zeroes `+0x1d` at `0x4d88d9` with the rest of the header.
  The room pool is built at `0x4e1010`: 672 records of `0xa6` bytes
  (`0x1b3c4` allocated, one count word plus `0xa6 * 0x2a0`), each
  constructed by `0x4d88b0` and destroyed by `0x4d8910`.
* **`Room::Init` `0x4d8920(kind, ownerId)`.** The only direct call is
  `0x4e14ef`. The first argument's low byte becomes the kind at `+0x18`, the
  definition is fetched from `[0x6d850c]`'s vtable slot `+0x98` into
  `+0x19`, and the second argument becomes `+0x1d` and is spliced in at the
  head of that owner's `+0x36` chain: the room's `+0x8` takes the old head,
  the old head's `+0x6` takes the room id, and the owner's `+0x36` takes it
  too (`0x4d8992`, `0x4d89bb`, `0x4d89c6`).
* **`Room::UnlinkFromOwner` `0x4d8f20`.** Removes the node from that chain
  through `+0x6`/`+0x8`, clears both link words and zeroes `+0x1d`
  (`0x4d8fb6`).
* **`Room::SetOwner` `0x4da790(newOwnerId)`.** Decrements the old owner's
  byte at `+0xffd`, unlinks, splices the room at the head of the new
  owner's `+0x36` chain, stores the new id in `+0x1d`, increments the new
  owner's `+0xffd`, and tells the class manager (`0x74b100`, vtable slot
  `+0x24`) with the room definition's `+0x449`, the room's `+0x14` handle
  and `0xf7`; the returned handle replaces `+0x14`. So `player+0xffd` is the
  owned-room count; the player constructor zeroes it at `0x4af2c9`.

Its callers are the places a room changes hands:

* **Action 49 `Change Room Owner`**, handler `0x50d63b` (byte table
  `0x50d76c` entry 48 selects pointer-table row 24 at `0x50d700`). The
  record is `[0][player][0][0][x u16][y u16]`; the player byte is the
  1-based index into the seven records at `Level+0x84` (stride `0x1029`, so
  the record is `[Level+0x84] + (player-1)*0x1029`), and the tile is
  1-based. It resolves the tile through the tile manager's `+0x1d8`, looks
  the tile's thing up through `0x44e4c0`, needs that thing's id word to be
  nonzero, then compares the room's `+0x1d` with the player record's `+0x4`
  and calls `SetOwner` only when they differ; it returns 1, or 0 when the
  tile carries no thing.
* **The room's health.** `0x4da440(delta, newOwnerId)` accumulates a signed
  dword into `Health` (`+0x35`), clamps positive health to the per-kind
  info's `+0x1ad * Size` (`+0xa4`), and when health falls to zero or below
  calls `SetOwner(newOwnerId)` and resets health to that info's
  `+0x1ab * Size`. Its callers are the damage and heal sites at `0x48f9bd`,
  `0x48fa51`, `0x48fed3`, `0x4d9cb0`, `0x4e17eb`, `0x4e1ce4`, `0x5005be`
  and `0x514fda`. This is the room-level counterpart of tile ownership: a
  room loses its owner when its health runs out, not when its tiles are
  taken.
* **Player removal.** `0x4cfd70` in the abandon/elimination path hands a
  departing player's rooms of every kind but the Dungeon Heart (5) to the
  id in its stack argument. The two loops at `0x4cffd3` and `0x4d0456` hand
  them to the neutral word `0x6dd5d0` instead, keeping the heart (5) and the
  hero-gate kinds `0x12`..`0x17` out of the hand-over. All three walk
  `player+0x36` through each room's `+0x8`.

## Recovered: the room descriptor table, and how a casino pays

The room kinds are dispatched from a packed table at `0x693ddb` (file
`0x2917db`), one `0x29`-byte row per kind, starting at kind 4 (Hatchery) and
running through kind 0x15:

```text
+0x00  u8   kind
+0x01  u32  init
+0x05  u32  resize handler
+0x09  u32  resize handler
+0x0d  u32  resize handler
+0x11  u32  unused (zero in every row)
+0x15  u32  tick
+0x19  u32  use-action id (0 = none)
+0x1d  u32  second action id (nonzero only for Heart 0x47, Prison 0x72, Torture 0x7f, Temple 0x65)
+0x21  u32  nonzero only for Hatchery 6, Heart 5, Prison 3, Temple 4
+0x25  u32  nonzero for Hatchery 2, Library 3, Training 4, Workshop 5, Guard 6,
            Torture 7, Temple 8, Casino 9, Prison 22
```

Rows `0x12`..`0x15` lie past the seventeen shipped `Rooms.kwd` records the
port models, so their names rest on the earlier reading of the table: `0x12`
and `0x13` share init `0x4d3db0` and differ only in one resize handler, `0x14`
is empty, and `0x15` has its own init `0x4d4760` and tick `0x4d47e0`.

The `+0x1d` second-action word is non-zero in six rows: Portal `0xc2`, Heart
`0x47`, Prison `0x72`, Torture `0x7f`, Temple `0x65` and Combat Pit `0x86`; in
those rows it equals `+0x19`, the use action. The `+0x25` word runs 2..9 in
build order for Hatchery, Library, Training, Workshop, Guard, Torture, Temple
and Casino and is 22 for the Prison, which reads like a slot index rather than
a rule. `+0x1d` is read by the getter at `0x4dbe70`, which takes a room and
looks the row up by its kind byte; `+0x25` is read by `0x4ddf30`'s mode-0
room-work path and tested against the creature's permission list by
`0x48c1f0`. Both are recorded as values, not names.

The dispatch code addresses a row as `kind * 0x29 + 0x693d37`, an anchor four
rows before the first real row (`0x693ddb`), so the `+0x19` and `+0x1d` words
are at offsets `0x19`/`0x1d` in each `0x29`-byte row. The table's `.data` VMA
`0x693d37` maps to file offset `0x291737`
(`0x27ca00 + (0x693d37 - 0x67f000)`). Kinds 0..3 resolve into the level-name
string data just before the table, so nothing below 4 is a usable kind. The
`+0x19` word cannot be an object size — the Casino tick reads
`+0xa4` of its own object. Its getter is `0x4dbe30`; the interaction code at
`0x46d7cb`, which resolves the thing under the cursor through the game vtable
`+0x1d4`, posts the value through `FUN_00471c10`, which queues a message on the
object, and the sibling getter `0x4dbe70` posts `+0x1d` the same way at
`0x46d622`. The values are action ids: the Casino's `0x8e` is the id its tick
forces on gamblers through `FUN_00483240`. So `+0x19` is the action a creature
is given when told to use that kind of room; rooms with no such action (both
bridges, the graveyard, the gates) carry 0. Which action each remaining id
names is not recovered here.

This corrects an earlier reading of this document: the row at `0x693f9e`,
kind 0xf, is the Casino — init `0x4cc380`, resize `0x4cd180` three times, tick
`0x4cc3a0`, constant `0x8e`. The adjacent row at `0x693fc7`, kind 0x10
(Combat Pit), is init `0x4cda80`, tick `0x4cdab0`, constant `0x86`; the two
were swapped.

Reading all 18 rows gives the full dispatch map (R1..R3 are the three resize
handlers; `+0x11` is zero in every row):

```text
kind  room            init      R1        R2        R3        tick      act
0x04  Hatchery        4d2fc0    4eb320    4d33d0    4d3430    4d3000     92
0x05  Heart           4cebc0    4cec20    4eb320    000000    4cf020     71
0x06  Library         4e7b00    4d6950    4d6290    4d69a0    4d5930     53
0x07  Training Room   4e7b00    4e7ad0    4e7a50    4e7ad0    4e7a40    108
0x08  (bridge)        4d5330    4eb320    4eb320    4eb320    4cc0d0      0
0x09  Guard Room      4d5330    4d2f90    4d2f90    4d2f90    4d2cd0     97
0x0a  Workshop        4e9610    4ea4c0    4ea140    4ea570    4e9710     63
0x0b  Prison          4d7a20    4d7d20    4d7c50    4d7d50    4d7be0    114
0x0c  Torture Chamber 4e7b00    4e6b80    4e6ad0    4e6b80    4cdab0    127
0x0d  Temple          4e63c0    4e6020    4e6020    4e6020    4e5ee0    101
0x0e  Graveyard       4d2330    4d2340    4d24c0    4d2660    4d2380      0
0x0f  Casino          4cc380    4cd180    4cd180    4cd180    4cc3a0    142
0x10  Combat Pit      4cda80    4cdf70    4cdd70    4cdf70    4cdab0    134
0x11  Stone Bridge    4d5330    4eb320    4eb320    4eb320    000000      0
0x12  Hero Gate       4d3db0    000000    4d3dd0    000000    000000      0
0x13  Hero Gate       4d3db0    000000    4d4ff0    000000    000000      0
0x14  (empty row)     000000    000000    000000    000000    000000      0
0x15  ?               4d4760    4d4790    4d40a0    000000    4d47e0      0
```

The last column is the use-action id; `0x08` (bridge, 0), `0x0e` (graveyard,
0) and the gate rows show the zero case.

The names follow the shipped record ordering, which the anchored rows confirm
(Hatchery 4, Heart 5, Prison 0xb, Temple 0xd, Graveyard 0xe, Casino 0xf,
Combat Pit 0x10). The 8..10 naming rests on that ordering alone: row 8's tick
`0x4cc0d0` walks the room's tiles every `5 * setting19` ticks and row 0x0a's
`0x4e9710` is just as busy, so neither body by itself proves which is the
bridge and which the Workshop. The Torture Chamber (0x0c) and Combat Pit
(0x10) share the tick `0x4cdab0`, which fits both being rooms that act on their
occupants; that shared tick counts down a per-room byte at `+0x49`, then acts
on the room's owner at `+0x421`. It calls no health entrance itself
(`0x50b3c0`, `0x4dd3a0`, `0x44d110`, `0x472f30`, `0x44cc60`), so any damage
lands through whatever it posts, not here.

The real `0x4cc380` zeroes `+0x4a` (ModeSwitch), `+0x4b` and `+0x4f` (the
pay-out placement tile), `+0x39` and `+0x3d` (the two mode counters), `+0x41`
(the running-effect flag), `+0x53` (Activation) and `+0xa0` (Functional).

`FUN_004cc3a0` is the Casino tick. Every `12 * [player+8]` ticks it picks a
random tile of the room through the LCG, spawns effect object `0x140` (the
gambling prop) and arms `+0x3d`. When `+0x3d` is set it walks the creature
list for the gamblers — the ones whose action is `0x96` — sends each through
`FUN_00483240` with `0x8e`, clears `+0x3d` and plays the machine sound. A
separate pass works the room's mode switch: for every creature in the room it
calls `FUN_004cd1d0(creature, -(settings[272] * 4))` in mode 0 and
`-(settings[273] * 4)` in mode 1. `FUN_004cd1d0` resolves the room from the
creature's `+0x3b8`, reads the placement tile at `+0x4b`/`+0x4f` and finds the
player there. A positive amount is added to that player's treasury through
`FUN_004938c0` (`player+0x149`, saturating); a negative amount is charged to
that treasury first and the remainder to the creature's owner through
`FUN_004b0f10`, capped by the owner's `+0x7e`. Both Casino calls are negative, so
they debit the treasury at the placement tile rather than credit it.

The wagering itself is the gambling job `FUN_00475ab0` (action id 0x96). It
bails out unless the creature's GoldHeld (`+0x3fa`) exceeds `|settings[273]|`.
Mode 0 adds `settings[272]` to the carried gold (`FUN_00483380`, capped by the
definition's carry limit `+0x69c`) and plays effects with `settings[274]`;
mode 1 removes `settings[273]` (`FUN_00483460`) and plays them with
`settings[275]`. After the wager it advances the LCG (`* 0x19660d + 0x3c6ef35f`,
`ror 13`) and divides by `settings[278]` (mode 0) or `settings[279]` (mode 1); a
remainder of 42 calls the big-winner selector `FUN_004ccb50(room, creature)`:
that writes a countdown `settings[280] * cadence` to `+0x3f1`, the winnings
`max(FUN_004b4c80(room), settings[282])` to `+0x3f3`, zeroes the slapped count
(`+0x3f5`), and sets the room's effect
flag `+0x41` and start tick `+0x45`. The countdown is served by
`FUN_004ccd60`: it removes `min(winnings * 25 / 100, GoldHeld)` from the
creature's carried gold through `FUN_00483460` (that function only subtracts
from `+0x3fa`), plays effect `0x473800` with a quarter of
`FUN_0047f630(creature+0x26d, 5)`, then drops `min(GoldHeld, winnings / 4)` as
one, two or three piles (cutoffs 1000 and 3000) at the creature and fires
effect `0x1388` on the room's other creatures. The arithmetic and the direction
of the deduction are recovered; whether this step is the win being paid, a
rake, or spilled coins is not, so no income claim rests on it.

None of settings 272..282 ship in this install, so the port cannot reproduce
the house edge or the winnings. It keeps the printed manual's flat
gold-per-forty-ticks-per-tile as an explicitly labelled stand-in; the room
object itself, as the table and the tick show, has no flat income.

## Recovered: the health entrance and the idle top-up

Every health change in a creature goes through `FUN_004a98b0(thing, delta,
roomTag, isSpell)`. `[thing+0x40]` is current health; a zero delta just returns
it. For a creature the positive path clamps the delta so health cannot pass
the level's definition health (`definition+0x692` scaled by the table at
`settings+0xe1+2*level`), and a negative delta is added unclamped in the
non-creature arm. The level-up at `0x4835e6` calls it with
`newMax - currentMax`, which is why the positive side is the heal cap.

`FUN_00483da0` is the thing-message handler, not an action dispatcher: the
virtual dispatcher at `0x4b7220` resolves the target thing and calls it with
the message object and payload, and it switches on the message id at `+0x25d`
(0x43..0xc2). It calls the health entrance at `0x4840e9` with
`-(definition+0x61a)` on a shared tail, and again at `0x483e9c`. Both calls
pass the creature itself as the health target and use its own definition.

Read whole, the dispatch is narrow at the top and uniform after it. Five ids
leave early: 0x4c, 0x65 and 0xbe return without touching health, while 0xce and
0xfc take the `0x484208` tail, which calls `0x491be0`/`0x4bdae0` and then
applies `-(definition+0x61a)`. The tail also calls `0x47bd50` at `0x4842a6`;
for a `0xfc` message with `+0xf0` bits 1–2 set that starts action 53 and
posts `0xfe`. For every other id the handler first asks
whether the creature is in a room. `+0x3b8` is the room thing — the casino's
`FUN_004cd1d0` reaches the placement tile `+0x4b`/`+0x4f` through it — and the
room's `+0x1d` word must equal the `+0x4` word of the payload.
With a room, kind 0xa posts message 0x43 to the creature, 0xb posts 0x78, 0xc
applies `-(definition+0x61a)` and returns at once, and any other kind posts
0x4d. With no room the byte map at `0x4842d4` covers ids 0x43..0xc2 and is
almost uniform: only 0x43, 0x78, 0x81 and 0xc2 select the handler at `0x483f24`,
which returns 0 and ends the call, and every other id selects `0x483f28`,
which posts 0x4d to the creature's own queue at `+0x24d` through
`FUN_00471c10` and continues when that succeeds.

The continuation at `0x483ff3` faces the creature with
`(payload - 0x400) & 0x7ff`, builds a three-word vector at `+0x103` from
`DAT_006b61e8`/`DAT_006b59e8` in 16.16, then serves a pending big-win countdown
(`+0x3f1` through `FUN_004ccd60`) or plays effect `0x473800` with
`definition+0x6c9`, and finally applies `-(definition+0x61a)`. So the
subtraction is that path's normal last step for every message it accepts, and
the kind-0xc branch — the Torture Chamber, kind 12 in the shipped ordering
(Prison 0xb, Temple 0xd) — is the same step *without* the facing, vector and
effect.

What `+0x61a` is is now recovered: it is the message health cost from
`Creatures.kwd` record `+0xF16`, copied through the row filler at `0x55f332`
to settings `+0x1306` and by the definition filler `0x48a431` to `+0x61a`.
The shipped 1-based column holds 100..273 across 44 rows. Its three readers
sit in this handler (`0x483e9c`, `0x4840e9`, `0x484225`); the `0xce`/`0xfc`
tail at `0x484208` negates the creature's own word into `0x4a98b0`, so it is
the flat health cost the receiver pays for accepting a message, not an attack
stat carried by the message, and it is scaled by the target's current damage
factors. The port reads the table in `creature_record_message_cost` and
applies it on accepted `0xce`/`0xfc` reactions for creatures and heroes, while
`0xfd`/`0xfe` cost nothing; torture health loss comes from state-15 think
and its record `+0x107f` delta, and creature repair comes from the
separate `0x476600` step instead.

## Recovered: the creature reaction table behind `+0x25D`

The id at `creature+0x25d` is the id of the message object embedded at
`creature+0x24d`: `0x471c10` is the poster, and it stores its id argument into
`+0x10` of that object (`0x471e5e`) after stamping the tick at `+0x18` and
clearing `+0x1c`/`+0x44`. The id indexes a 25-byte-row table whose base is
`0x6cd5a8`: row `n` sits at `0x6cd5a8 + 25*n`, and its layout is

    +0  u32  the row's handler
    +4  u32  a member offset added to the message object before the call
    +8  u32  argument
    +12 u32  argument
    +16 u32  the row's own id
    +20 u16  a small number (0xa25 on most rows, up to 0xa73)
    +22 u8   tested against 1, 3 and 7 by the readers
    +23 u8   the kind that indexes the 0x40-byte table
    +24 u8   flags (0x40, 0x42, 0x02 ...)

The `+0x17` kind takes values 0..31. The largest groups are kind 0 (48 rows),
3 (43), 18 (34) and 7 (25), and kind 13 covers exactly the five training ids.
The `+0x16` byte is 8 on 122 rows, 1 on 53, 2 and 3 on 24 each, 7 on 14, and
`0x64` on two rows (row 0 is one).

The table holds 270 rows, ids 0..0x10d, and every one is written by start-up
code: the constructor at `0x476850` writes most of them (row 0's handler at
`0x476899`, its id at `0x4768ec`, and so on), and a second constructor around
`0x479e00` writes rows `0xcc`..`0xd0` and their neighbours. So the rows are in
the image after all, as code rather than as data, and the earlier note that
only row 0 was initialised was wrong: it came from reading the table at
`0x6cd5be`, which is row+0x16, so the "row index + 1 at +19" and the
"trailing word at +23" it reported were the next row's id and `+20` word. A
read of the running process still shows every row populated before any level
loads, so the table is start-up state rather than level data.

The readers use that shifted base: `0x4712f0` and `0x497de1` test
`0x6cd5be + 25*id` (row+0x16) against 1, `0x4720da` tests it against 7, and
`0x4cef26` against 3, while `0x471d4a` reads `0x6cd5bf + 25*id` (row+0x17) as
the kind and uses it to index the 0x40-byte state table at `0x689c10` (see
below). The two dispatch sites add `0x689c14` and `0x689c34`, which are entry
0's enter and leave handler slots, so `0x471da0` calls the enter handler and
`0x471d5e` the leave handler. Kind 13 is the training entry (`0x689f50`, with
`0x475ef0`, `0x475f90` and `0x4765d0` at +4, +0x14 and +0x24), and the five
ids whose `+0x17` byte is 13 are `0x6c`..`0x70`, so those are the states that
pay the training award.

The four ids the trap-damage predicate answers for (`0xce`, `0xfc`, `0xfd`,
`0xfe`) are rows of this table, not thing kinds. All four have `+0x16` = 3 and
`+0x17` = 7; their flags are `0x40`, `0x42`, `0x42` and `0x02`, and their
handlers are `0x47b9e0`, `0x47baa0`, `0x47ba90` and `0x47bbc0`. `0x47ba90` is
a thunk to `0x47baa0`, so `0xfc` and `0xfd` share one body. The handlers chain
the four together: `0x47b9e0` (`0xce`) plays sound `0xc7`, stores the result at
`creature+0x2e`, starts job `0x34` and posts `0xfc`; `0x47baa0` waits
`definition+0x74c` ticks from the message's `+0x18` stamp, then runs the
creation path at `0x47bb7c`, which posts `0xfe` when type `0x65` cannot be
made (the call goes through the level's create-thing slot, `0x4fdfa0`
forwarding to `0x502ed0`, so `0x65` is a thing type rather than an effect;
it is the object whose `Objects.kwd` 1-based row is 101, record 100 in the
file, whose name is `Mana Vault`). The id rule that gives that is the one the
object records already show: an object type id is its 1-based `Objects.kwd`
row (`0x09` row 9 `Chicken`, `0x0a` row 10 `Call To Arms`, `0x23` row 35
`Chicken Coop`, `0x2f` row 47 `Egg`, `0x75` row 117 `Special [ Increase
Level ]`). The creation slot's other immediate type arguments fall in bands
that match the remaining table sizes in the same 1-based scheme (objects
1..137, creatures 138..181, rooms 182..204, traps 205..219, doors 220..227,
shots 228..287, effects 288..650), though only the object range has been
cross-checked against live labels. The two stores the creation path makes on
the new thing (`+0x132` word = the creator's thing id at `creature+4`,
`+0x134` dword = `0x1388`) stay raw offsets: the object dump's field map
reads `+0x132` as a dword `AutoPlaced`, so the class layout is not settled
for the object the handler receives. `0x47bbc0` (`0xfe`) returns early while
the creature has a job other than `0x15`, and otherwise calls slot `+0x1d4`
of the object
at `message+0xc`
with a position offset by `0x48c3c0(creature, 2)` through the sine/cosine
tables at `0x6b59e8` and `0x6b61e8`. The message handler `0x483da0` separates
them too: `0xce` and `0xfc` take its damage tail while `0xfd` and `0xfe`
follow the ordinary room-and-facing path (see the trap-damage note above).

## Recovered: the 32-entry creature state table at `0x689c10`

The kind byte at `+0x17` of a message row indexes a 0x40-byte table at
`0x689c10`, one entry per state, 32 states. Entry `k` starts at
`0x689c10 + 0x40*k` and holds

    +0x00  u32  the bit 1<<k
    +0x04  u32  the enter handler
    +0x14  u32  the think handler
    +0x24  u32  the leave handler
    +0x34  u32  preemption mask (see below; 0 means any state)
    +0x38  u32  k, the entry's own index
    +0x3c  u32  a second state-space id, read by `0x4736a0`/`0x473760`

`0x471c10` calls `+0x04` when the state is entered and `+0x24` when it is
left, and `0x471e90` calls `+0x14` on each AI think, so the three slots are
the state's enter, think and leave handlers. The table is written by the
constructor at `0x4745b0` and its neighbours; entry 0's leave handler is
`0x475450`, the store at `0x4745df` that earlier notes took for a base
pointer. The 32 entries were audited against `0x4745b0` and the initial
`.data`: every `+0x04`, `+0x14` and `+0x24` handler pointer matches the table
below, `+0x38` is `k` on every row, and `+0x00` holds `1<<k` (entry 0's `1`
is initialized at `0x689c10`; the constructor writes entries 1..31). The
`+0x34` masks are shown verbatim.

| kind | enter | think | leave | +0x34 | +0x3c |
|------|-------|-------|-------|-------|-------|
|  0 | - | - | `0x475450` | `0` | 2 |
|  1 | - | - | - | `0xffffffff` | 5 |
|  2 | - | - | - | `0` | 5 |
|  3 | - | - | `0x462f60` | `0x3` | 29 |
|  4 | `0x4756d0` | `0x475ce0` | `0x4765d0` | `0x8002383b` | 20 |
|  5 | `0x475d80` | `0x475e50` | `0x475e00` | `0x8002383b` | 20 |
|  6 | `0x475660` | `0x475980` | - | `0x800a3c3b` | 6 |
|  7 | - | - | - | `0xffffffff` | 6 |
|  8 | - | `0x475660` | - | `0x800a3c3b` | 6 |
|  9 | `0x475660` | `0x475940` | `0x4758d0` | `0x800a3c3b` | 12 |
| 10 | `0x475660` | `0x4759b0` | - | `0x8002383b` | 5 |
| 11 | `0x4756d0` | - | `0x4765d0` | `0x8002383b` | 22 |
| 12 | `0x476570` | `0x476600` | `0x4765d0` | `0x8002383b` | 18 |
| 13 | `0x475ef0` | `0x475f90` | `0x4765d0` | `0x8002383b` | 21 |
| 14 | `0x476400` | `0x476480` | `0x4765d0` | `0` | 16 |
| 15 | `0x4760f0` | `0x476230` | `0x476160` | `0` | 17 |
| 16 | `0x475820` | `0x475660` | `0x4765d0` | `0` | 21 |
| 17 | `0x4759f0` | `0x475ab0` | `0x475c70` | `0x8002383b` | 19 |
| 18 | - | - | - | `0x3` | 6 |
| 19 | - | - | - | `0x8002383b` | 5 |
| 20 | - | - | - | `0x800a3c3b` | 6 |
| 21 | - | - | - | `0x80123b7b` | 6 |
| 22 | `0x4754e0` | `0x475550` | `0x475670` | `0xffffffff` | 4 |
| 23 | - | `0x475660` | - | `0xffffffff` | 5 |
| 24 | - | - | `0x458a80` | `0xffffffff` | 6 |
| 25 | `0x457920` | - | `0x457940` | `0x801a3f7b` | 6 |
| 26 | - | - | `0x470a80` | `0xffffffff` | 5 |
| 27 | - | - | - | `0xffffffff` | 5 |
| 28 | - | `0x4756a0` | - | `0xffffffff` | 5 |
| 29 | - | - | - | `0xffffffff` | 5 |
| 30 | - | - | - | `0xffffffff` | 5 |
| 31 | `0x475720` | `0x4757b0` | `0x4765d0` | `0x8002383b` | 21 |

Entry 13 is the training state PORTING describes, and its three handlers match
(`0x475ef0`, `0x475f90`, `0x4765d0`). The five message ids `0x6c`..`0x70` are
the only ones whose kind is 13, so those are the states that pay the award.

### The `+0x34` mask is a preemption mask

Both transition checks, `0x471c10` (enter a new message) and `0x4721d0` (its
predicate form), compare the new row's `+0x16` group with the current row's.
If they differ they resolve the current message's state kind (through
`brain+0xdf` when the current kind is 2, the one kind with an outer message),
load the new entry's `+0x34`, and:

- if it is 0, the change is allowed from any state;
- otherwise it is a bitmask over the current entry's `+0x00` bit (`1<<kind`),
  and the change is allowed only when `flags & (1 << current kind)` is set.

The five finite non-zero masks are four related masks plus one pair mask:

    0x8002383b  bits 0,1,3,4,5,11,12,13,17,31
    0x800a3c3b  the same plus 10,19
    0x80123b7b  the same plus 6,8,9,20 (without 10,19)
    0x801a3f7b  the same plus 6,8,9,10,19,20
    0x00000003  bits 0,1

`0xffffffff` (states 1, 7, 22, 23, 24, 26, 27, 28, 29, 30) contains every
bit, so it is unrestricted too; zero (states 0, 2, 14, 15, 16) is the
explicit unrestricted value. States 4, 5, 10, 11, 12, 13, 17, 19 and 31 can
preempt the shared core of early and timer states, 6/8/9/20 use
`0x800a3c3b`, 3 and 18 use `0x3`, 21 narrows it, and 25 takes the full set.
`+0x38` is always the entry's own index: both checks do
`entry[entry[k].+0x38].+0x38 == entry[cur].+0x38`, which today is just "same
kind".

### What `+0x3c` is: a reaction class tested by `0x417520`

The `+0x3c` word is a small class id, 2..29 for the table entries. Two brain
getters, `0x4736a0` and `0x473760` (both take the brain object, so
`ecx` = `creature+0x24d`), return it for the brain's current state. Each
starts by loading the current state kind from the message id at `brain+0x10`
(through `0x6cd5bf + 25*id`), resolving kind 2 through the outer-message id at
`brain+0xdf`, and returning the table entry's `+0x3c`; two branches override
that value:

- the creature-definition word `+0x686` bit 0 (the marker the imp actions and
  condition 39 also test) turns the result into the imp path: `5` when the
  creature is idle (`creature+0x3d0 == 1`) or `brain+0x98 == 6`, otherwise `4`
  when its current message kind is 22 and `6` for every other kind. Here the
  kind comes from `creature+0x25d` (outer message `creature+0x32c`);
- only `0x4736a0` first checks `brain+0x3c`: `1` returns class 26 and `2`
  returns class 25, without touching the table. `0x473760` has no such test.

So `brain+0x3c` is an explicit state-class override advertised by the brain,
and the imp/good-creature path has its own small set (4, 5, 6, 25, 26).

All six call sites that use these getters feed the class to `0x417520`
(`0x4146f4`, `0x414775`, `0x416c64`, `0x416f0b`, `0x416fa8`, `0x4172a1`),
which is an admission test: it returns 1 (admit) or 0. Its arguments are a
class, a selector 0..27 and a creature (the selector is chosen by the caller,
not by the message). The selector selects one of nine checks through the
28-byte map at `0x417634` and the nine-entry table at `0x417610`. In effect:

- selector 0 admits everything;
- selectors 1..5, 7..20 and 22 admit only when `class == selector`;
- selector 6 denies classes 4 and 5;
- selector 21 admits class 21, or any class when bit 15 (`0x8000`,
  `CombatPitFighter`) of `creature+0x3e5` is set;
- selector 23 denies classes 5, 20 and 21;
- selector 24 denies classes 4 and 22;
- selectors 25, 26 and 27 ignore the class and read `creature+0x289`: they
  admit only when it is 2, 1 and 0 respectively.

So `+0x3c` is the state class those selectors compare against — a coarse
"what is this creature doing" tag (for example class 21 is the combat-pit
class, since selector 21 tests `CombatPitFighter`) rather than an index into
the state table. `0x4736a0`'s caller at `0x4b6113` compares the returned class
with `0x4b` (75), a value no table row produces; that guard is either dead or
fed by another producer of the same class space and stays unexplained.

### Which message id belongs to which kind

The 270 rows group as follows (all ids are hex; `a..b` is a consecutive run,
and kind 19 has no rows at all):

    0  (48): 00,02,03,04,05,3c,3d,3e,44..4a,56,57,63,6b,71,7a..7e,
             83,84,85,8a,95,97..9b,a7,a8,a9,cc,cd,d0,d1,d2,d4,f2,f7,ff,103
    1  ( 3): 01,59,5a
    2  ( 5): 06,07,08,09,58
    3  (43): 0a..34
    4  ( 7): 35..3b
    5  ( 5): 3f..43
    6  ( 3): 4f,50,51
    7  (25): 4b..4e,60,be..c3,ce,cf,d3,f0,f1,fc,fd,fe,104,105,10a..10d
    8  ( 5): 5b..5f
    9  ( 3): 52,53,54
    10 ( 1): 55
    11 ( 3): 61,62,64
    12 ( 6): 65..6a
    13 ( 5): 6c..70
    14 ( 8): 72..79
    15 ( 4): 7f..82
    16 ( 4): 86..89
    17 ( 8): 8e..94,96
    18 (34): 9c..a6,aa..b7,db..e0,107..109
    19 ( 0): none
    20 ( 3): b8,b9,ba
    21 ( 1): d8
    22 ( 9): c4..c8,f8,f9,100,101
    23 ( 3): d5,d6,d7
    24 ( 3): c9,ca,cb
    25 ( 3): bb,bc,bd
    26 ( 2): fa,fb
    27 ( 3): d9,da,106
    28 (15): e1..ef
    29 ( 2): f3,102
    30 ( 3): f4,f5,f6
    31 ( 3): 8b,8c,8d

Kind 0 holds most of the undifferentiated commands, kind 3 is one long
consecutive run (one message per job) and kind 18 is the other large
collection of room and action messages.

### What the handlers do

The brain object sits at `creature+0x24d`: `+0x8` creature, `+0xc` level,
`+0x10` current message id, `+0x18` enter tick, `+0x1c` think count, `+0x40`
saved outer message, `+0xdf` outer message id, `+0xab..+0xb9` per-state
countdown bytes. Many handlers start by calling the level's slot `+0x1d4`
(`0x4fda00`) with the creature position at `creature+0x1a`; the returned slot
is tested with `0x44c570(slot, 0x10)`, turned into a room by `0x44e4a0` or an
object by `0x44e4c0`, then `0x4dd130(obj, creature)` and `0x4dabb0(obj,
creature)` accept or register the creature. `0x473800(brain, id, ticks, arg)`
queues an action at `brain+0x20`. `0x6dd618` is the period in ticks; the grid
at `[0x6cf048]` holds the per-level multipliers, row `r` at `0xcf + 0x12*r`
with nine words for levels 2..10 (level 1 bypasses the grid).

Identified so far (names are descriptions of the located handlers; the
retail binary carries no state-name strings):

- **0**: default/neutral state, 48 message ids; every row has its own
  handler, decoded in "Kind 0: the 48 per-message handlers" below. Its only
  state slot is leave `0x475450`, which clears `+0x3cc`, the
  `+0x103..+0x11a` vector block and bit 20 (`CallToArmsOn`) of `+0x3e5`.
- **1**: leave/death checks, decoded below. `0x59`/`0x5a`
  (`0x4727e0`/`0x472750`) call `0x458ec0` and return 1 while bit 21
  (`CreatureDying`) of `+0x3e5` is set; otherwise they pick a follow-up
  message. `0x01` (`0x472290`) updates the map around the creature, clears
  the flee bit (18) of `+0x3e9` and the velocity block, handles the
  combat-pit bit and GoodJob checks, then posts an owner-dependent message.
- **2**: delayed outer-message wrappers, decoded below. `0x58`
  (`0x47b8f0`) starts job `0x2b` while the message stamp `brain+0x18` is
  younger than `brain+0xe3`, then reposts `brain+0xdf` and replaces it with
  1; `0x06`..`0x09` chase a target point through `0x4cbc50` and repost the
  outer message when done.
- **3**: generic job state, 43 consecutive ids `0x0a`..`0x34` (one per job);
  leave `0x462f60` cancels the job and releases carried/dragged ids; all 43
  handlers are decoded below.
- **4**: research (Library tick `0x475ce0`, PORTING): scales `+0x6bb` by row
  17 and calls `0x4b9080`, which banks points into `player+0x20f`/`+0x213`.
  Enter/leave add and remove the room member. Its seven message handlers
  (`0x35`..`0x3b`) are decoded below.
- **5**: manufacturing (Workshop tick `0x475e50`, PORTING): scales `+0x6bd`
  by row 18 and calls `0x4b9560`; enter/leave adjust the room's `+0x8a`. Its
  five message handlers (`0x3f`..`0x43`) are decoded below.
- **6 / 8 / 9 / 10**: periodic recovery ticks. 6, 9 and 10 enter with the
  trivial `0x475660` and think via `0x475980`, `0x475940`, `0x4759b0`; 8's
  think is the trivial one. They call `0x4d5130`, a second repair routine
  (level-scaled maximum health minus current, capped by global `0x6dd942`,
  guarded by vtable `+0x28`, awarded through `0x4a98b0`). 9 also calls
  `0x472a20(brain,1)` on message `0x53`, and its leave `0x4758d0` toggles
  bit 0 of `creature+0xf2` and the owner's `+0xae`. 10's think also drains
  `0x47f630(creature+0x26d,5)`. Their handlers are decoded below.
- **7**: 25 messages with no state slots; their per-message handlers are
  decoded in "Kind 7: the 25 per-message handlers" below.
- **11**: room member state: enter `0x4756d0`, leave `0x4765d0` (enter/leave
  the room through `0x44e4a0`/`0x4dd130`/`0x4dabb0`/`0x4daf70`), no think;
  messages `0x61`, `0x62`, `0x64`. Handlers decoded below.
- **12**: rest/repair tick (`0x476600`, the repair section above). Queues
  effects 0..5, heals the level-scaled health deficit capped by `0x6dd97e`
  through `0x4a98b0`, then pays the owner row-10-scaled `+0x6a2` mana through
  `0x4b7c90`. Enter/leave add and remove the room member. This is not a
  payday: the earlier note read `0x4a98b0` (the health entrance) as granting
  experience, but the first call computes missing health, not a wage. Its
  handlers `0x65`..`0x6a` are decoded below.
- **13**: training (`0x475ef0`/`0x475f90`, row 16 to `0x457650`, PORTING).
  Its handlers `0x6c`..`0x70` are decoded below.
- **14**: imprisoned. Think `0x476480` raises creature event 7 (imprisoned)
  at `0x476464` (PORTING's raiser list) and tests the room slot; enter
  `0x476400`, leave `0x4765d0`. Handlers `0x72`..`0x79` are decoded below.
- **15**: tortured. Message `0x7f`'s handler `0x455e50` raises creature event
  8 (tortured) at `0x455ffe`; enter `0x4760f0` and leave `0x476160` test the
  room, and leave clears bit 12 (`TortureVoluntary`, mask `0x1000`) of
  `+0x3e9` (the earlier note's `0x4000` was a byte-test misread), clears
  bit 7 of `+0x91` on the species-`0x3d` chair at the actor's fixed tile,
  and sets bit 0 of `+0xf2` on the station chosen by `0x4e6d60` in the
  saved room (`(old & 0xfe) ^ 1`, an unconditional set; the actor's own
  `+0xf2` is untouched); think `0x476230` counts `+0x4e9`
  `TorturedDuration` against `+0x76c`, scaled for levels above 1 by level
  row 24 (shipped 105, 110, 115, 120, 130, 140, 150, 200, 300), and rolls
  variable 234 (`0x6dda75`, shipped 0) for the kill branch. The port runs
  enter/think/leave for creatures and heroes with the connected-room tile
  count as capacity, uses the actor's fixed-point tile for the room test,
  and records owner-change matrix slots keyed `(room owner, actor side)`
  (`7c` sets the same `+0x3e9` bit 12 that leave clears). It queues the
  `0x4e6f50` manager events (`0x58` plus `0x57`, none, or `0x35` by
  action), gates manager events on `messages_enabled()` except
  `0x14`/`0x0d`, and models action 11's first-hidden-room reveal through
  `0x44d680` with the hidden-tile `+0x468`/`+0x469` fallback. Timer
  `0x473800` queues only for a changed state, positive delta and nonzero
  room event, keeping the 8/9 argument; the world emits `0x10`/`0x11`
  and raises creature event 11 in state 2. Room reveal's connected-BFS
  tile order and descending-id actor fallback scan (without tracked
  re-ownership moves) are approximations. Action-11 emits the per-tile
  type-6 broadcast even when `0x44d680` skipped a marked tile, and all
  mark broadcasts are logged on `Grid::map_broadcasts`. Handlers
  `0x7f`..`0x82` are decoded below.
- **16 / 31**: combat-pit flag. 16's enter `0x475820` sets bit 15 (`0x8000`,
  `CombatPitFighter`) of `+0x3e5` after the room test; 31's enter `0x475720`
  clears it, and its think `0x4757b0` queues action triple (5,0,3) per
  `brain+0xab` countdown. Both leave with `0x4765d0`. The handlers are
  decoded below.
- **17**: casino gambling. Think `0x475ab0` counts down `+0x4e7`
  `CasinoGamblingDuration`, sets bit 11 (`0x800`, `CasinoGamblingFearless`)
  of `+0x3e9`, queues actions from `0x6dda14`/`0x6dda18`, calls
  `0x4cc930`/`0x4ccb50`/`0x483380`/`0x483460`, and leaves `0x475c70` clearing
  bit 11. Handlers `0x8e`..`0x96` are decoded below.
- **18**: 34 messages in three runs with no state slots at all; dispatch is
  through the per-message handlers described below.
- **19**: unused: no message row has kind 19.
- **20**: messages `0xb8`..`0xba`, decoded below. `0xb8` scans the owner's
  thing list for a class-1/class-5 target with a free tile nearby;
  `0xb9`/`0xba` probe room kinds 1 and 5, and `0xba` moves gold out of the
  room.
- **21**: alarm reaction. `0xd8` (`0x47c340`) posts point message 1 at the
  centre of `creature+0x438` `AlarmPosition` with `0x46e650` flag `0x80`.
  The port runs the body from both passes through the point tail and
  keeps `AlarmPosition` in `MessageBrain`; that pair's writer is open.
- **22**: enter `0x4754e0` cancels the job/motion via `0x486cf0`, zeroes
  seven words and sets movement mode 0 via `0x480ce0`; think `0x475550` acts
  only on messages `0xc4`/`0xc5`; leave calls `0x45a130` and
  `0x480ce0(creature,0,0)`. Its nine message handlers are decoded below;
  `c4`, `c5` and `c8` are the `spFighting` bodies named by the diagnostic
  strings at `0x688b18`..`0x688d1c`.
- **23**: messages `0xd5`..`0xd7`, decoded below. `0xd7` (`0x47c320`)
  returns 1 while `FreezeTimer` (`+0x446`) is non-zero and otherwise posts
  message 1; `0xd5` returns 1 while an active job other than `0x15` runs,
  else posts `0xd6` and builds a facing-offset point; `0xd6` is the two-phase
  crouch/damage body. Its only slot is the trivial think `0x475660`.
- **24**: trap-tag checks, decoded below. `0xc9`..`0xcb` require the
  `TrapTagId` at `creature+0x43c` to resolve through the thing table to a
  class-3 thing; `0xca` arms a random `+0xa7` deadline and `0xcb` starts job
  `0xd` or rolls the definition's `+0x5e0` chance; leave `0x458a80` clears
  `+0x43c` and that thing's `+0x114`.
- **25**: movement mode 1: enter `0x457920` calls `0x480ce0(creature,1,0)` and
  tests position/owner flags; leave `0x457940` calls mode 0. Its three message
  handlers are decoded below; owner byte `[owner+0x76]` bit 2 gates them and
  they clear bit 20 (`0x100000`) of `+0x3e5`.
- **26**: leave `0x470a80` clears bit 3 (`0x8`, `RebelActive`) of `+0x3e5`;
  `0xfa` (`0x6172d0`) is the shared no-op returning 0, while `0xfb`
  (`0x471190`) counts `brain+0x7e` and only after 30 calls enters mode 0 and
  returns 0; below 31 it returns 1.
- **27**: messages `0xd9`, `0xda`, `0x106`, decoded below. `0xd9` picks and
  posts a nearby point with LCG offsets, `0xda` is a no-op thunk, and
  `0x106` refreshes the movement position and attacks a warring class-4
  thing on the tile. No state slots.
- **28**: 15 ids `0xe1`..`0xef`; think `0x4756a0` sends `0x4a98b0` with `-10`
  only when the owner's `+0x19a` is not 2; all fifteen handlers are decoded
  below. They are effect/manager scripts built from LCG rolls, the effect
  emitter `0x503000`, audio event ids `0x111`, `0x12c`, `0x323`, `0x32d`,
  `0x32e`, and jobs `0x2d`..`0x3b`.
- **29**: following a possessed creature, decoded below. `0xf3` tests
  `+0x475` `PossessedCreatureFollowing`, bit 7 (`Possessed`) of `+0x3e5`
  and the `+0x471` `FollowingPossessedDelay` timer, posting point `0xf3` or
  changing speed through `0x480ce0`; `0x102` sets `brain+0xdf = 0x102`,
  re-arms the timer, tests the target point with `0x4aa140`/`0x4c70c0` and
  returns 0 only when `0x4c70c0` refuses it.
- **30**: deflected/thrown flight, decoded below. `0xf4`..`0xf6` use the
  toggled `+0xf2` bit, `+0xf3` direction, `+0x480` `ThrownDirection`,
  `+0x486` `WallHitFlipIt`, the sin/cos tables and the `+0x103` velocity
  through `0x4a8ae0`; `0xf6` returns true while that velocity is non-zero.
- **31**: combat-pit flag and messages `0x8b`..`0x8d`, decoded below. Its
  enter clears bit 15 of `+0x3e5`, as listed under 16/31; its think
  `0x4757b0` queues action triple (5,0,3) per `brain+0xab` countdown and its
  leave is `0x4765d0`. The three messages are nearby-thing/point reactions.

Several kinds still have no enter, think or leave slot at all (1, 2, 7, 18,
19, 20, 21, 24 enter/think, 27, 29, 30); the kind-7, kind-18, kind-0 and
remaining small-kind sections below decode their per-message handlers. The
names above are recovered descriptions, not strings from the image.

### Kind 18: the 34 per-message handlers

Kind 18 has no enter, think or leave slot; all 34 message rows carry their
own handler pointer (`0x9c`..`0xa6`, `0xaa`..`0xb7`, `0xdb`..`0xe0`,
`0x107`..`0x109`). Most form short chains built on three
movement helpers: `0x46e650(brain, pos, msg, flag)` tests the point with
`0x4aa140` and `0x4c70c0(creature+0x123, pos, flag)`, sends message 6,
stores `msg` as the outer message at `brain+0xdf`, clears `brain+0xeb`,
writes the point's two dwords to `brain+0xe3` and `brain+0xe7`, clears
`creature+0x3da` and the render animation byte `+0xf1` (and `+0x46f`),
calls `0x48ea30` when another job
is active, and returns 1; when the point fails it can still pass the
good-imp or party-member test at `0x47e3b0` and post `0xdc`.
`0x46e840(brain, thing, msg, flag)` is the thing-target form: it can post
message 1 and `msg` immediately when the creature's tile already holds the
matching thing, and otherwise derives a point with `0x4d9cd0`, sends
message 7, and writes `thing`'s position word at `brain+0xe3`, its class
byte at `+0xe5`, and the point at `+0xe6`/`+0xea` with `+0xee` zeroed.
`0x46e500(brain, thing, flags)` is a reach-only test (`0x4da140`,
`0x4aa140`, `0x4c6fc0`) that also returns 1 for the local good-imp owner
(`0x6dd5d4`) or a qualifying party member when flag bit 0 is set.

`0x460ed0(brain, &vec, R)` is the random owned-tile searcher used by
`0x107`. It takes one LCG step and uses the rotated draw (`ror 13`), masks
`R = arg & 0xff`, sets `limit = R * 8` and `start = draw % limit`. It
walks `i = start..limit` with `q = i / (limit / 4)` and
`r = (i % (limit / 4)) & 0xff`, testing the first candidate that passes.
The four quadrants are `(cx - R + r, cy - R)`, `(cx + R, cy - R + r)`,
`(cx - R + r, cy + R)` and `(cx - R, cy - R + r)`. If the last candidate
of that pass is not exactly `(0, 0)` it fails. Only when that last tile
is `(0, 0)` and `start > 0` does a second pass run `i = 0..start` and
validate only its final tile; quadrant 2 in that second table uses
`(cx - R, cy + R + r)`, an original quirk. Validation requires an
in-bounds cell, solid bit `0x8` clear, owner word equal to the side and
`0x44c150 == 0`, then writes the tile centre.

The room lookups are concrete, not generic slot searches:

- `0x4bca80(player, roomKind, minUsed, pos, &out)` walks the player's
  `+0x36` RoomList and picks the nearest room with `room+0x18 == roomKind`
  and UsedCapacity `word [room+0x68] >= minUsed`, measuring from the
  FirstSlab centre words `+0x2d`/`+0x2e`.
- `0x4bc240(player, roomKind, pos, &out, allPlayers)` does the same kind
  and distance search without the UsedCapacity filter; when `allPlayers`
  is non-zero it visits every player record through the level's `+0x7a`
  pointer and the `+0x3a` chain, otherwise only the given record.
- `0x4bc9b0(player, pos, &out)` searches the player's RoomList for the
  nearest Treasury (kind 1) whose GoldTally `dword [room+0x49]` is non-zero.
- `0x44c500(tile, roomKind, playerId, allowAlly)` checks that the owner
  word `tile+8 & 0xfff` equals `playerId` (or is an ally through
  `0x4b5900` when the fourth argument is non-zero) and that the room thing
  at `tile+2` has kind byte `+0x18 == roomKind`. `0x44e4c0(tile)` returns
  that room thing and `0x44e4a0(tile)` returns the `tile+8` owner.
- `0x4bbfd0(player)` returns `player+0xb43`, the two position words that
  `0x4bbfe0` also maintains. `0x4b58c0(side, candidate)` compares player
  ids and otherwise returns `ally[side+0x1ae+candidate] == 0`, so 1 means
  the two players are at war and 0 covers self and allies.

Room kinds used here are 1 Treasury, 6 Library, 10 Workshop and `0x15`
Hero Gate `[ FrontEnd ]` (Rooms.kwd has 23 rows, through Hero Gate `[ 3x1 ]`
at `0x17`). `Objects.kwd` row 3 is Gold Pile 1; class-2 objects carry its
species in byte `+0x12b` and their definition flags in byte `[+0x12c]+0xf4`.
`0x4d6710(room, object)` resets a library book object and
`0x4ea480(room, object)` releases the workshop object; both sit beside
`0x4aa680(object+0x44)`. `0x483860(creature, thingId)` attaches a thing to
the carried slot `creature+0x3c2`, while `0x4838b0(creature)` drops it.
`0x483460(creature, amount)` removes `amount` from GoldHeld `+0x3fa`,
floored at zero; `0x483380(creature, amount)` adds to it and caps the result
at the level-scaled word `[creature+0x36f]+0x69c` (at level 1 directly,
above it multiplied by the signed word at `[[0x6cf048]+0x13b+2*level]`
and divided by 100). `0x4e90e0(room, x, y, amount)` finds the room's
Gold Pile 1 object on that tile, subtracts up to `amount` from its stored
gold and the room's GoldTally `+0x49`, and returns the amount removed.

**Library, Treasury and Workshop jobs `0x9d`..`0xa6`.** These rows form
three parallel chains that pick a room, pick a furniture object, and then
finish through `0xa6`:

- `0x9d` (`0x47d0f0`): returns 0 when `[level+0x84]+0x2056` equals the
  creature owner's id `+4`; otherwise calls
  `0x4bca80([level+0x84]+0x2052, 6, 1, creature+0x1a, &room)` and posts
  `0x9e` to the room with `0x46e840(..., 1)`. The GoodJob 14 helper
  `0x47d080` repeats the lookup, adds `0x46e500(brain, room, 3)`, and
  self-posts `0x9d` with `0x471c10`.
- `0x9e` (`0x47d150`): takes the tile under the creature and requires
  `0x44c500(tile, 6, 3, 0)`; from the room thing it walks ObjectList
  (`room+0xc`, next object at `+0x125`) and for the first class-2 object
  whose definition `+0xf4` has bit 3 posts `0x9f` at its position with
  `0x46e650(..., 0)`. On success, if `creature+0x462` bit 2 is set, it
  walks the owner's creature list (`owner+0x6`, next at `+0x10`) and for
  each member with the same `PartyId` `+0x416`, bit 4 of `+0x462`, and
  current or outer message `0x25d`/`0x32c` equal to `0xdb`, calls
  `0x484360(member, 0xe, creature+0x40c, 0)` and `0x483240(member, 0xdf)`.
- `0x9f` (`0x47d270`): builds the tile at the creature position from the
  `[level+0x9da]` grid, calls `0x491be0(0xd, 0, 0)`, and walks that one
  tile's thing chain (`word [tile]`, next `+0xc`). A class-2 object with
  definition bit 3 gets `room = 0x44e4c0(tile)`, `0x4d6710(room, object)`,
  and `0x483860(creature, object+4)`, then posts `0xa6` to itself at its
  CreatedAtMap words `+0x403`/`+0x405` (converted with `<< 12` plus
  `0x800`) and returns 1. A definition-bit-4 object gets `0x4ea480`,
  clears object words `+0x95`/`+0x97`/`+0x99` through `object+0x44` and
  `0x4aa680(object+0x44)`, calls `0x483860`, and posts `0xa6` the same way.
  With no hit it self-posts `0x9e` and returns 0.
- `0xa0` (`0x47ca00`): same owner early-out as `0x9d`, then
  `0x4bc240([level+0x84]+0x2052, 1, creature+0x1a, &room, 0)`, posts
  `0xa1` to the room with `0x46e840(..., 0x69)`, calls the manager at
  `[0x74b100]+0x4c` with `0x100`, and returns 1.
- `0xa1` (`0x47cb80`): takes the tile under the creature; its owner id is
  `creature+0x28`, except that id `0x6dd5d4` is replaced by
  GoodAttackPlayerId `creature+0x40c`. It requires
  `0x44c500(tile, 1, ownerId, 0)`, walks the room's ObjectList for a
  class-2 object with species `+0x12b == 3` (Gold Pile 1), and posts
  `0xa2` at its position with `0x46e650(..., 0x68)`. On success the same
  party loop as `0x9e` calls `0x484360(member, 0xd, ...)` and
  `0x483240(member, 0xdf)`.
- `0xa2` (`0x47ced0`): scans the creature's own tile for class-2 species
  3; for the first hit it computes the level-scaled maximum from
  `[creature+0x36f]+0x69c`, subtracts GoldHeld `+0x3fa`, gets the room
  with `0x44e4c0(tile)`, calls `0x4e90e0(room, x, y, missing)`, halves
  the return value, and adds that half to GoldHeld with `0x483380`. It
  then posts `0xa6` at CreatedAtMap `+0x403`/`+0x405` with `0x46e650`
  and returns 1. With no hit it self-posts `0xa1` and returns 0.
- `0xa3` (`0x47d4c0`): same owner early-out as `0x9d`, then
  `0x4bca80([level+0x84]+0x2052, 10, 1, creature+0x1a, &room)` and posts
  `0xa4` to the room with `0x46e840(..., 1)`. The GoodJob 17 helper
  `0x47d450` repeats the lookup, adds `0x46e500(brain, room, 3)`, and
  self-posts `0xa3`.
- `0xa4` (`0x47d520`): takes the tile, requires
  `0x44c500(tile, 10, 3, 0)`, walks the room's ObjectList for a class-2
  object whose definition `+0xf4` has bit 4, and posts `0xa5` at its
  position with `0x46e650(..., 0)`. On success the party loop calls
  `0x484360(member, 0x11, ...)` and `0x483240(member, 0xdf)`.
- `0xa5` (`0x47d640`): scans the creature's own tile for class-2 objects
  with definition bit 4; for a hit it calls `0x4ea480(room, object)`,
  clears object `+0x95`/`+0x97`/`+0x99`, calls `0x4aa680(object+0x44)`
  and `0x483860(creature, object+4)`, and posts `0xa6` at CreatedAtMap.
  With no hit it self-posts `0xa4` and returns 0.
- `0xa6` (`0x47d7a0`): removes all GoldHeld with
  `0x483460(creature, creature+0x3fa)`. Whether or not definition word
  `+0x686` has bit `0x400` set, it drops a carried thing at `+0x3c2`
  through `0x4838b0` and that thing's vtable `+0x20`, clears bit 5 of
  `creature+0x3e5`, and calls the creature's vtable `+0x20`. If bit
  `0x400` was clear it then calls the level's vtable `+0x388` with
  `(0xf, creature+0x28, creature+0x1a, &word, &word)`; either way it
  returns 0.

**Messages `0x9c`, `0xaa`..`0xad`.** `0x9c` (`0x4512b0`) tests the tile
under the creature with `0x44c500(tile, 0x15, creature+0x28, 0)`, i.e. a
Hero Gate `[ FrontEnd ]` tile owned by the creature's owner, and returns 1
when the test fails. Inside such a room, if `brain+0x1c == 1` and an
active job (non-zero and not `0x15`) is present it calls `0x48ea30`; it
returns 1 whenever a job is still active. Otherwise it tests bit 0 of
byte `+0xb` in the record returned by `0x48c5d0(def, 0x1c)`, starting job
`0x39` through `0x48e700(creature, 0x39, 1, 0, 0, 0)` on success; if that
bit is clear it tests `0x48c5d0(def, 8)` the same way and starts job
`0x23`. It returns 1 if a start succeeds and 0 when neither record
qualifies or the start fails. `0xaa`..`0xad` form a GoodJob
point-and-wait loop:

- `0xaa` (`0x46ec90`): reads the GoodJobData target at `creature+0x40e` via
  the level's `+0x2c8` slot, picks a random point in its rectangular bounds
  (`target+0x38..+0x3e`) with the LCG, rejects a tile whose owner word
  `tile+8 & 0xfff` differs from `creature+0x28` or whose target flags at
  `+0x17b` conflict with the definition's `+0x686`, and posts `0xab` with
  `0x46e650` radius 1 for up to six attempts.
- `0xab` (`0x46ef40`): advances the job node at `creature+0x40e` by its
  `+0x33` byte, sets the deadline `creature+0x412 = 0x50b3c0(level) +
  word[node+0x30]`, and posts `0xac`.
- `0xac` (`0x46efb0`): when `0x50b3c0(level) > creature+0x412` posts `0xaa`
  again; otherwise tries the four offsets in `0x6b0dd0` around the position
  and re-posts `0xac` at the first empty tile.
- `0xad` (`0x47f160`): rejects an active job other than `0x15`; compares
  `0x50b3c0` with `creature+0x7e` for the random wait, picks an offset from
  the nine-entry table `0x689480`, sets `creature+0x7e = 0x50b3c0 +
  rand(0x23) + 0x32`, and posts `0xad` with radius `0x80`; otherwise starts
  job `0x2b` through `0x48e700`.

**Attack, follow and party placement `0xae`..`0xb7`.**

- `0xae` (`0x461890`): reads `GoodAttackPlayerId` at `creature+0x40c`, takes
  the leader thing, picks a random member from the `leader+0x16` count with
  the LCG (walking the members via `+0x6`/`+0x10`, skipping self), and posts
  `0xae` at that member with `0x46e650`; if no member fits it posts `0xaf`
  at the leader's point (`0x4bbfd0`) with radius `0x80`.
- `0xaf` (`0x6172d0`): `xor eax,eax; ret`, a no-op false.
- `0xb0` (`0x457c50`): resolves the target (leader via `0x503460` when
  `GoodAttackPlayerId` is 0, else the id's thing), takes the nearest point
  through `0x4bc160(pos, thing, &out)`, posts `0xb1` with `0x46e840`,
  using argument `0x61` when the found thing's class byte `+0x18` is 2 and
  1 otherwise, and plays the `0x100` manager call. The port runs `b0` on
  both actors with `PartyHandlerContext`: the target is the resolved
  leader/side tile, the post uses the message-7 `0x46e840` stand-in with
  outer `b1` and the class flag, and cue `0x100` is queued on
  `ScriptState::sound_effects`.
- `0xb1` (`0x457d10`): active-job guard, starts job `0xb` with
  `0x48e6b0(creature, 0xb, pos, 0, 0)` and posts `0xb2`; if `creature+0x462`
  bit 2 is set it calls `0x484360(id, 0xb)` + `0x483240(0xdf)` per party
  member.
- `0xb2` (`0x457e00`): active-job guard; when `tile+2 & 0xfff` is occupied
  it starts job `0xb` with `0x48e6b0`, otherwise finds the target through
  `0x4bc160`, computes a point with `0x4d9e80`, and posts `0xb1` through
  `0x46e650`.
  The port starts job `0xb` at the stored point on an occupied tile and
  otherwise posts message 6 with outer `b1`.
- `0xb3` (`0x4582c0`) and `0xb4` (`0x457fb0`): party formation placement
  around the target returned by `0x4bc410`. Both build a free-tile grid
  from `0x4d9e80(pos, 1, 0, &out)`, scan four diagonal directions/dimensions
  with tile test `0x44c890`, store the chosen coordinate at `brain+0xd7` /
  `brain+0xdb`, and post `0xb5` through `0x46e650` with flag 1. `0xb4`
  additionally filters by definition `+0xf4` bit 4 and uses `0x4ea480`.
  The port scans free tiles first and then `0x44c890` wall tiles around
  `formation_center` (diagonals first for `b3`, cardinals first for `b4`),
  stores `MessageBrain::formation_point`, and posts `b5` with flag 1;
  `b4` rejects definitions without bit 4.
- `0xb5` (`0x458570`): calls `0x484360(id, 0xc)` + `0x483240(0xdf)` per
  party member when `creature+0x462` bit 2 is set, and always posts `0xb6`.
  The port runs this from both simple-handler passes. `MessageBrain::party_id`
  models the `PartyId` byte at `thing+0x416`, and `spawn_party` writes the
  authored party id and sets bit 2 of `+0x462` (wiring the `0x4860a0`
  setter for the party spawn path). Both passes build the roster from
  `ScriptState::party_members` (falling back to `hero_party` after a load)
  and hand it to `run_simple_message_handler_at`/
  `run_simple_message_handler_with_scale_at`; each member, including the
  actor, receives GoodJob = 0xc and a post of message `0xdf`.
  `PartyNotificationEffects` carries peer notifications for
  `apply_party_notifications` after the actor pass.
- `0xb6` (`0x458610`): active-job guard; reads the `+0xd7`/`+0xdb` position
  and tests it with `0x44c890`, posting `0xb3` when invalid; when the tile
  event from `0x4a96b0` is non-zero it returns 1, otherwise calls
  `0x48e6b0(creature, 9, pos, 0, 0)` and posts `0xb3` when that succeeds.
  The port tests the stored point for a clearable wall, turns through
  `turn_toward_facing`, starts job 9 and posts `b3`; a valid free tile
  returns 0 and an invalid point reposts `b3`.
- `0xb7` (`0x47ee40`): active-job guard; compares the creature's position
  `creature+0x1a` with the target fields `brain+0xaf`/`+0xb3` (16.16) through
  the level's `+0x208` tile slot; if not there it requests movement with
  message `0x4` (`0x471c10`) or posts `0xb7` through `0x46e650`. The helper
  pair `0x47e440`/`0x47ebf0` and the `+0xa7`/`+0xab` countdown words drive
  the retries. The port keeps the same fields on `MessageBrain`
  (`party_target_point`, `party_retry_a7`, `party_retry_ab`), posts the
  point-move stand-in with outer `b7`, re-requests every `0x20` ticks and
  clears both retry words on arrival.

**Party leader positions and misc `0xdb`..`0xe0`, `0x107`..`0x109`.**

- `0xdb` (`0x461210`): reads `MyLeadersId` at `creature+0x3de` and
  `PositionInParty` at `+0x3e0`, finds the leader with `0x4a96b0`, uses the
  leader's facing byte `+0xf3` to select one of four offset pairs in table
  `0x688d80`, tests the candidate with the level's `+0x208` slot and
  `0x486c00`, clears the `+0x103` velocity, calls the level's `+0x1d8` slot,
  and finally posts `0xdb` at the point with `0x46e650` radius `0x80`.
- `0xdc` (`0x461450`): validates `creature+0x3de` through the presence byte
  `0x6d85c8[id]` and the thing table `0x6d95c8`; clears `+0x3de` and returns
  0 when the id is not live, its `+0x12` field is non-zero, or the creature's
  current message `creature+0x25d` is not `0xdb`. Otherwise it repeats the
  facing-sector offset and tile check.
- `0xdd` (`0x461410`): posts message 1 to the leader's brain with
  `0x471c10(leader+0x24d, 1, 1)`, then posts `0xdb` to itself, returning 1.
- `0xde` (`0x459720`): reads `brain+0xa7` as a 32-bit countdown, returns
  0 when it is zero, and decrements it before any attempt. It then makes up
  to five attempts at a random tile in the 5x5 square around the creature:
  each attempt takes two LCG steps and reduces their rotated draws modulo 5
  for the x and y offsets from a `-2` base. The candidate must be in bounds
  (`level vtable +0x1fc`), pass the solid-bit test (`+0x208 == 0`) and have
  `tile+8 & 0xfff == 0` (owner zero), then
  `0x4c6fc0(creature+0x123, pos, 0x80)` must accept it. That reach query
  first rewrites bits 17..19 of `creature+0x3e5` from the flag word
  (bit 17 = flag bit 1, bit 18 = flag bit 2, bit 19 = flag bit 7), then
  calls `0x4c6f70`/`0x4c64b0` and A*: the destination cell's block byte
  `+0xc` bit `0x8` must be clear, then the floor/height tests and path
  search run. The `0x80` argument sets only bit 19. The first accepted
  tile posts `0xde` through `0x46e650` with radius `0x80` and returns 1;
  five failures return 0.
- `0xdf` (`0x4734b0`): reads `creature+0x408` (`GoodJob`) and calls the
  switch `0x4734c0`. When bit 2 of `thing+0x76` is set the switch accepts
  only GoodJob `0x0a` (`0x450fe0`) and `0x10` (`0x470950`); otherwise the
  jump table at `0x473630` maps 0..27 as: 0 none, 1 `0x451e70`, 2
  `0x451390`, 3 `0x454ce0`, 4 `0x456fb0`, 5 `0x452b00`, 6 `0x461a60`, 7
  `0x4557d0`, 8 `0x4537c0`, 9 `0x44e840`, 10 `0x450fe0`, 11 `0x457ba0`,
  12 `0x457f90`, 13 `0x47c990`, 14 `0x47d080`, 15 `0x47d8e0`, 16
  `0x470950`, 17 `0x47d450`, 18 `0x461640`, 19 `0x4617c0`, 20 `0x47e1f0`,
  21 none, 22 `0x47f130`, 23 `0x46ec60`, 24 `0x4595b0`, 25 `0x47c8e0`, 26
  `0x4500b0`, 27 `0x46cf90`. A non-zero result stores the job at `brain+0x64`.
  `0x457f90` (job 12) itself just posts `0xb4` with `0x471c10` and returns 1.
- `0xe0` (`0x475660`): returns 1.
- `0x107` (`0x460e70`): checks `0x487170(creature)`, the full-health
  equality test, and returns 0 when health already equals maximum. Otherwise
  it calls `0x460ed0(brain, &vec, 0xa)`; on a tile it posts `0x107` through
  `0x46e650` with radius `0x80`, setting outer `0x107`, the point and
  clearing an active job. It returns 1 after the non-full-health path even
  when no tile is found.
- `0x108` (`0x457f20`): active-job guard; if `tile+2 & 0xfff` is occupied it
  calls `0x48e760(0xb, 1, pos, 0, 0, 0)` and returns 1 when that returns
  non-zero, else 0.
- `0x109` (`0x451bc0`): returns `job != 0 && job != 0x15` as 0/1, with no
  side effects.

### Kind 0: the 48 per-message handlers

Kind 0 has no enter or think slot; all 48 message rows were decoded.
Row `00` has a null handler (0) and zero offset/argument words, so it
carries no state; the other 47 each have their own handler pointer. The
leave slot is `0x475450` (noted in the kind list above).

The following helpers recur in this group:

- `0x4a96b0(creature, &remaining, &point)` turns the creature toward the
  point at its `definition+0x6a0` rate (`0x505a00`/`0x505a40`) and writes
  the remaining angle to `remaining`. Non-zero means still turning
  (callers return 1 to think again); zero means aligned.
- `0x48c5d0(def, id)` returns a definition record whose byte `+0xb` bit 0
  gates the jobs below. `0x48e3f0(creature, job)` tests availability,
  `0x48e430(creature, job, arg, 0, 0, 0)` starts a plain job,
  `0x48e6b0(creature, job, &pos, 0, 0, 0)` starts one at a point (copied
  to `creature+0x38c`), `0x48e700(creature, job, arg, 0, 0, 0)` also
  stores the argument-related `+0x3ad`, and `0x48ea30` cancels the active
  job. "Active job" means id non-zero and not `0x15` (the same predicate as
  kind-18 `0x108`/`0x109` and `0xd0` below).
- `0x471c10(brain, msg, flag)` posts a message to the brain; `0x46e650`
  posts a point-target message as described in the kind-18 section.
  `0x472f30(brain)` returns the current state kind, resolving kind 2
  through the outer message.

**`00`, `02`..`05`.** `00` is the table's null-handler row. `02`, `03`,
`04` and `05` share the idle/random chooser `0x4725a0`:

- `0x4725a0` rolls `r = LCG % 100`. When `brain+0xa7 == 0` (no timer), it
  posts `0x57`; on acceptance it sets `brain+0xa7 = now + 0x84` and
  returns 1, otherwise 0. With a timer set it posts `0x57` when `r <= 25`
  or `r == 75` (same timer refresh), tries job `0x2b` for `26..74`, and
  job `0x2c` for `76..99`. A job start clears `brain+0xa7`, calls
  `0x48e3f0` first, starts through `0x48e700(..., 1, 0, 0, 0)`, and falls
  back to the `0x57` post if the availability check fails; the start
  result is ignored. When `creature+0x36e == 3`, a second LCG roll below
  10 calls
  `0x4ae830(level+8, 0x35, ownerId, &pos, &creature+0xf3, &roll, 1)` and
  the handler returns 1.
- `02` (`0x472520`): calls `0x4725a0` only while `now < brain+0x7e`;
  otherwise returns 0.
- `03`/`04` (`0x472540`): if a job is active returns 1; otherwise the
  same `now < brain+0x7e` gate before `0x4725a0`.
- `05` (`0x472590`): thunk to `0x4725a0`, with neither gate.

**`3c`..`3e` and `44`..`46`.** Two parallel room/job chains. `3c`
(`0x4555d0`) and `44` (`0x453610`) are identical: at think count 1 an
active job is cancelled; `0x48c5d0(def, 8)` bit 0 must be set or the
handler returns 0; an active job returns 1; otherwise it picks 1 or 2
(`LCG & 1 + 1`), starts job `0x23` through `0x48e700`, returns 0 on
failure, and on success posts message 1 and `0x3d` (for `3c`) or `0x45`
(for `44`) and returns 0. `3d` (`0x4556b0`) returns 1 when a job is
active; otherwise it posts `0x35` and returns 1 when owner dword
`[owner+0x213]` is non-zero, else 0. `45` (`0x4536f0`) does the same
with owner byte `[owner+0xa1c]` and message `0x3f`. `3e` (`0x455750`)
and `46` (`0x453740`) cancel an active job, return 1 while think count
`<= 1`, and otherwise require the owned room slot: `3e` tests Library
(kind 6) and posts `0x35`; `46` tests Workshop (kind 10) and posts
`0x3f`; both return 1 when the room matches (regardless of post result)
and 0 otherwise.

**`47`..`4a`.** These act on the owner's point (`0x4bbfd0(owner)` returns
`owner+0xb43`, two tile words) and the Dungeon Heart room:

- `47` (`0x458ad0`): first tests `0x44c570(tile, 5)` for a Dungeon Heart
  room tile and returns 0 without posting on any other tile. If definition
  bit `0x1` of `+0x686` is clear it posts `0xb9` and returns acceptance.
  With the bit set it gets the room with `0x44e4c0`, requires
  `0x4cf6a0(room, x, y, ownerId, creature+0x36e) == 0` (its final argument
  is not read; the body checks raw owner equality and the inner 3x3),
  scans the room chain for a class-2 object with species byte
  `+0x12b == 0xd` (Dungeon Heart), and requires its fixed-point squared
  distance to be below `0x1000000`. On success it grants the tile owner
  mana through `0x4b7c90(ownerThing, [level->player(4)+0x58])` (the level
  slot is vtable `+0x110(4)` and `0x44e4a0(tile)` returns the owner thing),
  clears bit 5 of `creature+0x3e5`, removes all GoldHeld via
  `0x483460(creature+0x3fa)`, calls the creature's vtable `+0x20` and
  returns 0. Any check failure posts `0x0b`, returning 1 if accepted, else
  posts `0xb9`, returning 1 if accepted and 0 if both fail.
- `48` (`0x458c70`): posts `0x49` with `0x46e650(..., 0xe8)` at a point
  built from the owner's point by adding 2 tiles in the direction from
  the owner point toward the creature on each axis (subtracting 2 when
  the creature is above/left of it). Returns whether the post succeeded.
- `49` (`0x458d30`): turns toward the owner point (converted to the tile
  centre) with `0x4a96b0`; if still turning returns 1, otherwise posts
  message 1 and `0x4a`, and returns 1 either way.
- `4a` (`0x458db0`): at think count 1, if `0x48c5d0(def, 0x17)` bit 0 is
  set, starts position job `0x1b` at the current position with
  `0x48e6b0`. At think count `[0x6dd618]`, takes the level slot
  `+0x98(5)` and the owner point; if its word `+0x421` is non-zero it
  calls level vtable `+0x388(word, ownerId, &ownerPoint,
  &creature+0xf3, &localPoint)`. The `Rooms.kwd` row 5 (Dungeon Heart)
  first word is `14` at file record `+0x382` (copied to runtime `+0x421`),
  so the shipped cue word is `14`. If no job is active it posts message 1;
  returns 1.
The port runs `48`, `49` and `4a` from both the creature and hero passes:
`48` rejects a target cell outside the grid and otherwise posts message 6,
sets outer `0x49`, keeps the point and cancels an active job; `49` uses
the port's facing vector with the row turn rate and posts `1` then `0x4a`
once aligned; `4a` starts action `0x1b` on think count 1 when action
`0x17` is in the record, records cue `14` in `MessageBrain::heart_event`
on think count 4 for the world pass to log, and posts message 1 when no
job is active.

**`56`/`57`.** `56` (`0x47b0e0`) requires `now < brain+0xb3`. It rolls
`d = LCG & 3`, then tries four directions from that start (incrementing
`d` and a counter after each failure): the candidate cell is the
creature's point plus the quarter-tile stride at stride table
`0x6b0dd0`/`+0x6b0dd4` (indexed by `d & 3`), and it must lie within
Chebyshev distance `brain+0xaf` of the recorded point
`brain+0xa7`/`brain+0xab` and pass `level vtable +0x208(x, y) == 0`.
On a valid cell it adds a random offset from the nine-entry signed-word
table `0x689480`/`0x689482` (`LCG % 9`), posts `0x56` with flag `0x80`,
and returns 1; if no direction works it returns 0. `57` (`0x47b270`):
returns 1 if a job is active and not `0x15`; otherwise it rolls
`4 + (LCG & 3)` attempts calling `0x47b3b0(creature, &point, tries)` (a
1-in-8 LCG-gated scan of the owner's RoomList, a room-kind switch at
`0x47b888`/`0x47b8ac`, `0x4dd5b0(room, &tilePoint)` and validation by
`0x44c150` returning a tile-centre point), falls back to the creature's
current position, adds a random 9-entry offset, and posts `0x57` with
flag `0xeb` when definition mask `0x4000` of `+0x686` is set, otherwise
flag 1. Returns whether the post succeeded.

The port runs `56` and `57` from both passes through
`run_roam_box_handler_at` and `run_roam_point_handler_at`. `56` checks
`MessageBrain::roam_deadline`, tries the four cardinal neighbours inside
the Chebyshev radius around `roam_anchor`, consumes the nine-entry
offset draw and posts message 6 with outer `0x56`. `57` checks active
jobs outside `0x15`, rolls `4 + (draw & 3)` attempts through the
`0x47b3b0` stand-in (`roamer_scan_candidate`: one-in-eight room branch
over owned non-bridge rooms and a square-perimeter scan with the
original second-pass quirk), falls back to the actor tile, consumes the
offset draw and posts outer `0xeb` when record bit `0x4000` is set,
otherwise outer `1`. Sub-tile offsets collapse to the tile centre.

**Room-presence checks `63`, `6b`, `71`, `8a`, `97`.** All five return 1
while think count `<= 1`; on later thinks they take the creature's tile
and test its room slot, then post a follow-up message and return 1 on a
match, 0 otherwise. `63` (`0x462320`) checks owner-owned Guard Room
(kind 9, via `0x44c500(tile, 9, ownerId, 0)`) and posts `0x61`; `6b`
(`0x453f80`) checks Temple (kind `0xd`) and posts `0x65`; `71`
(`0x457800`) checks Training Room (kind 7) and posts `0x6c`; `8a`
(`0x450bf0`) checks room slot kind `0x10` with `0x44c570` (Combat Pit)
and posts `0x87`; `97` (`0x44f870`) checks owner-owned Casino (kind
`0xf`) and posts `0x8e`. The port runs these five from
`Creature::run_room_presence_handler_at`, called on the creature tick after
the state think, with the owner check comparing the grid tile owner to the
creature's side and the Combat Pit test ignoring ownership.

**Prison and torture (`7a`..`7e`, `83`..`85`).** These cover the Prison
(kind `0xb`) and Torture Chamber (kind `0xc`) room actions:

- `7a` (`0x454b50`): requires Prison slot kind `0xb`. Gets the room with
  `0x44e4c0`, reads the stored cell pair `room+0x51`/`room+0x55` through
  `0x4d8380(room, &x, &y)`; if either is zero returns 0. If the tile at
  that cell is not the current tile, it posts `0x7a` at that cell's
  centre with radius `0x80` and returns the post result. If it is the
  current tile, it turns toward the room centre (`room+0x27`, the two
  cell words) with `0x4a96b0`; a still-turning word returns 1. Once
  aligned: if `room+0x59 == 0` it calls `0x4d87a0(room)`; if
  `room+0x5d == 0` it calls `0x4d86e0(room)` and returns 1; otherwise it
  calls `0x4d7f90(room, 1, ownerId, 0)`, posts message 1 and `0x57`, and
  returns 1.
- `7b` (`0x454840`): requires Prison slot kind `0xb`; when the owner id
  equals `[0x6dd5d0]` it calls the creature's vtable `+0x24` with the
  tile owner word, then posts `0x72` and returns whether that post
  succeeded (returns 1 while think count `<= 1`).
- `7c` (`0x455880`): requires owner-owned Torture Chamber (kind `0xc`).
  Walks the room's ObjectList (`room+0xa`, following `+0x237`) and, for
  each object whose `+0x3b8` matches the tile's low 12-bit object id,
  converts its position to the containing tile and scans the owner's
  creature list (`owner+6`, following `+0x10`) for a creature in message
  `0x7e` whose fixed target `+0x366`/`+0x36a` equals the object cell's
  centre `(cell<<12)+0x800`. It records each object's cell point at
  `brain+0x119`/`+0x11d`; a cell with no such victim is
  posted as `0x7d` radius `0x20`, aimed either by LCG angle through the
  sin/cos tables and `0x44cc60` on an indoor cell, or by direction
  `0x44cd80` plus the stride tables on an outdoor one. If that post
  succeeds it returns 1. If no object post succeeds, it checks
  `0x4da4f0(room, 2*byte
  [def+0x672])`, calls `0x4e6d60(room, creature, &object)` to find an
  occupied station, posts `0x7f` at its position with flag `0x68`,
  sets bit 12 (`0x1000`) of `creature+0x3e9`, and returns 1, else 0.
- `7d` (`0x455b60`): takes the point at `brain+0x119`/`+0x11d`, requires
  level vtable `+0x200` to accept it, gets its tile (`+0x1d4`) and
  walks that tile's thing chain. A class-0 thing (`thing+0x12 == 0`) in
  message `0x85` or state kind `0xf` is turned toward its fixed point
  `thing+0x1a`/`+0x1e` with `0x4a96b0`; while
  still turning it returns 1. Once aligned it cancels an active job,
  posts message 1 and `0x7e`, and if the `0x7e` post is accepted starts
  job `0x3f` argument 4 through `0x48e700` and returns 1 if that start
  succeeds. It returns 0 if nothing in the chain triggers.
- `7e` (`0x455ce0`): after think count 1, if the creature moved from
  `brain+0xb1`/`+0xb5` and a job is active, cancels it; updates those
  two saved position words. Scans the tile at `brain+0x119`/`+0x11d` for
  a class-0 thing in message `0x85` or state kind `0xf`; if found it
  turns toward its fixed point with `0x4a96b0` and records a hit. With an
  active job it returns 1; otherwise it posts message 1 and `0x7d` and
  returns whether the `0x7d` post succeeded.
  The port runs `7a`..`7e` from both passes. `7a` rebuilds the connected
  Prison room from the actor tile (`prison_room_context`), uses its
  centre tile as the stored target and turn point, and tracks the two
  setup steps in `World.prison_room_flags` keyed by that centre; the
  first aligned pass sets the missing flags and the next posts `1` and
  `0x57`. `7b` returns 1 at think count at most 1, requires Prison,
  changes a neutral actor to the tile owner via `set_owner_mapped`
  (`0x49d660`), and posts `0x72`. `7c` walks the connected Torture
  Chamber's objects in reverse spawn chain order, records each object
  cell in `MessageBrain::room_point`, skips objects whose cell-centre
  fixed point matches an owner-list `0x7e` actor's target point, and
  posts `0x7d` aimed at the cell centre offset by the indoor map-LCG
  trig angle (`0x999` radius) or the outdoor `44cd80` quarter-tile
  stride, or falls back through the `4da4f0` capacity gate
  (`2*space + used <= capacity`) to the exact `4e6d60` selector and sets
  bit 12 of `MessageBrain::flags_3e9` (the `+0x3e9` flag). `7d` scans
  class-0 tile things at `room_point` for message `0x85` or active kind
  `0xf`, turns toward the selected fixed target point, then posts
  `1`/`0x7e` and starts job `0x3f` argument 4 on acceptance. `7e` notices
  movement after think count 1, turns toward such a tile thing, keeps an
  active job while hit, and otherwise posts `1`/`0x7d`. Actor fixed
  points persist per brain across same-tile syncs and follow
  `kind2_motion` routes while moving, falling back to the tile centre.
  Persistent tile chains record spawn and movement head insertion and
  unlink dead or departed actors, so `7d`/`7e` scan the current chain
  history rather than a reversed actor snapshot.
- `83` (`0x4566a0`): returns 1 while think count is below
  `[0x6dd618] >> 1`. Otherwise it scans its own tile chain for another
  class-1 creature owned by an ally (`0x4b5900`) in state kind `0xf`
  whose message is not `0x82`; the first such candidate is re-posted
  `0x82` with `0x483240(candidate, 0x82)` and the handler returns 0. With
  no own-tile hit it requires Torture Chamber (kind `0xc`), walks the
  room tile grid from `room+0x2d`/`+0x2e`, and picks the nearest other
  allied class-1 creature in state kind `0xf` whose message is not
  `0x82` (squared distance via fixed-point shifts). If found, it posts
  `0x83` at that creature's tile centre with radius `0xe8` and returns
  the post result; otherwise 0. The port runs this as
  `World::run_torture_ally_handler` for creatures and
  `World::run_torture_ally_handler_for_hero` for heroes: the own-tile hit
  queues `0x82`, and the room scan posts point message `0x83` through
  the message-6 stand-in for `0x46e650`. Tile ties follow row-major order
  instead of the engine's slab list, queued `0x82` posts apply after each
  pass, and heroes run the handler with their action modelled only by
  `action_id`. The hero pass also advances the brain think count and uses
  a tile-by-tile message-6 stand-in for movement.
- `84` (`0x456a20`): zeroes the words `creature+0x64`, `+0x68` and
  `+0x66` and returns 0 (present `eax` after `xor eax,eax`).
- `85` (`0x456a40`): requires Torture Chamber slot kind `0xc`,
  `0x4e6d60(room, creature, &object)` returns 1, and the fixed-point
  squared distance from creature to object is below `0x1800` (else it
  zeroes `+0x64/+0x68/+0x66` and returns 0 after cleanup). It gets the
  tile at the object position, calls `0x44cd80(tile, &dir)`; when that
  succeeds it writes `((dir + 2) & 3) << 9 & 0x7ff` to `creature+0xf3`
  and `+0x101`. It copies the transformed object position via
  `0x4ac0d0(creature, &point)` into `creature+0xf5`, writes the
  direction byte to `brain+0xab`, and copies the room owner word
  `[roomThing+0x1d]` to `creature+0x3ca`. Species 8 (Torture Wheel)
  cancels an active job and starts position job `0x24` at the object
  position; species `0x3d` (Electric Chair) does the same with job
  `0x25`. It then takes `4e7510(row, col)` (result discarded), the
  signed-low-byte value of `4e74f0`, and the byte of `4e74d0` into a
  local, and calls `44cc60(tileAtObject)` to split indoor/outdoor:
  - outdoor, species 8: advances `creature+0x68` by the product of the
    two small values and masks to `0x7ff`, zeroes `+0x66`, builds a
    point from the object position, calls `0x4ac0d0`, and writes the
    moved point/offsets into `creature+0xf5` and `creature+0x44` words
    `+0x51=di`, `+0x53=bx`, `+0x55=0x800`.
  - indoor, species 8: builds the object tile centre point, calls
    `0x4ac0d0`, writes `+0x64=0x600`, `+0x66=0`, `+0x99=0x200` when
    `[0x749804] == 1` else 0, zeroes `creature+0x44+0x51/+0x53`, and
    adds the same product to `creature+0xf3` modulo `0x7ff`.
  - indoor Electric Chair: when definition mask `0x80000` of `+0x686`
    is set, transforms the tile-centre point, zeroes
    `creature+0x44+0x51/+0x53/+0x55` and `creature+0xf3`; when clear it
    zeroes `+0x64/+0x68/+0x66`, calls the creature's vtable `+0x20` and
    returns 0.
  Cleanup zeroes `creature+0x64/+0x68/+0x66` when the setup did not
  complete, and, if a valid station was found and the creature's current
  tile is still Torture Chamber kind `0xc`, posts `0x7f` and returns 1
  if accepted. Otherwise it zeroes `+0x95`, `+0x44+0x53/+0x55`,
  `+0x64`, and `+0x44+0x22/+0x24`, returning 0. The port models the tile,
  station, `< 0x1800` distance, `PrisonOwner`, job `0x24`/`0x25`, scratch
  words, the facing/stride/animation tail and `0x7f` cleanup for creatures
  and heroes. It approximates the station search with row-major room
  objects, busy messages `0x80`/`0x85`, connected chamber tiles for the
  room context, and the `[0x749804]` wheel-table flag defaulting false;
  the chair `0x80000` flag is checked.

**Torture Chamber audit.** Every state-15 enter/think/leave body and
message handler `7f`..`85` (including shared no-op `81` and kind-0 `84`)
has a ported body. `7c` now uses the 2048-entry cosine/sine tables for
indoor aim, the `44cd80` quarter-tile stride outdoors, the `4da4f0`
capacity gate, and the exact `4e6d60` fallback; `7c`, `80` and `85`
scope stations to the tile's connected room.

The room object chain now follows the engine's head insertion
(`0x4db390`/`0x4daf10`), so `room_objects`, `all_room_objects` and
`torture_room_objects` reverse each room's spawn order and
equal-distance station ties use chain head order. `7b` models the
neutral-player owner change, `7c` compares owner-list `0x7e` target
fixed points with object cell centres, and `7d`/`7e` scan the class-0
tile chain and turn toward fixed points. Actor fixed points persist
across same-tile syncs, tile chains persist head insertion and removal,
state-15 enter/think use the fixed-point tile, and the owner-change
action matrix now records used slots keyed `(room owner, actor side)`
(`0x4b8e20` / `0x4b8e80`) with the Good-player skip. Owner-change events
(`0x58`, `0x57` or `0x35`), action-11 reveal with the hidden-tile
fallback, `0x473800` timer room events and condition 11, and leave's
chair `+0x91` / station `+0xf2` state effects are now ported, and
`0x50b3b0` broadcasts are logged on `Grid::map_broadcasts`. Residual
approximations: reveal tile order uses connected BFS and the actor
fallback scan uses descending id rather than a tracked re-ownership
move order.

**`95`, `97`..`9b`.** `97` is the Casino check above. `95` (`0x44f750`)
cancels an active job on think count 1 and then tests
`0x48c5d0(def, 0x1c)` bit 0: set starts job `0x39` at the current
position with `0x48e6b0`; clear tries `0x48c5d0(def, 8)` bit 0 and
starts job `0x23` with argument `3..6` (`(LCG & 3) + 3`) through
`0x48e700`, returning 0 if that bit is clear or the start fails. On
later thinks, if no job is active it starts position job `0x23` with
`0x48e6b0`; when think count reaches `10 * [0x6dd618]` it posts message
1 and `0x98` through `0x483240` and returns 1. The port reads action-slot
presence from `Creatures.kwd` and runs this step from the creature and
hero passes, along with `0x98`..`0x9b`.

`98` (`0x44f8d0`) searches the owner's RoomList for kind-1 Treasury, or
kind-5 Dungeon Heart with `+0x97` bit 0 clear, whose GoldTally
`room+0x49` exceeds `creature+0x3f3` and whose first slab centre
(`room+0x2d`/`+0x2e`) passes `0x46e3f0(..., 0x80)`; it picks the nearest
by `0x44fd60`. If none passes it repeats the scan without the gold
comparison. With still no room it returns 1. The chosen room gets a
free tile via `0x4d9e80(room, &tilePoint, 1, 0)`; it then validates the
tile (`level +0x1d8`, and for a heart room `0x4cf710`), tries a
class-2 species-3 Gold Pile on the tile chain or falls back to the
tile/slab centre, adds an 8-entry random offset from
`0x6893f0`/`+4`, and posts `0x99` with radius `0xe8`. If that post fails
it calls `0x4ba8e0(level+0x2de4, 0x47, ownerId, 0, 0, 1)`, posts message
1 and `0x57`. Returns 1 either way. The port queues that `0x47` manager
call on `ScriptState::manager_events`.

`99` (`0x44fdc0`) requires the creature's tile to be owner-owned
Treasury (kind 1) or Dungeon Heart (kind 5). It builds a point from the
creature's position dwords, shifting each left by 12 and adding `0x800`
(the binary really shifts left here), and turns the creature toward it
with `0x4a96b0`; while turning it returns 1, and once aligned it posts
message 1 and `0x9a` and returns 1.

`9a` (`0x44fe80`): if `owner+0x7e < creature+0x3f3`, calls
`0x4ba8e0(level+0x2de4, 0x47, ownerId, 0, 0, 1)`; requires kind 1 or
5, takes `room = 0x44e4c0(tile)`, removes
`min(room+0x49, creature+0x3f3)` from the room with
`0x4e90e0(room, x, y, amount)`. If 0 removed it posts message 1 and
`0x98` and returns that post result. Otherwise it enables the account
with `0x5041f0(level, ownerId, &pos, removed)`, adds the gold with
`0x483380`, sends manager event `0xca` through `[0x74b100]+0x20` with
`definition+0x6e3`, subtracts `removed` from `creature+0x3f3`; if the
amount differed it posts message 1 and `0x98` and returns that post
result, otherwise it clears `creature+0x3f1` and returns 0.

`9b` (`0x44fff0`) requires byte `level+0x62ba` bit 0. On think count 1
it cancels an active job; an active job then returns 1. Otherwise
`0x48c5d0(def, 0x1c)` bit 0 starts job `0x39` argument 1 via `0x48e700`,
else `0x48c5d0(def, 8)` bit 0 starts job `0x23` argument 1; returns 1 when
the start succeeds and 0 when neither bit is set or the start fails. The
port runs `0x98`..`0x9b` from both passes. `0x98` reconciles a per-room
GoldTally map from the owner's pooled gold (3000 a Treasury tile, 48000
an intact Heart; deficits fill in scan order, excess trims in reverse),
requires a room tally above the winnings on the first scan, tests target
existence in place of `0x46e3f0`, picks the first room tile in place of
`0x4d9e80`, and uses tile centres for the point and offset. `0x9a`
removes from the current room's tally, adds to the purse capped by the
creature capacity table or hero curve, and queues the `0x47` owner
shortfall/stranded manager call on `ScriptState::manager_events` plus the
`0xca` cue on `ScriptState::sound_effects` in place of surrogate log
lines. `0x9b` gates on the transient `World.steal_gold_enabled` field,
default false.

**`a7`..`a9`.** These three handlers are kind 0 (the table's kind byte
is 0 even though their ids sort between kind-18 messages):

- `0xa7` (`0x47ca70`): takes the tile, reads the owner record
  `creature+0x2a`, walks the level player list starting at
  `word [[owner+0x1001]]` and following `+0x3a`, and for each player at
  war with the owner (`0x4b58c0(owner, candidate+4) == 1`) calls
  `0x4bc9b0(candidate, creature+0x1a, &room)`; the first candidate with a
  non-empty Treasury wins. It then requires
  `0x44c500(tile, 1, candidate+4, 0)`, walks that room's ObjectList for
  a class-2 species-3 object, and posts `0xa8` at its position with
  `0x46e650(..., 0x68)`.
- `0xa8` (`0x47cce0`): scans the creature's own tile for class-2 species
  3 and runs the same maximum-minus-GoldHeld, `0x4e90e0`, halve,
  `0x483380` sequence as `0xa2`. It then searches the owner's nearest
  non-empty Treasury with `0x4bc9b0(owner, creature+0x1a, &room)` and
  posts `0xa9` to that room with `0x46e840(..., 0x69)`; if that fails it
  posts `0xa9` at the owner's position pointer `0x4bbfd0(owner)` with
  radius `0x68` through `0x46e650`, returning 1 on either success. With
  no species-3 object it self-posts `0xa7` and returns 0.
- `0xa9` (`0x47d8a0`): computes 75 percent of GoldHeld (`gold * 75 / 100`),
  removes it with `0x483460`, calls `0x4838b0` if a carried thing is
  present at `+0x3c2`, and returns 0.

The port runs these through `run_steal_enemy_gold_chain_creature` and
`run_steal_enemy_gold_chain_hero` from both passes. With no alliance
table every other known side (Keeper, Good player and rivals) is at war,
tried in ascending player-id order. A reconciled Treasury tally above
zero stands in for the room's Gold Pile object; `a7` picks the first
candidate with such a Treasury and requires the actor's tile to be in
that candidate's kind-1 room. `a8` removes up to the missing capacity
from the tile's enemy Treasury, adds half to the purse with its cap, and
sends `a9` to the nearest nonempty owned Treasury: the `0x46e840`
stand-in's message 7 uses the room anchor and the movement stand-in now
treats message 7 like message 6, posting outer `a9` on arrival; if no
room or post works it falls back to `0x46e650` message 6 at the owner
position. With no Gold Pile `a8` calls `0x471c10` with `0xa7` and returns
0; the same-group zero-kind rule rejects that post, so the current id
stays `0xa8` and the pass's message-1 tail handles it. `a8` also attaches a
`CarriedThing` in the transient `World.carried_things` map keyed by the
actor subject when it loots; `a9` subtracts 75 percent of the purse,
rounded down, and when a carried thing is present drops that amount as
a merged `GoldPile` at the actor tile through the port's `0x4838b0`
stand-in (`World::add_gold_pile`) while clearing the slot. Without a
carried thing `a9` still shrinks the purse but spawns no pile.

**`cc`, `cd`, `d0`..`d2`, `d4`, `f2`, `f7`, `ff`, `103`.** The short
timers and job checks share `now - brain+0x18` as elapsed time:

- `cc` (`0x47b970`): if the job is not `0x14`, starts job `0x14` through
  `0x48e430(creature, 0x14, 0, 0, 0)`; when elapsed time is at least 8,
  posts message 1; always returns 1.
- `cd` (`0x47b9b0`): posts message 1 once elapsed time is at least 8;
  always returns 1.
- `d0` (`0x451bc0`): returns `job != 0 && job != 0x15` as 0/1, with no
  side effects (the same body as kind-18 `0x109`).
- `d1` (`0x47c090`): posts message 1 once elapsed time is at least
  `0xf`; always returns 1.
- `d2` (`0x47c0c0`): calls the manager at `[0x74b100]` vtable `+0x20`
  with `(creature+0x2e, [creature+0x36f]+0x6e3, 0xcb, &creature+0x1a)`
  and stores the returned dword in `creature+0x2e`; posts message 1 once
  elapsed time is at least `0xf`; always returns 1.
- `d4` (`0x47c2b0`): gets the tile's room with `0x44e4c0`, calls
  `0x4dbef0(room, &point, creature)`; when that succeeds it posts `0xd3`
  through `0x46e650(..., 0xd3, 0)`; always returns 1.
- `f2` (`0x47c220`): reads `creature+0x48`; if below `0x1000` it calls
  `0x487db0(creature, &{value + 0x258})` and returns 1. Otherwise it
  clears `creature+0x3cc`, sets the argument to `0x1000`, and reposts
  message 1; if accepted it calls `0x487db0` and returns 1, otherwise it
  returns 0 without changing `+0x48`. `0x487db0` stores the argument at
  `creature+0x4d2`, computes speed from `definition+0x626` scaled by the
  level table and fixed-point multiply `(a*b)>>12`, writes the result to
  `+0x48` and `+0x4c`, and zeroes `+0x58`/`+0x5c`. The port recomputes
  the scale and size the same way, including row 29, clears the
  `+0x58`/`+0x5c` words and tracks the `+0x3cc` skip flag.
- `f7` (`0x47c6c0`): returns 1 for an active job; otherwise it requires
  `now < brain+0x7e + 0x32` and `0x48e3f0(creature, 0x2b)` non-zero, then
  starts job `0x2b` via `0x48e430(creature, 0x2b, 0, 0, 0)` and returns
  1; any failed test returns 0.
- `ff` (`0x4705b0`): reads target id `creature+0x4ba`, requires the live
  byte `[id+0x6d85c8]` and class byte `thing+0x12 == 0`. With an active
  job it sets bit 3 (`0x8`) of `target+0xf0`, computes the heading to the
  target with `0x6500d4`, turns toward it through `0x4a97e0`, and
  returns 1. With no active job it requires `0x449e70(level+0x9da, pos,
  targetPos, 0, 1)` non-zero, starts job `0x36` via `0x48e430`, calls
  `0x4c71d0(creature+0x123, creature)`, and returns 1; else 0.
- `103` (`0x4706c0`): the same target validation; an active job returns 1
  immediately, while an idle creature that passes `0x449e70` starts job
  `0x36` and calls `0x4c71d0`, returning 1; failures return 0.

The port runs `4e`, `c7`, `cc`, `cd`, `d0`..`d2`, `f2`, `f7`, `ff`,
`103`, `109` and `e0` in `Creature::run_simple_message_handler` and the
same bodies for heroes. The point handlers `47`, `de` and `107` also run
from both passes through `run_heart_offer_handler_at`,
`run_disarm_random_point_handler_at` and
`run_random_owned_point_handler_at`. `107` and `de` share
`random_owned_clear_tile` (including the second-pass quirk); `107` passes
radius 10, checks full health and the blocking-object set built from every
owner's room objects (`object_blocks_tile`), while `de` decrements the
shared `disarm_deadline` countdown and calls `path_is_reachable`, a
four-neighbour BFS over the port's single floor that rejects rock, water,
lava, doors, solid terrain codes and blocked furniture, as the stand-in
for `0x4c6fc0`; each reach query sets `MessageBrain::reach_flags` bit 2
for the `0x80` flag. `reach_cell_byte` and `reach_transition` model the
cell byte, including `Grid::cell_dynamic` bits `0x2`/`0x4`, and the
exact `0x4bec70` lighting edge test; dynamic bits are set only through
the `Grid` writers, not an automatic occupant hook. There are no stacked
floors or elevation edges in the level data or the A* search. `47`
stands in the owned `Tile::Heart` for the Heart room inner 3x3 and
`owner_position` for the species-`0xd` object; on success it clears the
purse and health, clears `DeadBodyOnDestroy`, reports the Create Imp cost
as mana for the side (clamped by `mana_max`). `World::cleanup` spawns a
corpse only when `DeadBodyOnDestroy` is set, `LeaveNoTrace` is clear and
the record's definition flags carry `0x8000` (the Imp row lacks it).
Handler results feed the same message-1 tail on failure and on a granted
offer.
The kind-0 idle/job chooser family `02`..`05`
runs from both passes through `run_idle_choice_handler`, sharing the
`brain+0xa7` deadline with the Rogue's `0xcb` timer and consuming the
map RNG; the Bile Demon second roll is consumed and its unmodelled shot
spawn is skipped. The room job chains `3c`..`3e` and `44`..`46` run
from both passes through `run_room_job_handler_at`: `3c`/`44` start job
`0x23` and post 1 then `3d`/`45`; `3d` follows the owner's active
research order and `45` uses banked manufacturing as the stand-in for
the unread `owner+0xa1c` byte; `3e`/`46` require the owned Library or
Workshop tile and post `0x35`/`0x3f`. `d4` runs through
`run_room_exit_handler_at`:
the port selects the exit deterministically by walking the connected
same-room component in sorted tile order and scanning the eight
neighbours clockwise from north; it posts message 6 as a stand-in for
`0x46e650`, clears an active job and returns 1 even when no exit is
found. The Hero Gate chooser `9c` runs from both passes through
`run_hero_gate_action_handler`: it requires terrain 34 owned by the
actor's side, cancels an active job on think count 1, and starts job
`0x39`/`0x23` from action scripts `0x1c`/8 with argument 1. The
occupied-tile handler `108` runs from both passes through
`run_occupied_tile_action_handler`, using a port occupancy test for
room tiles, Heart, Portal and hero-gate terrain, and starts job `0x0b`
with argument 1. `d2` keeps the sound handle in
`MessageBrain::sound_handle` and
sets it to `0xcb` only when zero; playback is not modelled. `ff`/`103`
take their target from the world's live snapshot, use `line_is_clear`
for `0x449e70`, queue the target's `+0xf0` bit 3 for the world to apply,
and treat `0x4c71d0` as a no-op. The creature and hero loops post
message 1 whenever any decoded per-message handler returns 0, matching
`0x471e90`'s tail after the handler call, so no-op rows, `c7`, `fb`'s
31st call, the cleanup handlers, failed tile tests and ally posts clear
back to state 1. The handlerless action dispatcher runs both before and
after the message handlers, so an untimed handlerless action started by
`f7` (`0x2b`) or another handler clears on the same call.
Heroes now carry `movement_mode`, `PrisonOwner` and CombatPitFighter;
`c7` clears the mode and the lightning reaction skips `0xfc` while
`PrisonOwner` is nonzero. The shared `0x6172d0` no-op rows `37`, `3a`,
`81`, `af`, `c6`, `da` and `fa` also run. Heroes also run the kind-0
room-presence handlers, the kind-14 `72` handler and the full kind-1
`01` handler from their own loop. `01` clears `PrisonOwner` and
GoodJob, posts the Combat Pit sequence, tests the embedded
`creature+0x4f1` block (target tile words and deadline, now kept in
`MessageBrain`) against three quarters of maximum health, and sends
the owner/definition reply. Both passes now apply the `0x485190`
map-mark stand-in through `run_kind_one_handler_at_with_map`, clear the
`+0x103` force vector and Fleeing bit, and run the possessed-follow
helper `0x460ca0` before the Combat Pit branch. The stand-in uses fixed
radius constants and `Grid` marks, and the local map-query skip is an
unowned actor tile; the original room-object flag writes and sound/event
calls are not modelled. `accept_target_block` models the accepted
`0x4604b0` tail, while its selection logic remains open. The
`7f` torture handler selects the room's station through the decoded
`0x4e6d60` busy/nearest rules, records the room owner, posts `0x80`,
raises creature event 8, applies the wall-facing or station point and
both `0x44cc60` tails, and clears health through the chair vtable `+0x20`
kill branch. The Torture Chamber cleanup handlers `82` and `84` clear the
creature scratch words at `+0x64`/`+0x66`/`+0x68`, and `82` also
cancels an active job other than `0x15`. The kind-22 combat family
`c4`, `c5`, `c8`, `f8`, `f9`, `100` and `101` runs from both passes
through `run_kind22_creature`/`run_kind22_hero`. `c4`/`c5`/`c8` share
the block cleanup and flag clears, model the fighter/possessed gates,
fear delay (`kind2_block_34`), attack jobs `0x10`/`0x11` with their
`combat_stamp_slot`/`combat_stamp_11` stamps, selector-1 ring links,
`c8` movement modes and claim fallback, and the `c5` line-of-sight point
post. `f8` scans the same-side snapshot for a target-tag match, rejects a
far `0xf9` candidate, posts the `0xfb` scratch point with flag `0x80` for
an Imp, posts 1 then `0xf9`, and starts job `0x4f` from definition bit 0.
Candidate mode/state writes are copied back from the wrapper's local
scan into the pass-wide candidate list and applied to the actors at the
end of each pass. `f9`/`101` follow the active-job predicate, and `100`
turns on the class-6 target then posts `0x101` and starts job `0x37`. The
`0x45FF30` shortcut, push vectors, manager events and log strings remain
stand-ins. Kind 23 `d5`/`d6`, kind 25 `bb`..`bd` and kind 31 `8b`..`8d`
run from both passes as well: `d5` posts `0xd6`, steps along the facing
table offset and arms the `+0xab` deadline; `d6` clears `+0x3e5` bit 15
and walks the pit state machine; kind 25 gates on owner `+0x76` bit 2,
posts the `0xbc`/`0xbb`/`0xbd` points and clears `+0x3e5` bit 20 on
failure; `8b`/`8c`/`8d` pick the point/job tail, the `0x45`/`0x46` job
choice and the cached-position `0x8b` repost. Target-thing resolution,
room-action and path stand-ins follow the port's existing policy. Other
per-message handler bodies remain unported.

### Kind 7: the 25 per-message handlers

Kind 7 has no enter, think or leave slot; all 25 message rows carry their
own handler pointer (`4b`..`4e`, `60`, `be`..`c3`, `ce`, `cf`, `d3`, `f0`,
`f1`, `fc`..`fe`, `104`, `105`, `10a`..`10d`). The movement, room-lookup
and job helpers described in the kind-18 and kind-0 sections apply here;
the portal rows `c1`/`c2` and the trap rows `ce`/`fc`..`fe` are also
covered in "Verified: what fires the portal effect `0x4510e0`" and "The
four ids the trap-damage predicate answers for" above.

**`4b`..`4e` and `60`.**

- `4b` (`0x46d110`): copies the creature position to a point, overwrites
  its third dword with `0x2000`, calls `0x4ac0d0(creature, &point)`,
  clears `creature+0x3cc` and returns 1. The port runs this from both
  simple-handler passes: it stores the tile-centre point with z `0x2000`
  in `MessageBrain::torture_point` and clears `skip_scale_setting`.
- `4e` (`0x46da30`): calls the clock `0x50b3c0` and discards the result.
  When no job other than `0x15` is active it starts action 18 (job `0x12`)
  through `0x48e430(creature, 0x12, 0, 0, 0)`. Always returns 1.
- `60` (`0x451bf0`): searches the owner's rooms with
  `0x4bc7b0(owner, creature, 4, creature+0x1a, &room, 0x80)` for the
  nearest Hatchery. If found it asks `0x4d9e80(room, &point, 1, 0)` for a
  tile and posts `0x60` with `0x46e840(brain, room, 0x60, 0x80)`,
  returning 1 when that post succeeds. Otherwise it rolls the LCG at
  `context+0x15a0` for one of the four orthogonal neighbours, tests them
  in order with the `+0x1d8` tile slot and rejects a terrain record whose
  `+0x17b` dword has bit 0, 7 or 8 set (`0x81` or `0x100`), falls back
  to the creature tile, rolls the LCG modulo 9 and ORs the signed word
  pair from entry `n` of the 4-byte table at `0x689480` into the tile
  coordinates. It then posts `0x60` at that point with
  `0x46e650(brain, &point, 0x60, 0x80)` and returns 1.
- `4c` (`0x46d160`): on think count 1, when `definition+0x686` bit 0 is
  set and bit 7 is clear, it explores the Heart branch: the tile must be
  room kind 5 (`0x44c570(tile, 5)`), its room must make
  `0x4cf6a0(room, x>>12, y>>12, ownerId, typeId)` return 0 (the final
  argument is not read), and its
  ObjectList is walked for a class-2 object with species byte
  `+0x12b == 0xd`. For each such object it computes the heading to its
  position with `0x6500d4`, takes the sine and cosine tables at
  `0x6b59e8`/`0x6b61e8`, scales both by `0x8000`, and calls
  `0x4a8ae0(creature, &{sin, -cos, 0})`.

  On every think it then applies tile effects in this order:

  - Indoor Temple (`0x44c570(tile, 0xd)` and `0x44cc60(tile)`): when
    `creature+0x22 - 0x44d110(tile, creature+0x1a) < 0x1000`, calls
    `0x4e6680(room, creature)`.
  - Torture Chamber (`0x44c570(tile, 0xc)`): calls `0x486cf0`, saves the
    three dwords at `creature+0x103`, zeroes the first two, and builds
    the tile-centre point `(x>>12<<12+0x800, y>>12<<12+0x800,
    creature+0x22)`. If it differs from the position it re-registers it
    with `0x4ac0d0` and writes it to `creature+0xf5`.
  - Indoor Combat Pit (`0x44c570(tile, 0x10)` and
    `0x44cc60(tile)`): builds the tile-centre point, overwrites the low
    12 bits of its x and y with two LCG draws, calls `0x4ac0d0` and
    writes the point to `creature+0xf5`.
  - When the creature's vtable `+0x88` slot is non-zero, copies its
    position, subtracts `0x800` from z, and calls `0x4ac0d0` with it.

  If `0x4a8b60(creature)` is zero it returns 1. Otherwise it plays the
  manager sound `0xf6` at the creature (skipping it for an indoor
  Temple), posts message 1 with `0x471c10`, and cancels an active job
  other than `0x15` with `0x48ea30`. If `creature+0x3e5` has bit 21
  (`0x200000`) set it calls `0x458ec0` and returns 1. Otherwise it
  writes bit 26 (`0x4000000`) of `+0x3e5` from whether the tile is
  occupied (`tile+2 & 0xfff`). When the tile's owner is neither
  `creature+0x28` nor `0x6dd5d0`, the tile is occupied and
  `0x4ddf30(creature, 1)` is zero, it resolves the room with `0x44e4c0`
  and asks `0x4dbe70(room)` for an action id. A non-zero action posts
  message 1 and the action; when both posts are accepted it copies
  `word [room+0x1d]` to `creature+0x3ca` and returns 1.

  When definition bit 0 is set and owner byte `[owner+0x1000]` is at
  least 3, it calls `0x47bd90` and returns 1 if that succeeds.
  `0x47bd90` requires state kind `0x472f30(brain) != 0x16` and
  `0x459a30(creature, 0) != 0`, calls `0x45bea0`, and walks the thing
  chain on the four tiles at `0x6b0dd0` for a class-4 thing with
  `+0x108 == 0`, owner other than `0x6dd5d0` and
  `0x4b5900(ownerRecord, thingOwner) == 0`; a hit calls
  `0x4873a0(creature, thingId)` and `0x45bea0`, returning 1.

  If that test is not taken, the tile must be occupied and its owner
  word (`tile+8 & 0xfff`) must equal `creature+0x28`. The room kind at
  `room+0x18` indexes the jump table at `0x46d874` and byte table at
  `0x46d890` by `kind - 1`; the exact branches are:

  - Treasury (1): requires the creature's `TypeId` to be the Imp type at
    `[0x694de4]` and `0x462b10(brain, 0)` non-zero; it then runs
    `0x462bb0(brain)`.
  - Portal (3): requires `0x44c500(tile, 3, creature+0x28, 0)` and
    `tile+0xc == 4`; when its `TypeId` differs from the Imp type at
    `[0x694de4]` it posts `0xc2`.
  - Heart (5): `tile+0xc == 0x40` posts `0x47`; otherwise, when the
    creature is that Imp type, it runs `0x462b10(brain, 0)` then
    `0x462bb0(brain)`.
  - Workshop (10): for that Imp type it calls `0x463220(brain, room)`
    and returns that result.
  - Torture Chamber (12): when not that Imp type it clears word
    `creature+0x4e9` and posts `0x7f`.
  - Temple (13): when indoor (`0x44cc60(tile)`) and `0x4dbe30(room)`
    is non-zero, it posts message 1 and that action.
  - Any other room kind falls through to the `0xb` post below.

  If no branch has returned, it posts `0xb` and returns 1 only when
  that post is accepted. When definition bit 0 is clear or the owner
  byte is below 3, it skips the room-kind switch and instead calls
  `0x489760(creature, 0xfc)` if the tile is empty or
  `0x4ddf30(creature, 1)` is non-zero, else calls
  `0x4ddf30(creature, 0)`, and returns 1.
- `4d` (`0x46d8a0`): when think count is at most 1 it cancels an active
  job other than `0x15` and starts job `0x13` with
  `0x48e430(creature, 0x13, 0, 0, 0)`. If a job other than `0x15` is
  then active, it jumps to the final scan below. Otherwise it zeroes
  the three dwords at `creature+0x103`; if definition bit 14
  (`0x4000`) is set it posts `0xeb` and returns 1. Otherwise it looks
  up room id `creature+0x3b8` and returns the result of posting `0x3f`
  for kind `0xa`, `0x73` for `0xb`, or `0x7f` for `0xc`. For a zero
  room id or another kind, definition bit 0 set posts `0xa` and
  returns 1 only when accepted, else 0. The final scan (`0x46d9b6`)
  walks the thing chain on the creature's tile through thing word
  `+0xc` and zeroes `creature+0x103` for a class-4 thing whose owner
  word `+0x28` differs from `creature+0x28` or whose dword `+0x110`
  is non-zero, then returns 1.

**`be`..`c3`: owner bytes and portal rows.**

- `be` (`0x450c40`): returns 1 early while a job other than `0x15` is
  active. It does not write `creature+0x3ca` (`PrisonOwner`); the
  `0x4897b0` call in `0x451dd0` only tests that word equals zero.
  Otherwise, when the context's `+0x264` slot returns the
  creature's owner word, it plays manager sound `0xe0` with
  `definition+0x6e3` at the creature and stores the handle at
  `creature+0x2e`; it clears words `creature+0x95`, `+0x97` and
  `+0x99`. It copies the position, adds the 12-byte offset
  `0x48c3c0(def, 0)`, resolves the tile with the `+0x1d4` slot,
  computes `0x44d110(tile, &point)` into the point's third dword,
  calls `0x4ac0d0`, writes the point to `creature+0xf5`, posts message
  1 through `0x483240(creature, 1)`, calls `0x451dd0`, and returns 1.
  `0x451dd0` requires `0x4897b0(creature) != 0` (word
  `creature+0x3ca == 0`), dword `def+0x5d6 != 0`,
  `0x487390(creature) == 0`, word `creature+0x3b6 == 0` and byte
  `def+0x771 != 0`; it maps that byte through the context's `+0x188`
  slot to record byte `+0x114`, asks `0x4d5680(owner, byte, &pos,
  &thing, creature)`, and on success posts `0x50` to that thing with
  `0x46e840(brain, thing, 0x50, 0xe8)`; its return value is that
  post's truth.
- `bf` (`0x450e00`): sets bit 14 (`0x4000`) of `creature+0x3e5`. It
  walks the player chain headed by `word [context+0x7a]` through the
  thing table and `thing+0x3a`, calling
  `0x4bc240(player, 3, creature+0x1a, &room, 1)` for each, and keeps
  the Portal candidate with the smallest squared 12-bit distance from
  the creature to the room centre words `+0x27`/`+0x29`. With a
  candidate it calls the context's `+0x1d8` slot at
  `(byte [room+0x2d] + 1, byte [room+0x2e])`, converts the returned
  tile pointer through `[0x6cd194]` and `[0x6cd188]` (`(ptr -
  [0x6cd194]) >> 4`, then quotient and remainder modulo
  `[0x6cd188]`), builds a tile-centre point from quotient and
  remainder, posts `0xc0` with `0x46e650(brain, &point, 0xc0, 8)` and
  returns 1. With no candidate it calls `0x483c80(creature)` and
  returns 0.
- `c0` (`0x451010`): resolves the tile at the creature position; when
  `0x44c500(tile, 3, creature+0x28, 0)` is non-zero or bit 14
  (`0x4000`) of `creature+0x3e5` is set, it takes the room with
  `0x44e4c0`, builds the point from room words `+0x27`/`+0x29`
  (`<<12+0x800`) and shifts its y by `-0x400` when the room y is
  greater than `creature+0x1e`, else by `+0x400`. It posts `0xc1` at
  that point with `0x46e650(brain, &point, 0xc1, 0x6e)` and returns 1
  when accepted, else 0.
- `c1` (`0x4510e0`): the portal departure effect already traced in
  "Verified: what fires the portal effect `0x4510e0`": raises
  condition `0x3f`, posts player message `0x3d`, calls
  `0x4d1c20` with its `TypeId` (`creature+0x36e`), plays manager sound
  `0xdf` with
  `definition+0x6e3`, posts player record `0x13`, makes the optional
  `+0x388` call when word `[record+0x423]` is non-zero, removes all
  GoldHeld through `0x483460`, clears bit 5 (`0x20`) of
  `creature+0x3e5`, calls creature vtable `+0x20`, and returns 0.
- `c2` (`0x450d80`): on think count 1 calls `0x486cf0`; it resolves
  the tile and requires `0x44c500(tile, 3, creature+0x28, 0)` and
  `tile+0xc == 4`, then raises condition `0x3f` with
  `0x491be0(creature, 0x3f, 0, 0)`, posts owner message `0x3d` with
  `0x4bdae0`, calls `0x4510e0` and returns 1; any failed test returns
  0.
- `c3` (`0x451200`): on think count 1 starts job `0x2b` via
  `0x48e700(creature, 0x2b, 1, 0, 0, 0)`. Every think where
  `think count % (3 * [0x6dd618]) == 0`, it calls
  `0x48ead0(creature, job)` and reads word `[jobObject+0x19]`; it then
  plays a manager sound with `definition+0x6e3` and that word at the
  creature and stores the returned handle at `creature+0x2e`. It
  returns 1 when a job other than `0x15` is active, else 0. The port
  runs the job start and active-job result from both simple-handler
  passes and omits the periodic sound call.

**`ce`, `cf`, `d3` and the `fc`..`fe` chain.**

- `ce` (`0x47b9e0`): plays manager sound `0xc7` with
  `definition+0x6e3` at the creature and stores the returned handle at
  `creature+0x2e`; starts job `0x34` via
  `0x48e700(creature, 0x34, 1, 0, 0, 0)` and posts `0xfc` with
  `0x471c10`. When both succeed it calls `0x487420(creature, &angle,
  0)`, stores the result word at `creature+0xf3`, derives a point
  through `0x487690(creature, &point)` and re-registers it with
  `0x4ac0d0`; it returns 1 when both succeeded, else 0.
- `fc` (`0x47baa0`) and `fd` (the thunk `0x47ba90` to it): wait
  `definition+0x74c` ticks from the message stamp `+0x18`, then run
  the type-`0x65` creation path that posts `0xfe` on failure; the
  full chain is described under "The four ids the trap-damage
  predicate answers for" above.
- `fe` (`0x47bbc0`): returns early while a job other than `0x15` is
  active; otherwise it calls the `+0x1d4` slot of the object at
  `message+0xc` with a position offset by `0x48c3c0(creature, 2)`
  through the sine and cosine tables, as described in the same note.
- `cf` (`0x47beb0`): plays manager sound `0xc7` with
  `definition+0x6e3` at the creature and stores the handle at
  `creature+0x2e`. If a job other than `0x15` is active it cancels it
  with `0x48ea30`, then starts job `0x40` through
  `0x48e700(creature, 0x40, 1, 0, 0, 0)` and posts `0x104` with
  `0x471c10`; it returns 1 only when both succeed, else 0. Both port
  wind handlers set the fixed `0xc7` sound-handle stand-in and gate the
  cancel on a job other than `0x15`.
- `d3` (`0x47c120`): returns 1 when dword `creature+0x22` is greater
  than sign-extended word `creature+0x26`. Otherwise it calls
  `0x487db0(creature, &{0x1000})` and clears `creature+0x3cc`. If
  definition bit 14 (`0x4000`) is set it posts message 1 and `0xe8`
  with `0x471c10` and returns 1; if definition bit 0 is clear it
  returns 0. Otherwise it calls the context's `+0x388` slot with
  event `0x1d`, owner word `creature+0x28`, the creature position and
  two local points, then calls `0x46d160` (row `4c`) and returns its
  result.

**`f0`, `f1`, `104`, `105` and `10a`..`10d`.**

- `f0` (`0x47c3b0`): scans the creature's tile and then an expanding
  square spiral for a usable tile. It rejects tiles outside the map
  (`+0x1fc`), tiles whose terrain byte `tile+0xa` equals the default
  terrain (`+0x2c0`) and terrain records whose `+0x17b` bit 0 is set;
  the ring count is capped at `2 * max(+0x1d0, +0x1cc)`. On the first
  accepted tile it builds the tile-centre point, posts `0xf1` with
  `0x46e650(brain, &point, 0xf1, 0)`, sets bit 29 (`0x20000000`) of
  `creature+0x3e5` and returns 1; no tile or a failed post returns 0.
  Before posting, both chosen coordinates are tested non-zero, so a hit
  on x=0 or y=0 also falls through to the 0 return. The port runs this
  on both actors with `Kind7TerrainContext`; the pass uses Rock (2) as
  the default terrain and twice the larger map side as the ring cap.
- `f1` (`0x47c660`): reads terrain byte `tile+0xa` at the creature
  and compares it with the default terrain (`+0x2c0`). On equality it
  posts `0xf0` with `0x471c10` and returns 1; otherwise it clears bit
  29 (`0x20000000`) of `creature+0x3e5` and returns 0.
- `104` (`0x47bf40`): with a job other than `0x15` active it returns
  1. Otherwise, if bit 27 (`0x8000000`) of `creature+0x3e5` is set it
  clears it and returns 1. Otherwise it starts job `0x35` via
  `0x48e700(creature, 0x35, 1, 0, 0, 0)` and posts `0x105` with
  `0x471c10`, returning 1 only when both succeed.
- `105` (`0x451bc0`): returns 1 when a job other than `0x15` is
  active, else 0, with no side effects (the same body as kind-0 `d0`
  and kind-18 `109`).
- `10a` (`0x4619d0`): on think count 8 it copies the creature
  position, sets its third dword to `0x2000`, calls `0x4ac0d0`, and
  writes the point to `creature+0xf5`; on every think it toggles bit
  0 (`0x1`) at `creature+0x44+0xae` (byte `creature+0xf2`) and posts
  `0xcf` with `0x483240(creature, 0xcf)`, returning 1.
- `10b` (`0x475660`): the trivial `return 1` body.
- `10c` (`0x4708c0`): with a job other than `0x15` active it returns
  1. Otherwise, when the clock `0x50b3c0(context) > brain+0xb7`, it
  calls creature vtable `+0x24` with word `[0x6dd5d4]`, posts message
  1 with `0x483240(creature, 1)`, calls
  `0x484360(creature, 0x13, owner, 0)`, calls
  `0x4ba8e0(context+0x2de4, 0x12, owner, word [creature+4], 0, 1)`,
  and returns 1. The port runs this body on both actors from
  `run_kind7_10c_creature`/`_hero`: an active job returns 1, otherwise
  it waits through `MessageBrain::kind7_deadline` (`+0xb7`), picks the
  enemy side with the highest reconciled Treasury gold (ties keep the
  lower id), records it in `kind7_enemy_side`, arms the deadline for
  `0xf0` ticks, and posts `0x2c` to the actor's first owned Treasury
  through the message-7 room stand-in. With no enemy Treasury it posts
  1. The palette-colour write, vtable `+0x24` call and
  `0x484360`/`0x4ba8e0` notifications are modelled as `Kind10cEffects`;
  the `0x12` manager event is queued on `ScriptState::manager_events`
  and the GoodJob fields are stored on `MessageBrain`. The palette and
  vtable writes remain render/engine stand-ins.
- `10d` (`0x47c730`): with a job other than `0x15` active it returns
  1. Otherwise it rolls the LCG at `context+0x15a0` modulo 100 and
  scans the 12-byte `{low, high, job}` bands at `0x68a488` when
  definition bit 0 is set, or `0x68a410` when it is clear; the scan
  stops when the next band's low dword is `0x65`. If a band contains
  the roll and `0x48e700(creature, job, 1, 0, 0, 0)` accepts the job,
  it calls `0x487db0(creature, &{0xc00})` and returns 1; otherwise it
  advances to the next band and returns 0 after the terminator.

### Kinds 1, 2, 20, 21, 24, 27, 29 and 30: remaining handlers

These eight kinds have no enter, think or leave slot. Their 23 message rows
are decoded here. "Active job" again means a job id other than 0 and
`0x15`, and `now` is `0x50b3c0(level)`. `0x46e650(brain, &point, id, flag)`
is the point post used by kind 18; in the owner-flag calls below the
flag is `0x80` when the creature's `TypeId` at `+0x36e` equals the global
Imp type `[0x694de4]`, else 0.

Shared bodies:

- `0x458ec0(brain)` is the shared removal body. It returns 1 when the
  current message id `brain+0x10` is already `0xd5` or `0xd6`. Otherwise
  it posts `0xd5` and returns 0 when that fails; on success it takes
  facing/position words through `0x487420`, stores a point from `0x487690`
  through `0x4ac0d0` and at `creature+0xf5`, zeroes `brain+0xa7`, vector
  blocks `creature+0x103` and `creature+0x10f`, and timers `+0x452`/
  `+0x454`, calls `0x487970`, and posts message 1 with `0x483240` when
  state kind `0x472f30` is `0x16`. It returns 1.
- `0x485190(creature)` updates the map around the creature. It returns
  early when `PrisonOwner` `+0x3ca` or bit 21 (`CreatureDying`) is set.
  For the current player (`[0x6cfee0]` vtable `+0x264`) it takes radius
  `def+0x77b` clamped to 2..7; for another owner it consumes one count at
  `creature+0x468` when `+0x469` names that player and uses radius 1. It
  then marks clamped square tiles around the creature through `0x44d680`
  where the map byte at `+0xb3f` offset is non-zero, and, for the local
  owner again, marks every tile within the squared `def+0x783` radius
  through `0x44d790` (`tile+9` bit `0x20` is tested at `0x485485`, but
  every branch reaches the `0x44d790` call, which keeps its own flag
  guard). Both helpers set a tile flag (`tile+8` bit `0x2000` or
  `tile+0xb` bit `0x40`), call `0x50b3b0` on `[0x6cd19c]` with the
  tile-centre point, and write a map word with `0x44a770`; `0x44d680`
  can instead call `0x4ddd10` when occupied and `[thing+0x19]+0x452`
  is 3, 4 or 8. The routine skips marking when the `[0x6cfee0]` map
  query succeeds and returns a record with `[record+0x10c] == 0`. Every
  shipped `Creatures.kwd` row carries `0x4000` at `+0xec8` and `0x6000`
  at `+0xd01`, so `+0x77b` is `(0x4000 + 0x800) >> 12 = 4` and `+0x783`
  is `0x6000` (a 6-tile round light). The port's
  `update_map_around_actor` keeps the early return, local/other radius
  and `+0x468` count rules (decrementing only when the old count is
  nonzero and `+0x469` is the local player), marks `Grid` bit 0 for
  owned tiles in the square and bit 1 for the local owner inside the
  strict fixed-point radius, logs each `0x50b3b0` broadcast through
  `mark_map_square`/`mark_map_light`, and writes the `0x44a770` map
  word. It treats an unowned actor tile as the `record+0x10c` skip and
  uses ownership for `+0xb3f`; map words are still the constant `0xd`
  stand-in rather than `0x44a7a0`'s computed value.
- `0x460ca0(brain, id)` clears `creature+0x475` when it equals `id`, then
  requires `0x489a40(creature)` and an accepted `0xf3` post. Success stores
  `id` at `+0x475`, sets `+0x471 = now`, calls `0x486cf0` and returns 1;
  failure clears `+0x475` and returns 0. The port models the gate in
  `follow_gate_open` (the `0x489a40` tests) and the body in
  `run_follow_target_at` on both actors; the `0xf3` post uses the brain
  path and the `+0x289` selector word is kept as
  `MessageBrain::selector_289` with no writer.
- `0x4734c0(brain, job)` is the GoodJob switch already listed under kind-0
  row `df`; it accepts GoodJobs 0..27 (only `0x0a` and `0x10` when owner
  record byte `+0x76` bit 2 is set) and stores the job at `brain+0x64`.
  `0x472fc0` posts `0xeb` and returns 1 when definition `+0x686` bit 14
  is set (the current message `0xef` also returns 1 without posting);
  otherwise it tries the definition's `0x78b` job entries from `0x48c240`
  (shuffled by `0x627a90`, throttled by `brain+0xfd`), falls back to
  queuing action (3,3, word `+0x6c7`) through `0x473800`, and returns 0.
  Filler `0x55F170` copies three 12-byte slots from `Creatures.kwd`
  record `+0xE14` into settings `+0x1204`; the definition copier
  `0x48A150` packs them into `+0x628` behind count `+0x78b` as 6-byte
  entries: dword low byte (job id) at `+5`, word `+0` at `+0`, word `+2`
  at `+2`, and byte `+8` at `+4`. `creature_record_job_entries` and
  `creature_record_has_job` model the shipped slots in 1-based id order;
  only row 29 (Lord Of The Land) lists job 9.
  `0x473340` tries owner query `0x4b1610` 7/0x10/0xf -> jobs 4/`0x1a`/9;
  with no accepted job it posts point message 1 flag `0x80` near the
  centre found by `0x4bc4b0(owner,5,&room)` using two random ±2 tile
  offsets, and returns 0.
- `0x47bfc0(brain)` posts `0xd0`; when that is accepted and
  `0x48c5d0(def, 8)` bit 0 is set, it cancels an active job, rolls
  `LCG % 3 + 2`, starts job `0x23` at the creature position through
  `0x48e760`, calls `0x486cf0` and returns 1 when the start succeeds;
  when the job gate or start fails it reposts `brain+0x10` and returns 0.

**Kind 1 (`01`, `59`, `5a`).**

- `01` (`0x472290`): calls `0x485190`, clears the three dwords at
  `creature+0x103` and bit 18 (`Fleeing`) of `+0x3e9`. If word `+0x475` is
  non-zero it calls `0x460ca0(brain, id)` and returns 1 when that
  succeeds. When bit 15 (`CombatPitFighter`) of `+0x3e5` is set and bit 21
  (`CreatureDying`) is clear, it posts message 1 then `0x87` (both flag
  0); an accepted `0x87` returns 1, otherwise it clears bit 15 and returns
  1. It then clears `PrisonOwner` `+0x3ca` and `brain+0x64` (GoodJob).
  If the embedded block at `creature+0x4f1` has a non-zero word `+0x2c`:
  - while `now < dword [block+0x30] + 0x1f4` it computes three quarters of
    `def+0x692` scaled by level row `0xe1` (level 1 direct); when current
    health `creature+0x40` is above that, it builds the centre of words
    `block+0x2c`/`+0x2e` and posts point message 1 (flag `0x80` for a
    local owner). An accepted post zeroes `+0x2c`, `+0x2e` and `+0x30`
    and returns 1;
  - when the deadline has passed it zeroes those three fields; health at
    or below the threshold, or a failed post, falls through uncleared.
  Finally it dispatches on owner word `creature+0x28` and definition
  flags: owner `[0x6dd5d4]` posts `0x5a` and returns 1; owner `[0x6dd5d0]`
  sets `brain+0x7e = now+0xc`, posts 5 and returns 1; else definition bit
  0 posts `0xa` and returns 1; else definition bit 14 posts `0xeb`
  (unless `creature+0x25d == 0xef`) and returns 1; else it posts `0x59`
  and returns 1 regardless of that post's result. The port runs the
  map update through `run_kind_one_handler_at_with_map`, zeroes
  `MessageBrain::force_vector`, clears `fleeing`, runs
  `run_follow_target_at` when `follow_target` is nonzero, and makes the
  Combat Pit test require `!dying`; the old single-grid entry point is
  retained without the map marks.
- `59` (`0x4727e0`): with bit 21 set it calls `0x458ec0` and returns 1.
  Otherwise it clears bit 20 (`CallToArmsOn`) and bit 3 (`RebelActive`)
  of `+0x3e5`. If word `+0x3f1` (`CasinoBigWinnerGameTickRemaining`) is
  non-zero it posts 1 then `0x98`; an accepted `0x98` returns 1. When
  owner record `[creature+0x2a]` byte `+0x76` bit 2 is set, it builds the
  centre of owner words `+0x13a`/`+0x13c` and posts point message `0xbc`
  (flag `0x80` for local); acceptance sets bit 20 (`CallToArmsOn`) and
  returns 1, failure calls `0x4ba8e0(context+0x2de4, 0x4d, owner, 0, 0,
  1)`. If `LairId` `+0x3b6` is zero and `0x451dd0` succeeds it returns 1.
  Then `brain+0x6e` non-zero is tried through `0x4734c0`: acceptance
  returns 1, failure clears `+0x6e`; `brain+0x68` non-zero is tried the
  same way but is not cleared on failure. Next `0x472fc0` and `0x473340`
  are tried, each returning 1 when it succeeds. Otherwise it sets
  `brain+0x7e = now+0xc`, posts 3 and returns whether that post is
  accepted.
- `5a` (`0x472750`): with bit 21 set it calls `0x458ec0` and returns 1.
  When `creature+0x462` bit 2 is set it posts `0xdb` flag 0 and returns
  1. Otherwise it tries `0x4734c0(brain, creature+0x408)` (`GoodJob`);
  acceptance returns 1. It re-tests `+0x462` bit 2 and posts `0xdb` if
  set; otherwise it sets `brain+0x7e = now+0xc`, posts 4 and returns
  whether that post is accepted.

**Kind 2 (`06`..`09` and `58`).**

- `58` (`0x47b8f0`): with an active job it returns 1. When
  `now - brain+0x18 < brain+0xe3` it calls
  `0x48e700(creature, 0x2b, 1, 0, 0, 0)`, ignores the result and returns
  1. Otherwise it posts `brain+0xdf` with flag 0, stores 1 at
  `brain+0xdf`, and returns 1 only if that post is accepted.
  The port runs this body from both passes through
  `run_simple_message_handler`; `MessageBrain::kind2_delay` holds the
  `+0xe3` threshold word, whose writer remains unported.
- `06` (`0x46da70`): when `0x48eaf0(creature)` returns low byte 4 it
  returns 1. When the owner is local it rebuilds the creature position
  through `0x4cbc20`, `0x4cbad0`, `0x4cbb70`, `0x4cbbf0` and
  `0x4ac0d0(&point)`. It compares the squared distance from
  `brain+0xe3`/`+0xe7` to the creature (`abs`, `square >>12`, summed):
  below `0x200` it clears bit 0 of `creature+0xf0` and sets
  `creature+0x3da = 1`, otherwise it toggles bit 0 of `+0xf0`. If
  `0x4cbc50(creature+0x123)` is `0x10000` it calls `0x486cf0`, posts
  `brain+0xdf` flag 0, writes 1 there, and returns 1 on acceptance (else
  0); any other `0x4cbc50` result returns 1. `0x4cbc50` jumps to
  `0x4cb600`, which returns `0x10000` when `+0x10e` bit 6 or the route
  total `+0xfa` is zero, else `0x10000 - ((remaining << 16) / total)`.
  `0x4c70c0` copies flag bits 1 and 2 and 7 into bits 17..19 of
  `creature+0x3e5` and commits the point through `0x4cbad0`, which stores
  shifted-by-4 16.16 endpoints at `+0x84`..`+0x90` (read back by
  `0x4cbbf0` and `0x4cbc20`). The port's `motion` module reproduces these
  helpers and the stop bit, and `run_kind2_motion_handler_at` now runs the
  `06`/`07`/`09` bodies from both passes: `06` accepts state 4 early,
  rebuilds an Imp's endpoints, updates `+0xf0` and `+0x3da`, and on
  completion cancels, posts `brain+0xdf`, writes 1 and clears the point.
  Kind-2 world movement syncs BFS route endpoints and tile-step remaining
  length through `sync_kind2_route` while retaining tile-by-tile stepping.
- `07` (`0x46e220`): the same owner-dependent position rebuild and
  squared-distance test, but it only clears bit 0 of `+0xf0` below
  `0x200` and toggles it otherwise, without setting `+0x3da`. If
  `0x4cbc50` is not `0x10000` it returns 1. At `0x10000` it calls
  `0x4cbad0(creature+0x123, x, y, 0, 0)`, resolves the tile with level
  slot `+0x1d4`, and requires an occupied tile (`tile+2 & 0xfff`), a room
  from `0x44e4c0`, `word [room+4] == word [brain+0xe3]` and
  `byte [room+0x18] == byte [brain+0xe5]`. Only when all hold does it
  cancel with `0x486cf0`, post `brain+0xdf`, store 1 and return 1 on
  acceptance; any other path returns 0. The port stores the target room
  as a synthetic anchor id and kind (`kind2_thing`) and compares it with
  `grid_room_key_at`; endpoint rebuild and cancellation follow `06`.
- `09` (`0x46e1f0`): with dword `brain+0xef` non-zero it decrements that
  field and tail-jumps to `0x46da70`; at zero it calls `0x486cf0` and
  returns 0. The port tracks the countdown in `kind2_wait` and tail-calls
  the `06` body.
- `08` (`0x46dc00`): the chase/interaction variant. Let `block` be
  `creature+0x4f1` and `targetId` be `word [block+4]` (`creature+0x4f5`).
  - If `0x6d85c8[targetId]` is zero it calls `0x45e210(creature)` and
    goes to the cancel path. Otherwise, when `targetId` is non-zero,
    bit 2 of `+0x3e5` is clear and target `+0x12` is zero, it calls
    `0x45e210` and `0x45bea0`; if `word [block+4]` changed it cancels.
    Cancel calls `0x486cf0`, posts `brain+0xdf` flag 0, stores 1 at
    `brain+0xdf` and returns 1 on acceptance, else 0.
  - Otherwise `0x45ff30(creature)` and `0x45df40(creature)` choose the
    branch. When `0x45ff30` is zero and `0x45df40` non-zero:
    `creature+0x475` non-zero returns 1; else delay `def+0x696` scaled by
    row `0xf3` (level 1 direct) is computed. Zero delay stores 0 at
    `byte [block+0x34]`, calls `0x626ce0(0x730a80, 0x688c30, ownerByte,
    0)`, posts `0xc8` and returns 1. Non-zero delay recomputes it into
    `ecx`, divides signed `word [block+0x28]` by it and caps at 4;
    `byte [block+0x34]` becomes `byte [0x6dda39] + (4 - capped) *
    (byte [0x6dda3a] - byte [0x6dda39])`, then posts `0xc8` and returns
    1. Definition `+0x686` bit 3 forces the stored byte to 0 in both
    cases.
  - The remaining path takes `target = thing[targetId]`. For target
    `+0x12 == 0`, it follows `word [target+4]` to the next thing and
    calls `0x45e2c0(creature)`: zero resets `byte [block+0x3f]`, else
    increments it and compares it with threshold `byte [0x6dda3b]`
    (owner `[0x6dd5d4]`) or `byte [0x6dda3c]` multiplied by
    `dword [level+4]+8`. Exceeding it stores the next thing's id in
    `word [block+0x3d]`, clears `byte [block+0x40]`, calls `0x45e210`,
    `0x486cf0`, posts `brain+0xdf` flag 0, sets `brain+0xdf = 1`, and
    returns 1 on acceptance else 0. Target `+0x12 == 4` sets a local
    flag instead.
  - It then compares the squared target/creature distance with
    `brain+0xf1`; below it, a non-zero
    `0x449e70(map, creaturePos, targetPos, flag, 1)` finishes through the
    same cancel/post/return path. Otherwise it decrements `brain+0xf5`;
    while non-zero it calls `0x46da70` and returns its result. At zero it
    copies the target position, optionally offsets it for
    `def+0x67e == 3` and live target: it takes the companion thing via
    `word [target+4]`, its facing `+0xf3`, angle `0x400` when
    `creature+0x51c & 0xf` is non-zero else `0x2000`, applies the
    sin/cos tables `0x6b61e8`/`0x6b59e8`, tests with `0x4aa140` and
    restores the plain point on refusal. If `0x4aa140` fails it cancels.
    When the creature is not already at `brain+0xe3`/`+0xe7`, it calls
    `0x4c70c0(creature+0x123, &point, 0)`: failure cancels, success
    copies the point to `brain+0xe3`/`+0xe7`, sets `brain+0xf5 = 0xa`,
    calls `0x46da70` and returns its result. Being already there skips
    straight to `0x46da70`.
  - The port runs this body as `kind2_eight_step` through
    `run_kind2_motion_handler_with_chase`; the world builds the context
    from a per-pass creature/hero snapshot (`Kind2ChaseContext`).
    `kind2_find_target` runs the `0x45bea0` scan over live hostile class-0
    actors with a free ring slot, scoring with `target_score`: near
    candidates need `line_is_clear`, non-Imp far candidates fall back to
    `path_is_reachable`, and the lowest score wins. The `.data` bytes
    `0x6dda39..3c`, `[[brain+0xc]+4]+8`, `0x45ff30` ring scan, `0x4aa140`
    cell test, `0x449e70` tile line and `0x4c70c0` commit are explicit
    stand-ins and side-effect flags applied to `combat_links`. The
    `0x45e2c0` test uses `brain.current == 6` and `brain.outer`
    `0xf8`/`0xc7`. The sin/cos
    tables are exposed by `motion::sin_angle_6b59e8` and
    `motion::cos_angle_6b61e8`, exact for all 2048 indices, and the
    stand-off offset is `motion::chase_standoff_point`.

**Kind 20 (`b8`..`ba`).**

- `b8` (`0x46f180`): starts at `word [[creature+0x2a]+0x36]` and walks
  the thing chain through `word [thing+8]`, accepting class `+0x18` 1, or
  class 5 whose byte `+0x97` bit 0 is clear, with dword `+0x49 > 0`. It
  builds the tile centre from bytes `+0x2b`/`+0x2c`, increments a seen
  count, tests `0x46e3f0(brain, &point, 0x80)` and keeps the nearest
  candidate by `0x44fd60`. With no candidate it returns 0 after calling
  `0x4ba8e0(context+0x2de4, event, owner, 1, 0, 1)` with event `0x31`
  when none was seen, or `0x26` when at least one was. With a candidate
  it calls `0x4d9e80(&point, 1, 0)` for a free tile, then looks on that
  tile for a class-2 thing with `+0x12b == 3`, substituting candidate
  word `+0x2d` when the tile word is zero and retrying while the
  coordinate pair does not match. A miss emits event `0x26` as above
  and returns 0. On a hit it rolls the LCG once, ORs the two dwords at
  `0x6893f0 + (roll & 7) * 8` into the low 12 bits of x and y, and posts
  point message `0xb9` with flag `0xe8`; acceptance returns 1, failure
  emits event `0x26` and returns 0.
- `b9` (`0x46f430`): resolves the creature's tile through level slot
  `+0x1d4` and returns 1 when both `0x44c500(tile, 1, owner, 0)` and
  `0x44c500(tile, 5, owner, 0)` vanish. Otherwise it builds the
  creature's tile-centre point, calls `0x4a96b0(&point, &word)`, and
  posts `0xba` through `0x471c10` when that word is zero. Always 1.
  The port implements this body on both actors, sharing the `0x4a96b0`
  alignment helper with `99`.
- `ba` (`0x46f4e0`): same tile and kind 1/5 probe; a miss returns 0. It
  takes the room with `0x44e4c0(tile)`, requires `PaymentNeeded` `+0x463`
  non-zero, and calls `0x4e90e0(room, xTile, yTile, PaymentNeeded)`. A
  zero amount increments `PaymentAttempts` `+0x467` and returns 0.
  Otherwise it gets a sound id from level vtable `+0x188(1)` record
  `+0x10e`, plays manager vtable `+0x20` sound `0xc3` at the creature,
  storing the handle at `creature+0x2e`; calls
  `0x5041f0(level, owner, &pos)`, `0x483380(creature, amount / 2)` and
  `0x486820(creature, -amount)`; when `+0x463` is zero it queues action
  4 with `0x47f410(brain+0x20, 4)`; and plays sound `0xca` with
  `def+0x6e3`. Finally it scans `def+0x78b` entries from
  `0x48c240(def, i)` for byte `+5 == 9`, calls `0x44e840(brain)` on the
  first match and returns its result; no match returns 0.
  The port implements `ba` on both actors at world level through
  `World::run_kind20_ba_creature`/`_hero`: the tile probe, room-tally
  payment, attempt counter, capped half-credit, bill subtraction, timer
  slot 4 helper, cue stand-in and `0x44e840` purse gate (`owner_f26`,
  settings 273 shipped zero) plus nearest owned Casino point move to
  `0x8e`. The `+5 == 9` match comes from the actor record's
  `creature_record_has_job(record, 9)` template slots, so no caller flag
  exists. `0x4da4f0`/`room+0x53` Casino eligibility is omitted.

**Kind 21 (`d8`).**

- `d8` (`0x47c340`): builds a point from `AlarmPosition` words `+0x438`
  and `+0x43a` (`<<12+0x800`, z 0) and calls
  `0x46e650(brain, &point, 1, 0x80)`. It returns 1 when accepted, else 0.
  The port implements this body on both actors with the `0x46e650` tail:
  message 6, outer id 1, the point and flag `0x80`, and an active-job
  cancel. `AlarmPosition` is stored transiently on `MessageBrain`.

**Kind 24 (`c9`..`cb`).**

- `c9` (`0x458700`): resolves `TrapTagId` `+0x43c`; a bad presence byte
  or class other than 3 clears `+0x43c` and returns 0. Otherwise it
  builds a point from the thing's position `thing+0x1a` with low 12 bits
  of x forced to `0x7ff` and of y to `0x2aa` (the tile edge), keeps z,
  and posts point message `0xca` flag 0. Failure clears `+0x43c` and
  `word [thing+0x114]` and returns 0; success returns 1.
- `ca` (`0x4587c0`): builds the creature tile-centre point and calls
  `0x4a96b0`; if that event word is non-zero it returns 1 without arming.
  Otherwise it rolls the LCG once, sets
  `brain+0xa7 = now + roll % 200 + 50`, posts `0xcb` flag 0 through
  `0x471c10`, and returns 1 regardless of the post result.
- `cb` (`0x458880`): returns 1 while an active job exists. Resolves
  `TrapTagId` as above and clears it returning 0 when invalid. While
  `now <= brain+0xa7` it builds the creature tile-centre point and starts
  job `0xd` with `0x48e6b0(creature, 0xd, &point, 0, 0, 0)`, returning 1.
  Once `now > brain+0xa7` it rolls the LCG `% 100`. Chance is
  `byte [def+0x5e0]` at level 1, else
  `signed word [0x6cf048 + level * 2 + 0x237] * byte [def+0x5e0] / 100`,
  clamped to `0..0xfe`. A roll below chance calls
  `0x49eba0(trapThing, word [creature+4])`, clears `+0x43c` and
  `thing+0x114`, sets `DurationUntilAttemptingAnotherTrapDisarm` `+0x43e`
  to `now + 0x32`, posts `0xd9` with `0x483240(creature, 0xd9)` and
  returns 1.   Otherwise it clears `thing+0x114`, calls its vtable `+0x20`,
  clears `+0x43c` and calls `0x47bfc0(brain)`; if that returns 0 it
  posts 1 with `0x483240(creature, 1)`. Always returns 1. The port
  implements all three bodies on both actors with `Kind24Context` and
  `Kind24Effects`; the hero pass routes Rogue trap work through them.

**Kind 27 (`d9`, `da`, `106`).**

- `d9` (`0x4711c0`): copies the creature position and makes up to ten
  attempts, each rolling the LCG twice and offsetting x and y by
  `(roll % 5 - 2) << 12`. It accepts the candidate when level vtable
  `+0x200` and `0x449e70(map, &creaturePos, &candidate, 0, 1)` are both
  non-zero, then posts point message `0xda` flag `0x80`; the return is 1
  only when that post is accepted, 0 after ten failures. The port runs
  this on both actors through `run_random_point_d9_handler_at`: tile
  bounds stand in for vtable `+0x200`, `line_is_clear` for
  `0x449e70`, and the accepted point posts message 6 with outer `0xda`
  and flag `0x80`.
- `da` (`0x6172d0`): `xor eax,eax; ret`, the no-op false thunk.
- `106` (`0x471880`): rebuilds the creature position through
  `0x4cbc20`, `0x4cbad0`, `0x4cbb70` and `0x4cbbf0`, then resolves the
  tile through the map at `level+0x9da` (`+0xc` stride, `+0x14` cell
  table) and walks its thing chain through `word [thing+0xc]`. For a
  class-4 thing whose `word [+4]` resolves to a thing with dword
  `+0x108 == 0`, and when `0x4b58c0(ownerRecord, word [thing+0x28])` is
  non-zero, it calls `0x4873a0(creature, word [thing+4])`. Afterwards it
  calls `0x4ac0d0(creature, &point)` with the rebuilt point and then
  `0x4cbc50(creature+0x123)`: `0x10000` calls `0x486cf0` and returns 0,
  any other result returns 1. The port runs this as
  `run_kind27_106_handler_at` on both actors with
  `Kind27AttackContext`: the position rebuild and `0x4ac0d0` are
  no-ops over the tile position, the pass supplies the first live
  hostile non-hidden actor on the tile, and `kind2_progress_done`
  models the `0x4cbc50` completion test.

**Kind 29 (`f3`, `102`).**

- `f3` (`0x460d30`): resolves `PossessedCreatureFollowing` `+0x475`; a
  bad presence byte, non-live class (`+0x12 != 0`), owner mismatch with
  `creature+0x28`, or clear bit 7 (`0x80`, `Possessed`) in target `+0x3e5`
  clears `+0x475` and returns 0. If `+0x471 > now` it returns 1. It posts
  point message `0xf3` flag `0x80` at the target position `thing+0x1a`;
  failure sets `+0x471 = now + [0x6dd618]` and returns 1. Success measures
  squared x/y distance (`abs`, `square >>12`): below `0x5000` it calls
  `0x480ce0(creature, 0, 0)`, otherwise `0x480ce0(creature, 1, 0)`, and
  returns 1.
- `102` (`0x460b80`): the same target validation without the `Possessed`
  bit test; bad targets clear `+0x475` and return 0. If `+0x471 > now`
  it calls `0x46da70(brain)` and still returns 1. Otherwise it sets
  `brain+0xdf = 0x102`, sets `+0x471 = now + [0x6dd618]`, and returns 1
  when target and creature share tile coordinates (`>>12` equal).
  Otherwise it calls `0x4aa140(creature, &targetPos)`, returning 1 when
  that fails; on success it calls
  `0x4c70c0(creature+0x123, &targetPos, 0)` and returns 1 when non-zero,
  else 0. Both bodies run as `run_kind29_handler_at` on both actors
  with `Kind29Context`/`Kind29Effects`; the pass resolves the target
  from its actor snapshot (tile centre for `thing+0x1a`, and
  `flags_462` bit 7 for `Possessed`), `chase_point_is_walkable`
  models `0x4aa140`, the `0x4c70c0` commit updates `reach_flags` and
  `kind2_point`, and the `102` deadline tail runs `kind2_six_body`.

**Kind 30 (`f4`..`f6`).**

- `f4` (`0x47dc00`): when bit 9 (`ThrownByPossessed`, `0x200`) of
  `+0x3e5` is set, it toggles bit 0 of `+0xf2`, posts `0xf5` flag 0, and
  when that is accepted computes `{cos, -sin, 0x4000}` from
  `ThrownDirection` `+0x480` with sin table `0x6b61e8` and cos table
  `0x6b59e8` scaled by `0x20000`, calling `0x4a8ae0(creature, &vec)`.
  When bit 9 is clear it reads target word `[playerRecord+0x134]`: if
  non-zero it takes that thing, offsets its position `thing+0x1a` by
  `+0x800*cos` in x and `-0x800*sin` in y from facing `+0xf3`, adds
  `word [def+0x65c]` to z, calls `0x4ac0d0(creature, &point)` and clears
  bit 0 of `+0xf2`; if
  zero it clears bit 8 (`HeldByPossessed`, `0x100`) of `+0x3e5`, clears
  word `[playerRecord+0x136]`, toggles bit 0 of `+0xf2` and posts `0xf5`
  flag 0. Either path returns 1.
- `f5` (`0x47ddf0`): adds the low word of `WallHitFlipIt` `+0x486` to
  facing `+0xf3` and masks with `0x7ff`. It saves velocity `+0x103` and
  `OldForceVelocity` `+0x48a` (three dwords each). When the sign (`-1`,
  0 or 1) of x velocity differs from old x, or y differs from old y, it
  rolls `+0x486 = LCG % 2000 - 1000` and adds `brain+0x40` to
  `DamageFromWallHit` `+0x482`. It copies velocity into
  `OldForceVelocity`, resolves the tile and calls `0x44d110(tile, &pos)`
  for ground height:
  - when creature z equals ground height it calls level vtable `+0x388`
    with event `0x75`, owner, point, facing and player, then damages the
    creature through
    `0x4a98b0(creature, -(0x32 + DamageFromWallHit), owner, 0)`; if
    `brain+0x40 > 0` it posts `0xf6` flag 0;
  - otherwise it probes `0x44a0f0(map, creature, 0x4ac370, 0, &thing)`
    then `0x4ac450`; a miss returns 1, as does a hit thing whose id
    `word [thing+4]` equals player word `+0x134`. Otherwise it damages
    through `0x4a98b0(creature, -(saved >> 6), owner, 0)`, where
    `saved` is the creature vtable `+0x90` result from entry, adds
    `brain+0x40` to `+0x482`, computes the heading to the hit thing with
    `0x6500d4`, applies `{cos, -sin, 0}` scaled by `saved` through
    `0x4a8ae0(creature)`, rolls `+0x486 = LCG % 2000 - 1000`, and passes
    a copy of the saved velocity through `0x4a8ae0(hitThing, &copy)`.
  It always returns 1.
- `f6` (`0x47e1c0`): returns 1 when both dwords `creature+0x103` and
  `creature+0x107` are non-zero, else 0.

**Port status for kind 30.** `f4` and `f5` now run on both actors via
`run_kind_thrown_handler_at`, with `KindThrownContext` carrying the held
and wall-hit targets, definition z word, ground height, saved speed, wall
damage bonus and owner, and `KindThrownEffects` recording applied
vectors, damage amounts, level events, held placements, cleared held
state, wall-flip rolls and the `f6` post. `MessageBrain` carries the
thrown direction, wall flip, old force velocity, wall-hit damage
accumulator, held target id and scratch word; `f6` was already backed by
the shared handler. The world derives the context from the grid and
actor snapshots in both passes. The world context now derives saved
speed from the force-vector magnitude and probes the tile ahead along
the velocity direction before the current tile; the wall damage bonus
comes from the new `MessageBrain::wall_damage_bonus` (`brain+0x40`).
The port's turn helpers still stand in for the sin/cos tables, while
`def+0x65c` and the terrain ground height remain explicit stand-ins.

### Kinds 22, 23, 25, 26, 28 and 31: remaining handlers

These six kinds cover 35 message rows. "Active job" again means a job id
other than 0 and `0x15`, `def = [creature+0x36f]`, and `now` is
`0x50b3c0(level)`. `0x48e700` starts a job, `0x48e430` starts one through the
alternate entry, `0x4873f0` clears a job slot, `0x45d850` unlinks a target
from the attacker ring, and `0x45d5b0` is the rebel/panic test used below.
`0x503000(level, &effect)` emits an effect record; `0x471c10(brain, id, flag)`
posts a message and `0x46e650(brain, &point, id, flag)` posts a point message.
The LCG is the per-level generator at `level+0x15a0`: it stores
`seed = seed * 0x19660d + 0x3c6ef35f` and uses `ror(seed, 13)` for each draw.

**Kind 22 (`c4`..`c8`, `f8`, `f9`, `100`, `101`).**

- Shared target cleanup at the head of `c4`, `c5` and `c8`: when
  `word [creature+0x4f5]` names a live thing, the block nibble
  `[creature+0x51c] & 0xf` is below 2 or is 3, and the target's `+0x12` is
  zero, it calls `0x45d850(target, word [creature+4])`; it then clears
  `+0x4f5`, and if bit 2 of `+0x3e5` is set and `word [creature+0x3f8]` is
  non-zero calls `0x487400(creature)`.
- `c4` (`0x45dde0`): runs that cleanup. When `brain+0x18` (enter tick) equals
  `now`, it sets movement mode 1 (`0x480ce0(creature,1,0)`) and, unless the
  block low nibble is 3, sends manager event 6 through
  `0x4ba8e0(level+0x2de4, 6, word [creature+0x28], x, y, 1)` with the tile
  coordinates of `creature+0x1a`. It then calls `0x45e2f0(c4)` and returns
  its result. The port queues the event on `ScriptState::manager_events`
  through `Kind22Effects`.
- `c5` (`0x45e2f0`): the main `spFighting` body. It runs the cleanup, clears
  bit 7 (`0x80`) of `creature+0x231` and bit 0 of `creature+0x232`, saves
  `def`, and rejects with 0 a possessed creature (bit 7 of `+0x3e5`, logging
  `0x688d1c`) or a non-fighter (`+0x462` bit 0 clear and `+0x3e5` bit 2
  clear, logging `0x688cb4`). With no target it calls `0x45bea0`; a non-zero
  result returns 1, otherwise block nibble `0xf` delegates to `0x4602c0`.
  With a target it validates the target (including the invalid-tag log
  `0x688c80`); a failed target unlinks and returns 0. On a live target:
  - `0x45ff30 != 0` skips ahead. Otherwise, when `0x45e060` is non-zero,
    the enter tick differs from `now`, and `0x4604b0(brain)` succeeds, it
    clears bit 7 of `+0x231`, sets bit 0 of `+0x232` when the creature's
    side word `+0x28` is not `[0x6dd5d4]` (clears it when equal), and
    returns 1.
  - When the fear check `0x45df40` is non-zero, it releases any `+0x475`
    entry, scales `def+0x696` by row `0xf3` (`level 1` direct), and sets
    `byte [block+0x34]` from the capped quotient of `word [block+0x28]`
    into `[0x6dda39]`..`[0x6dda3a]` (zero delay logs `0x688c30` and stores
    0). It also zeroes `+0x34` when the target is absent, `def+0x67e` is
    zero, or the target's `+0x5b8` exceeds the creature's, then posts `0xc8`
    and returns 1.
  - The tail at `0x45e8f2` returns 1 while an active job runs. With no target
    it retries `0x45bea0` and otherwise returns the result of `0x4602c0`
    when the block nibble is `0xf`, else 0. With a target it sets bit 7 of
    `+0x231` and clears bit 0 of `+0x232`; when `def+0x67e == 4` and
    `+0x3e5` bit 2 is clear it cleans the target and re-acquires through
    `0x45bea0` (a failed re-acquisition logs `0x688bd8` and returns 0).
  - If `0x45dbb0(creature)` succeeds, the block nibble selects the attack:
    0/2 require `0x484d40(creature, highNibble, def)`, start job `0x10`
    (`0x48e700`), stamp `now` at `creature+0x41a+4*highNibble`, and for a
    class-0 target call `0x459d90(target, creatureId, 0)`; 3 does the same
    setup but clears `word [block+4]` and the low nibble instead of
    appending; 1/4 require `0x484ef0(creature, def)`, start job `0x11`,
    stamp `now` at `creature+0x426`, and append selector 1 for a class-0
    target. Start failures log `0x688b8c` (job `0x10`) or `0x688b50` (job
    `0x11`) and still return 1. Any nibble above 4 logs `0x688b18` and
    returns 0.
  - When `0x45dbb0` fails, it clears the two `+0x231`/`+0x232` bits, cleans
    and re-acquires a class-0 target, then calls
    `0x46eaf0(brain, targetThing, word [block], brain+0x10)`. A hit uses the
    vtable at `[0x74b100]+0x20` with event `0xd6` and the owner/def sound
    `word [def+0x6e3]`, storing the result at `creature+0x2e`, and returns
    1. Otherwise block nibble 0 or 2 requires line of sight
    `0x449e70(level+0x9da, creature+0x1a, target+0x1a, 0, 1)`, builds the
    unit direction with `0x650060`, probes up to four tiles with level
    vtable `+0x200`/`+0x1d4`, and posts the current message id as a point
    message through `0x46e650`, returning whether it was accepted.
- `c6` (`0x6172d0`) is the shared no-op returning 0. `c7` (`0x460b70`) sets
  movement mode 0 (`0x480ce0(creature,0,0)`) and returns 0. `f9` and `101`
  share `0x451bc0`, which treats `creature+0x3a8` as active only when it is
  non-zero and not `0x15` and returns that Boolean.
- `c8` (`0x45f5c0`): same cleanup and bit clear at entry. When the extra
  word `creature+0x525` is non-zero it stores `byte [creature+0x525]-1` in
  `block+0x34` and runs the chase body: after the target checks it calls
  `0x45df40`; if a target exists and either fear is set or `+0x475` is
  non-zero it proceeds to `0x459a30(creature,0)`, refreshes the target with
  `0x45ba00`, moves the id into `block+4` and appends the creature to the
  target ring with `0x459d10(target, creatureId, nibble)` (clearing
  `block+4` on a full ring), then compares the squared distance against
  `max(0x4000, ...) * 5 / 4`. Beyond it sets mode 1 and returns 1. Within it
  builds `{cos, -sin, 0}` from facing `+0xf3` scaled by `def+0x5bc`, calls
  `0x460080(creature, &vec)`, and on success sets mode 2 and calls
  `0x4a8b20(creature, &vec)`; on failure it posts `0xc4` when `0x45ff30` is
  set, else clears `block+0x34`, and returns 1.
- `c8`, continued: when no target is present or fear is clear it posts `0xc4`
  and returns 1 unless `+0x475` is non-zero. With `+0x525 == 0` it copies
  the creature point and calls `0x45fe30`; on success it compares the two
  `0x4ef960(owner, point, 0x5000)` ground scores and returns 0 when three
  quarters of one already exceeds the other, otherwise calls `0x470a90` with
  three halves of the surplus, unlinks the target, clears the two bits, sets
  bit 0 of `+0x232` and returns 1. If `0x45fe30` returns 0 it cleans the
  target and returns `0x4604b0(brain) != 0`.
- `f8` (`0x470e50`): walks the first owned-thing chain looking for a
  creature with state `[thing+0x25d] == 0xf9` more than 8 tiles away (which
  returns 0), using the first owned thing as the candidate. It takes the
  target thing from `word [brain+0xb1]`, requires the candidate's room/thing
  match (`word [candidate+0x3b8] == word [target+4]`, or definition
  `+0x2b5 == 6` with `+0x2b9 == target tag`), health above one quarter of
  the row-`0xe1`-scaled `def+0x692`, `creature+0x289 != 2`, and message kind
  not 3 or 7 (and not `0xfb` when state `+0x32c == 6`). It posts point
  `0xfb` at the scratch point `brain+0xa7`/`+0xab`/`+0xaf` (flag `0x80`
  when `creature+0x36e` is the global Imp type `[0x694de4]`, else 0), sets
  the candidate to mode 1 at speed `word [def+0x5b8]`, zeroes `+0x32c`,
  subtracts the
  row-`0x105`-scaled `def+0x698` from the point's countdown word and repeats
  the scan until negative. It then plays audio event `0x2fa` on the creature
  position, posts message 1 and then `0xf9` flag 0, starts job `0x4f` when
  `def+0x686` bit 0 is set, and returns 1.
- `100` (`0x460410`): requires `creature+0xa7` to resolve to a class-6 thing
  (else zeroes that word and returns 0). It calls `0x4a96b0` on the target
  point; an occupied result returns 1. Otherwise it posts `0x101` flag 0 and
  on acceptance starts action 55 (job `0x37`) through `0x48e760` at
  `creature+0x1a`, returning 1 (failure returns 0).

**Kind 23 (`d5`..`d7`).**

- `d5` (`0x459190`): returns 1 while an active job runs. Otherwise it posts
  `0xd6`; on acceptance it takes facing `+0xf3`, computes definition
  `+0x4` step length through `0x48c3c0(def, 3)`, builds the sin/cos offset
  from tables `0x6b59e8` and `0x6b61e8`, adds it to the creature position,
  compares the destination tile byte with the current tile byte, and when
  the new tile is valid (`level vtable +0x1d4`, level byte at `+0xa` not
  marked by `0x6cd1a0[...]+0x17b` bit 0) and the bytes differ, stores the
  point via `0x4ac0d0` into `creature+0xf5`. It sets `brain+0xab = now +
  10` and returns 1; a rejected `0xd6` returns 0.
- `d6` (`0x459330`): clears bit 15 (`0x8000`) of `+0x3e5`, snapshots the
  creature point, and looks up the current tile/room (`0x44e4c0`). While
  `brain+0xab >= now` it takes the damage tail: it calls vtable `+0x94` and,
  when that answers 0, calls
  `0x4a98b0(creature, -1, word [creature+0x36], 1)`. Once `now` passes
  `brain+0xab`, `brain+0xa7` selects a state:
  - state 1 lowers local z by `0x200` (floor 0), sets state 2, and on an
    occupied tile in room kind `0x10` that passes `0x44cc60` and
    `0x4dd5b0` snaps x/y low bits to `0x400`/`0x400`, sets facing and
    `+0x101` to `0x300`, writes `creature+0xf5`, and sends level event
    `0x149`; it then calls `0x4ac0e0` and returns 1;
  - state 2 raises z by `0x200` with ceiling `0x1000`, clears state to 0,
    calls `0x4ac0e0`, and returns 1;
  - state 0 with no active job, an occupied tile in room kind `0x10`
    passing `0x44cc60`, sets state 1 and sends event `0x149`; every other
    state-0 path takes the damage tail. Always returns 1.
- `d7` (`0x47c320`): returns 1 while `word [creature+0x446]`
  (`FreezeTimer`) is non-zero; at zero it posts message 1 flag 0 and returns
  0.

**Kind 25 (`bb`..`bd`).**

- All three check owner record `[creature+0x2a]` byte `+0x76` bit 2. When
  clear they clear bit 20 (`0x100000`) of `+0x3e5` and return 0.
- `bb` (`0x457850`): builds the owner's tile centre
  (`owner+0x13a`/`+0x13c`, each `<<12 +0x800`) and posts point `0xbc` flag 0.
  Accepted returns 1. Rejected sends manager event `0x4d` via
  `0x4ba8e0(level+0x2de4, 0x4d, word [creature+0x28], 0, 0, 1)`, clears
  bit 20 of `+0x3e5`, and returns 0.
- `bc` (`0x457950`): if the creature's tile differs from the owner tile
  `+0x13a`/`+0x13c` it posts `0xbb` flag 0; whether or not that was
  accepted it then posts `0xbd` flag 0 and returns 1.
- `bd` (`0x4579e0`): uses the owner tile as the centre and tries up to four
  offsets in order from the four-entry, 8-byte table at `0x6b0dd0`, starting
  at the first LCG value `& 3`. It skips an offset when its largest axis is
  above
  2 or when level vtable `+0x208` says the tile is blocked. Each candidate
  draws `% 9` from the signed offset pairs at `0x689480` (`two words per
  entry`), ORs the signed x/y offsets into the low 12 bits of the tile
  centre, and posts point `0xbd` flag 0 via `0x46e650`. The first accepted
  point returns 1; after four misses it clears bit 20 of `+0x3e5` and
  returns 0.

**Kind 26 (`fa`, `fb`).**

- `fa` (`0x6172d0`) returns 0. `fb` (`0x471190`) increments
  `brain+0x7e`; while the new value is at most `0x1e` it returns 1. On the
  31st call it sets movement mode 0 and returns 0.

**Kind 28 (`e1`..`ef`).**

- `e1` (`0x46f680`): first writes `brain+0xa7 = 1`. Owner record
  `[creature+0x2a]` dword `+0x76` bit 11 skips the early think/motion
  branch below (the later two-period effect still runs). On think 1 it
  cancels an active job other than `0x15`, sends level event `0x7a`, sets
  `byte [creature+0x8f] = 0xff`, and
  sets bit 0 of dword `+0x9f`. At one period it sends event `0x1e` with facing
  `+0xf3`; later it decays `+0x8f` by `0x40` toward 0. At two periods it
  emits effect type `0x66`/secondary `0x73` at the owner point `+0xb35` with
  owner tag `word [owner+4]`, clears bit 0 of `creature+0xf2`, and posts
  `0xe2` flag 0. Returns 1.
- `e2` (`0x46f810`): gets the record from `level+4` object `+0x10` via its
  vtable `+0xc0`; when `[record+0xda8] == 0x12` it decrements `brain+0x1c`
  and returns 1. Otherwise from think 4 it emits effect type 4 at the owner
  point `+0xb29`/`+0xb2d` with owner tag, posts `0xe3` flag 0, and returns 1.
- `e3` (`0x46f8e0`): same record test through `[record+0xdfa]`; non-zero
  decrements the think count. On think 1 it clears bit 17 (`0x20000`) of
  `+0x3e9`, refreshes the owner point via `0x4ac0d0`, sends level event
  `0x7e`, plays event `0x32d`, emits effects `0x64`/`0x73` and `0x11`,
  starts job `0x3b`, toggles bit 0 of `+0xf2`, sets bit 0 of `+0x9f`, and
  clears `byte [creature+0x8f]`. On later thinks it ramps `+0x8f` by `0x10`
  to `0xff`; on any later think with no active job it sets `creature+0x8f`
  to `0xff`, clears `creature+0x9f` bit 0 and posts `0xe4`. Returns 1.
- `e4` (`0x46fae0`): on think 1 starts job `0x2e` and plays event `0x12c`;
  otherwise, if no active job runs, posts `0xe5` flag 0. Always returns 1.
- `e5` (`0x46fb60`): requires owner word `+0xb3d` to resolve to a class-2
  thing, else returns 0. It copies that thing's point, checks `0x4aa140`,
  then `0x4c70c0(creature+0x123, &point, 0x26, creature)`. On success it
  posts `0xe7` flag 0, stores `brain+0xdf = 0xe6`, and copies the point into
  `brain+0xe3`/`+0xe7`. Always returns 1 once the class check passes.
- `e6` (`0x46fc20`): on think 1 it sets facing `+0xf3 = 0x400`, emits
  effects `0x11`, `0x65`/`0x73`, and `0x84`, starts job `0x2f`, sets bit 3
  of `creature+0xf0`, calls vtable `+0x20` on the thing named by owner word
  `+0xb3d`, zeroes `brain+0xab`, and plays event `0x32e`. Later, while
  `brain+0xab == 0`, it decrements the think count and, after
  `[creature+0x3a4] + 13 * period`, calls through the `[level+4]+0x10`
  object's vtable `+0xfc` with `0x1f40`, the creature and two locals; success
  sets bit 17 of `+0x3e9`, sends level event `0x102`, and sets
  `brain+0xab = 1`. When `brain+0x72 == 0` it calls the `[level+4]+0xc`
  object's vtable `+0x40` and sets `brain+0x72 = 1`. Returns
  1.
- `e7` (`0x470770`): scans the 3x3 tiles around the creature. For each tile
  it calls `0x44c1c0(tile, 3)` and, when the object exists and byte `+0x10b`
  has `0x20` clear, invokes its vtable `+0x20`; it then checks class 4: if
  its `+0x108` is zero it compares owner word `+0x28` and, on a match with
  non-zero `+0x110`, calls `0x49d6a0(0)`, otherwise `0x49dc70()`. It finishes
  the per-tile class-0 lookup, calls `0x46da70(brain)`, resolves the tile
  under the creature, calls `0x44d680` on it, and returns the `0x46da70`
  result.
- `e8` (`0x46fe70`): clears bit 17 of `+0x3e9`. On think 1 it sends level
  event `0x7e`; on think 1 through 11 it returns 1. On think 1 or 12 and
  above it plays event `0x32d` and posts `0xe9` flag 0, returning 1.
- `e9` (`0x46ff10`): on think 1 it toggles bit 0 of `+0xf2`, clears
  `byte [creature+0x8f]`, and sets bit 0 of dword `+0x9f`. It then raises
  `+0x8f` by `0x20` clamped to `0xff`; when already `0xff` it clears bit 0
  of `+0x9f` and posts `0xea` flag 0. Always returns 1.
- `ea` (`0x46ff80`): on think 1 starts job `0x2e` through `0x48e430` and
  plays event `0x12c`, returning 1. Otherwise, with no active job, it calls
  `0x486040(1)` then `0x4860d0(1)` and posts `0xeb` flag 0. Returns 1.
- `eb` (`0x470020`): calls `0x486040(1)` and `0x4860d0(1)`, then, with no
  active job, draws LCG `% 3`. Remainder 0 posts `0xec`; otherwise it calls
  `0x45d5b0(creature, 1)` and if that answers 0 posts `0xef` flag 0. Returns
  1. `0x45d5b0` first checks definition bit `0x4000` (`0x686`). It walks
  enemies' owned creatures, skips the actor, requires candidate `+0x3e9`
  bit `0x40` and a clear `0x4c6fc0(..., 2)` path, and keeps the smallest
  fixed-point squared distance before calling `0x4873a0`. Its fallback
  walks enemy Dungeon Heart rooms (`byte +0x18 == 5`, `+0x97` bit 0
  clear) and their objects for an Arch Pillar (`byte +0x12b == 0x5e`),
  scored by tile `x^2 + 2*y^2`, and also calls `0x4873a0` on the nearest.
  The port implements both loops with its free-ring and reachability
  stand-ins; the fallback target is carried as `CombatTarget::Object`,
  and Dungeon Heart rooms generate the same three Arch Pillars.
- `ec` (`0x4700d0`): resolves the current tile and draws the LCG. When its
  low bit is set it searches `0x44c390(tile, 9, 4, &thing)`; a hit posts point
  `0xed` at `thing+0x1a` via `0x46e650`. Accepted: if
  `byte [thing+0x12b] == 9` it sets `[thing+0x151] = 1` and calls
  `0x495fd0(thing, 8)`, otherwise it sets `[thing+0x14d] = 1` and calls the
  same helper; either returns 1. On a miss or rejected `0xed` post it rolls
  a count `LCG & 3 + 4` (4..7), repeats
  `0x47b3b0(creature, &point, count)` until a point is
  accepted or the count expires, then draws `% 9` from the signed offset
  table at `0x689480` and replaces the low 12 bits of x and y. It posts
  point `0xeb` flag 0; rejected posts `0xeb` flag 0 via `0x471c10`. Returns 1.
- `ed` (`0x470290`): resolves the current tile. On think 1 it calls
  `0x44c330(tile, 9, &thing)`: failure posts `0xeb` and returns 1; success
  plays event `0x323` at `thing+0x1a` and event `0x111` with the thing
  definition `+0x10e`, storing the audio result at `thing+0x2e`, and returns
  1. On later thinks, with no active job, a class-9 hit at the current tile
  first sends level event `word [[thing+0x12c]+0x115]` with its point/facing
  when non-zero, then rolls `LCG % 3`; remainder 0 starts job `0x2d` on the
  creature at that thing's id. With no tile hit, the same roll posts `0xeb`
  on 0 and `0xec` otherwise. Returns 1.
- `ee` (`0x475660`): trivial think returning 1. `ef` (`0x470480`): on think
  1 it cancels an active job unless it is `0x2f`; unless an active job `0x2f`
  is already present it starts job `0x2e` and plays event `0x12c`. It sends
  level event `0x7a` and sets bit 0 of `+0x9f` on every call. From
  `6 * period` onward it decays `byte [creature+0x8f]` by `0x20`; reaching
  0 calls the creature vtable `+0x20` (remove from map) and clears bit 5
  (`0x20`) of `+0x3e5`. Returns 1.

**Port status for kind 28.** The port now runs `e5`, `e6`, `e7`, `ec`
and `ed` on both actors through `run_kind28_handler_at`. Context is
supplied by `Kind28Context`: owner object point `+0xb3d` (the headless
port has no writer, so passes pass `None`), the species-9 tile object
from room objects of kind 9, the class-3 trap/door tiles and the class-4
actor snapshot. `Kind28Effects` carries owner-object destruction,
class-3 removals, class-4 speech clears, the `+0x151`/`+0x14d` object
flags and `0x495fd0` use. The passes apply removals and speech clears
after the loop. `e7`'s `0x49dc70()` callee is unknown and only counted;
`0x44d680` marks the actor tile through `mark_map_update`. `ec`'s
`0x689480` offset table uses the same three-by-three `0x2aa` grid as
kind-25 `bd`; `e6` waits `13 * 4 * TICKS_PER_ENGINE_TURN` ticks.

**Kind 31 (`8b`..`8d`).**

- `8b` (`0x4506a0`): resolves the current tile and reads radius 4 or 8
  from `0x44cc60(tile)`. It walks the tile's head thing chain (`word [tile]`,
  next `thing+0xc`) to see whether a class-0 thing other than the creature
  shares the tile. It reads the target thing `word [creature+0x3b8]` and, if
  another class-0 creature is present (or only when an LCG `% 100` draw is
  at most `0x23` otherwise), asks `0x4da230(target, creaturePos, &point,
  radius, 1, 1)` for a point; failure falls back to the creature position.
  It then adds two LCG low-12-bit jitters `% 0x555 + 0x555` to x and y and
  posts point `0x8c` flag `0x80`. Accepted returns 1; rejected posts message
  1 flag 0 and returns `0x4500b0(creature) != 0`.
- `8c` (`0x4508a0`): first walks the tile's head thing chain and, on the
  first class-0 thing other than the creature, posts `0x8b`; accepted returns
  1.
  Otherwise it takes the thing `word [creature+0x3b8]`, builds its tile
  centre from words `+0x27`/`+0x29`, and requires `0x4a96b0` to report an
  empty result. It then gets jobs 8 and `0x14` from the definition through
  `0x48c5d0` and proceeds when either job's byte `+0xb` bit 0 is set. A
  `% 100` LCG draw selects job `0x45` when the remainder exceeds 30,
  otherwise `0x46` with a second LCG drawing argument 1 or 2. It calls
  `0x48e760` to start the job, then posts `0x8d` flag 0 and returns 1 (even
  when the job start fails).
- `8d` (`0x450a30`): on think 1, or when the creature position still equals
  the cached `brain+0xac`/`+0xb0`, it refreshes that cache and checks the
  active job. When the position changed, it posts `0x8b`; on acceptance it
  cancels an active job with `0x48ea30` and returns 1. After refreshing the
  cache, an active job returns 1; otherwise it resolves the current tile.
  On an occupied tile it asks `0x44e4c0(tile)`/`0x4cdc60(room, &local)`; when
  that returns a non-zero local it posts `0x8b` and returns its acceptance.
  Otherwise it compares `now - [room+0x53]` with `4 * [0x6dd618]`: above
  that threshold it returns 0, otherwise it posts `0x8b` and returns the
  post result.

### Kinds 4 and 5: research and workshop handlers

These twelve rows drive Library research (`0x35`..`0x3b`) and Workshop
manufacturing (`0x3f`..`0x43`). `brain+0x1c` is the think count,
`brain+0xa9`/`+0xad` caches a target point, `brain+0xb1`/`+0xb5` the previous
creature position, and `brain+0xb9` records which manufacturing branch ran.
Shared helpers are `0x44c330(tile,species,&thing)` (finds a class-2 thing of
that species on the tile), `0x4a96b0(creature,&angle,&point)` (turns toward a
point and returns a pointer to its still-turning word),
`0x44cd80(tile,&dir)` (finds a free neighbouring direction),
`0x4d7030`/`0x4ea820(room,creature,&thing,&point)` (finds a Library or
Workshop target and a fallback point), `0x4dd780(room,creature)` (room
member check), `0x4bcb60(owner,6,defByte,&pos,creature,&room)` (asks for
another Library room of at least capacity byte `def+0x672`),
`0x4d9e80(room,&point,1,0)` (picks a free room point), and
`0x4941d0(0x2e,x,y)` (marks class-2 species `0x2e` things on that tile).

- `35` (`0x454d60`): on think count 1 calls `0x486cf0`. If our owner's dword
  `+0x213` is zero, think 1 starts job `0x2b` through `0x48e430` and it
  returns whether a job other than `0x15` is active. Otherwise it requires
  `0x44c500(tile, 6, word [creature+0x28], 0)` (Library) and returns 1 when
  that fails. It calls `0x4d7030` on the current room. When a target is
  returned, it copies the target's point and resolves its tile: if
  `0x44cd80` finds a direction it takes the tile centre plus the stride
  table `0x6b0dd0`/`+0x6b0dd4` (entry stride 8) divided by four; otherwise it
  offsets the target by the radius from definition words `+0xf8`/`+0x63a`
  along the creature facing `+0xf3` with the sin/cos tables
  `0x6b59e8`/`0x6b61e8` (adding a half-turn when `thing+0x149 == 2` and an
  LCG bit is set). It posts point `0x36` flag `0x80`; acceptance stores the
  target's own position at `brain+0xa9`/`+0xad`. With no `0x4d7030` target
  it posts the returned fallback point as `0x36` flag `0x80` and caches that
  point on acceptance. Returns 1 either way.
- `36` (`0x4550a0`): resolves the tile at the cached point and searches
  species `0x40`, then `0x3a`. On a miss it posts `0x35` flag 0: rejection
  returns 0, while acceptance skips the turn check and falls into the job
  roll below. On a hit it turns with `0x4a96b0` and returns 1 while still
  turning. When `0x44cc60(tile)` is non-zero or `0x44cd80(tile,&dir)`
  succeeds, it draws `LCG % 7 + 7` (7..13), starts job `0x1d` with that
  argument through `0x48e700`, and posts `0x38` on a successful start; if
  both helpers fail it draws `LCG % 3 + 3` (3..5), starts the same job and
  posts `0x39` on success. Returns 1.
- `37` and `3a` (`0x6172d0`): shared no-op returning 0.
- `38` (`0x455410`): turns toward the cached point with `0x4a96b0` (ignoring
  its result), resolves that point's tile, and marks a class-2 species `0x3a`
  thing: when `0x495ff0(thing)` is zero it sets bit `0x20` of `thing+0x145`
  and calls `0x495fd0(thing, 0x1a)`. If no `0x3a` thing exists it sets that
  bit on a species `0x40` thing instead. After think 1, an active job is
  cancelled with `0x48ea30` when the creature has moved from cached
  `brain+0xb1`/`+0xb5`; the cache is then refreshed, and a still-active job
  returns 1. Otherwise it takes the current room through word
  `creature+0x3b8`. If `0x4dd780(room, creature)` is zero it posts `0x35`
  flag 0 and returns acceptance. If that check is non-zero, a non-zero
  `0x4bcb60` result naming a room other than the current one returns 0; else
  it posts `0x35` flag 0 and returns acceptance.
- `39` (`0x455200`): shares the turn, marking and position-cache code of
  `38`. If an active job remains after the cache refresh, it calls
  `0x4d7030`; on a hit it posts `0x35` flag 0, cancels the active job when
  that post is accepted, and returns 1. With no active job it uses the same
  `0x4dd780`/`0x4bcb60` test as `38`: another Library room returns 0, while
  the other outcomes post `0x35` flag 0 and return acceptance.
- `3b` (`0x455700`): calls `0x473b80(brain)`; a non-zero result returns 1.
  Otherwise it asks the current room for a free point with
  `0x4d9e80(room,&point,1,0)` and posts that returned point as `0x35` flag
  `0x80`, returning 1.
- `3f` (`0x452b90`): on think count 1 calls `0x486cf0`. If owner byte
  `[owner+0xa1c]` is zero, think 1 starts job `0x2b` and it returns whether
  a job other than `0x15` is active. Otherwise it requires
  `0x44c500(tile, 0xa, word [creature+0x28], 0)` (Workshop) and returns 1
  when that fails. It calls `0x4ea820` on the current room. When that
  returns non-zero it sets `brain+0xb9 = 1`, offsets the target point by the
  same definition radii and sin/cos tables (using an angle from `0x44cd80`
  when available, otherwise an LCG angle), posts point `0x40` flag `0x80`,
  and on acceptance caches the target's own position, returning 1. When it
  returns zero it sets `brain+0xb9 = 2`, posts the returned fallback point
  as `0x40` flag `0x80`, caches the returned object's position on
  acceptance, and returns 1.
- `40` (`0x452ee0`): resolves the tile at the cached point and searches
  species `0x2e`, `0xf`, then `0x10`. On a miss it posts `0x3f` flag 0 and
  returns that post's result (0 when rejected). On a hit it turns with
  `0x4a96b0` and returns 1 while still turning; otherwise it draws
  `LCG % 7 + 6` (6..12), starts job `0x20` with that argument through
  `0x48e700`, posts `0x41` flag 0 on a successful start, and returns 1.
- `41` (`0x453320`): resolves the cached point and searches the same three
  species. On a hit it switches on `thing+0x12b`: species `0x2e` sets bit
  `0x20` of `thing+0x145` and calls `0x495fd0(thing,0x1a)` when
  `0x495ff0` is zero; species `0xf` runs every `4 * [0x6dd618]` thinks,
  resolves the current tile, searches species `0xf` there, and plays its
  definition word `+0x117` through level vtable `+0x388` at its point;
  species `0x10` also runs every `4 * [0x6dd618]` thinks, calls the
  `[level+4]+0x10` manager's vtable `+0xfc` with `0x2712`, the object and
  two points, and on success computes a facing with `0x6500d4` before
  playing `+0x117` through level vtable `+0x388`. After the shared
  move-cancel and cache-refresh block, an active job marks species `0x2e`
  on the cached point with `0x4941d0(0x2e, brain+0xa9, brain+0xad)` and
  returns 1; otherwise it posts `0x3f` flag 0 and returns acceptance.
- `42` (`0x452fe0`): the same skeleton as `41` and the same three species
  actions, except both sound branches run every `[0x6dd618]` thinks rather
  than four periods. After the move/cache block, an active job calls
  `0x4ea820` and, on a hit, posts `0x3f` flag 0, cancels the job when
  accepted, and returns 1. With no active job it posts `0x3f` flag 0 and
  returns acceptance.
-   `43` (`0x454830`): tail-jumps to `0x46d8a0`, the same handler already
  written out as kind 7's `4d` message.

**Port status for kinds 4 and 5.** `35`, `36`, `38`, `39`, `3b`, `3f`,
`40`, `41` and `42` now run from both actor passes through
`run_kind_room_handler_at`, with `KindRoomContext` carrying the owner-idle
flags, room tile/member tests, target and fallback points, free direction,
gate and free room point, and `KindRoomEffects` carrying object marking,
`0x495fd0` uses, sound stand-ins and manager calls. The world derives the
context from the grid and all owners' room objects; the target search picks
the nearest Library species `0x40`/`0x3a` or Workshop species
`0x2e`/`0xf`/`0x10`, and the fallback is the first other free room tile.
The shared `0x46d8a0` handler for `43` also backs kind 7's `4d` and kind
14's `78`: `run_kind4d_handler_at` uses `Kind4dContext` for the definition
bits, room kind and class-4 conflict flag. `37`/`3a` remain the recovered
no-op. `0x486cf0` now clears reach bits 17/18 and the path target
through `kind_cancel_path_motion`. The `0x495ff0` state word is
persisted on `World::room_object_use` keyed by species and tile, so
handlers `38`, `39`, `41` and `42` mark and call `0x495fd0` only while
the object's `+0x139` word is zero; the `+0x117` object cue table is not
in the port, so sound effects record the species and tile instead of a
cue id.

### Kinds 6, 8, 9 and 10: recovery tick handlers

These kinds are the periodic health-repair states. They share the tile and
room tests `0x44c500(tile, kind, species, slot)`, `0x44e4c0`/`0x44e4a0`
(room object), the turning helper `0x4a96b0(creature, &angle, &point)`,
`0x4a97e0` (facing offset), `0x4a98b0` (health award), the repair candidates
`0x4d50c0`/`0x4d5340`/`0x4d5570`/`0x4d55f0`, point posts `0x46e650` and
`0x46e840`, `0x471c10(brain, msg, flag)` and the job helpers `0x47f410`,
`0x480d50`, `0x48c5d0`, `0x48e430`, `0x48e6b0` and `0x48ea90`. LCG jitter
plus the sin/cos tables `0x6b59e8`/`0x6b61e8` supply the offset points.

- Kind 6 (`0x4f`..`0x51`), enter `0x475660`, think `0x475980`:
  - `4f` (`0x451f20`): requires `0x44c500(tile, 2, species, 1)`, the room
    from `0x44e4c0` and a non-zero word at `[owner+0x36f]+0x5d6`.
    `0x4d50c0(room, creature)` non-zero posts `0x51` flag 0 and returns 1.
    Otherwise a successful `0x4d5340(room, creature, &point)` optionally
    calls `0x493d80` on the class-2 thing at `creature+0x3b6` when it shares
    room `+0x137`, builds an LCG-angle sin/cos offset point and posts point
    `0x50` flag `0xe8` via `0x46e650`. Failure queues owner message `0x25`
    through `0x4ba8e0(level+0x2de4, ...)`, calls `0x471c10(brain, 1, 0)` and
    returns 0.
  - `50` (`0x4520e0`): think 1 calls `0x486cf0`; turns toward the current
    tile centre with `0x4a96b0` and returns 1 while still turning. Requires
    `0x44c500(tile, 2, species, 0)`, then both `0x4d5570(room, tile,
    creature)` and `0x4d55f0(room, creature)`. When both hold it calls
    `0x47f410(brain+0x20, 2)`, `0x480d50(creature)`, posts `0x51` flag 0
    and returns 1. Otherwise a successful `0x4d5340` posts point `0x50`
    flag `0xe8`; failing that it returns `0x451dd0(brain)`.
  - `51` (`0x452240`): requires the class-2 thing at `creature+0x3b6` and a
    zero result from level vtable `+0x278(thing)`. It builds a
    facing-offset point from the thing position, calls `0x48ea90` when
    another job other than `0x15` is active, posts point `0x52` flag `0xe8`
    through `0x46e650` and returns the acceptance.
- Kind 8 (`0x5b`..`0x5f`), trivial think, recovery tick:
  - `5b` (`0x451470`): calls `0x4d3b80(creature+0x1a, &point,
    [creature+0x2a])`; on a hit it posts point `0x5c` flag `0x80` through
    `0x46e840`.
  - `5c` (`0x4514c0`): think 1 calls `0x486cf0`. Requires `0x44c500(tile,
    4, species, 0)` and `0x4d3ac0(room)`. Scans the room grid (`+0x2d`/
    `+0x2e`) via `0x44c330(tile, 9, &thing)` for the nearest target, takes
    its angle with `0x6500d4` and posts point `0x5d` flag `0xe8` through
    `0x46e650`. On acceptance it writes the chosen thing at `+0x151`
    (species 9) or `+0x14d`, calls `0x495fd0(thing, 8)`, zeroes
    `brain+0xab`, stores the thing id at `brain+0xaf`, sets its velocity
    `+0x48`/`+0x4c` to `0x1000` and `+0x58`/`+0x5c` to 0. With no target it
    posts `0x5b` flag 0 through `0x471c10`.
  - `5d` (`0x451740`): requires the class-2 thing named by `brain+0xaf`,
    turns with `0x4a96b0` and returns 1 while turning. Within distance²
    `0x1000` it clears `brain+0xaf`, plays sound `0x111` from definition
    `+0x10e` through `[0x74b100]` vtable `+0x20`, calls
    `0x47f410(brain+0x20, 1)`, heals through `0x4a98b0` scaled by `+0x692`
    minus `creature+0x40` and clamped by `+0x694`, clears bit 0 of
    `thing+0x145`, sets `brain+0xab = (0x4729d0(brain, 1) > 0)`, stores
    `0x50b3c0` at `brain+0x48`, calls `0x48c5d0(owner, 0xd)` and
    `0x48e6b0(creature, 0x1a, ...)`, then posts `0x5e` flag 0 via
    `0x471c10`. An invalid thing posts `0x5c` flag 0 and returns 1.
  - `5e` (`0x4516f0`): returns 1 when another job other than `0x15` is
    active; otherwise it posts `0x5c` flag 0 through `0x471c10` when
    `brain+0xab` is non-zero and returns 0.
  - `5f` (`0x451bc0`): returns whether a job is active other than `0x15`.
- Kind 9 (`0x52`..`0x54`), think `0x475980`, leave `0x4758d0`:
  - `52` (`0x452350`): targets the thing at `creature+0x3b6`, takes the
    angle from `0x6500d4` and turns via `0x4a97e0`, returning 1 while
    turning. When distance² is at least `0x1000` it posts `0x51` and retries;
    otherwise, when the thing species is not `0x17`, it calls
    `0x4ac0d0(thingPos)`, copies the thing facing to `brain+0xf3` and posts
    `0x53`. A refusal posts message 1 and then `0x53` again.
  - `53` (`0x4524a0`): checks the class-2 thing at `creature+0x3b6` and level
    vtable `+0x278`, clears the `brain+0x103` velocity and stores `0x50b3c0`
    at `brain+0x54`. Think 1 sets `brain+0xa7 = 0x30`, calls
    `0x47f410(brain+0x20, 2)` and `0x48c5d0(creature+0x36f, 0xc)`. The
    species `0x17` branch runs `0x4528f0`/`0x4aa350` and a room object count
    check. It toggles bit 0 of creature `+0x44`/`+0xae` and thing `+0xf2`,
    starts job `0x18` through `0x48e430`, plays audio `0xce`, compares the
    elapsed timer against scaled `+0x692` with sound level `+0x188`/`+0x425`
    and posts `0x54` in the species `0x17` path.
  - `54` (`0x452900`): requires the class-2 thing. Think 1 runs `0x40be20`,
    `0x4528f0` and `0x4aa350` on thing `+0x12c`/`+0xa2`, toggling bit 0 of
    `thing+0xf2` and clearing bit 0 of creature `+0x44`/`+0xae`. It tests
    `thing+0xf0 & 6`, toggles the creature and other flags, cancels the
    active job, calls `0x48c5d0(owner, 1)` and `0x4aa350(..., 0x1000)`, and
    posts point `0x57` flag 0 at the facing offset through `0x471c10`.
- Kind 10 (`0x55`), think `0x4759b0` (which also drains
  `0x47f630(creature+0x26d, 5)`):
  - `55` (`0x47d970`): think 1 draws the LCG countdown `brain+0xa7 =
    (rand & 3 + 5) * byte [0x6dd618]` and clears `brain+0xa9`. With no
    active job, and either think 1 or countdown divisible by the four-period
    test, it starts job `0x19` and plays sound `0xde`. Every two periods it
    picks a random angle `(LCG & 0x1ff) + facing` into `0xa9`; when the
    `0x4a97e0` test fails it clears `0xa9`. At countdown 0 it cancels the
    job. When the `creature+0x3b6` thing is set it posts a random-angle
    sin/cos offset point as `55` flag `0xe0` via `0x46e650`, otherwise it
    decrements the countdown.

**Port status for kinds 6, 8, 9 and 10.** `run_kind_recovery_handler_at`
now runs `4f`..`55` and `5b`..`5f` on both actors. `KindRecoveryContext`
carries the tile/room gates, owner word `+0x5d6`, repair tests
(`0x4d50c0`/`0x4d5340`/`0x4d5570`/`0x4d55f0`), the class-2 target and
species-9 scan result, distance and angle tests, heal scale/cap, timer
values and thing flags; `KindRecoveryEffects` records owner messages,
sounds, heals, manager/service calls, `0x495fd0` uses, target velocities,
cleared thing bits and room counts. The world builds the context from the
grid and owned room objects in both passes. `0x486cf0` clears reach bits
17/18 and the path target through `kind_cancel_path_motion`,
`0x4729d0` is represented by `decision_positive`, the species-17
room count uses the same owned-room object set, and sin/cos offsets use
the port's turn helpers rather than the binary tables.

### Kinds 11 to 17: room-job and effect handlers

These are the remaining room-member states: room member (`0x61`, `0x62`,
`0x64`), rest (`0x65`..`0x6a`), training (`0x6c`..`0x70`), imprisoned
(`0x72`..`0x79`), tortured (`0x7f`..`0x82`), combat pit (`0x86`..`0x89`) and
casino (`0x8e`..`0x96`). Each handler is named below with its address.

- Kind 11 (`0x61`, `0x62`, `0x64`; enter `0x4756d0`, leave `0x4765d0`, no
  think):
  - `61` (`0x461b40`): searches a room-kind-9 grid using level vtable
    `+0x1d0`/`+0x1cc`/`+0x1fc` and helper `0x461da0`, with offset tables
    `0x688dec`/`0x688df0`; sets the random timer `brain+0xb1 = now + LCG %
    byte [0x6dd9a9] + 0x4b` and posts point `0x62` flag `0x80`.
  - `62` (`0x461ef0`): sets bits on `creature+0x3e5` (`and 0xFEBFFFFF`,
    `or 0x2800000`), tests the timer `brain+0xb1`, and jumps on
    `brain+0xab` 0..7 through table `0x688de8`/`0x688dec`; posts point `0x62`
    or sound `0xdd` followed by `0x63`.
  - `64` (`0x4624a0`): uses the thing at `creature+0x3b8` with
    `0x4d9e80(thing, &point, 1, 0, 0x62)`, sets a random timer `+0x32` and
    posts point `0x62` flag `0x80`.
- Kind 12 (`0x65`..`0x6a`; tick `0x476600`):
  - `65` (`0x453810`): requires tile kind `0xd` via `0x44c570`; calls
    `0x44d110`, room `0x44e4c0`, `0x4e63f0(room, 1,
  TypeId byte [creature+0x36e])`,
    plays sound `0xe2`, clears bit 5 of `+0x3e5`, calls creature vtable
    `+0x20`, and scans the `level+0x2e00` array (count `[level+0x639b]`,
    stride `0x1f`) through `0x4e6440`/`0x4e64d0`; otherwise queues `0x41`
    via `0x4ba8e0`.
  - `66` (`0x453970`): posts `0x65`.
  - `67` (`0x453980`): route/turn helper `0x44cc60`/`0x4da230`; posts point
    `0x68` or `0x65` via `0x46e650`/`0x46e840`.
  - `68` (`0x453bf0`): scans tile-chain slots 0 and 2 posting `0x67`; turns
    toward the room thing point `+0x27`; takes permission
    `0x48c5d0(owner, 0x17)`; starts job `0x1b` with a random 2..3 through
    `0x48e760`; plays sound `0xd4`; posts `0x69`.
  - `69` (`0x453d50`): caches the position at `brain+0xb0`/`+0xb4` and posts
    `0x65`; alternatively computes a facing-offset point via
    `0x48c3c0(owner, 1)` into `brain+0xf5` and posts `0x67`.
  - `6a` (`0x453eb0`): think 1 only; uses thing `creature+0x3b8`, plays
    sound through level vtable `+0x388` from thing `+0x19`/`+0x423`, calls
    `0x4dd5b0(thing, &point)` and posts `0x84` flag 1.
- Kind 13 (`0x6c`..`0x70`; training room `0x475ef0`/`0x475f90`; all check
  level byte `creature+0x402` against `[0x6dd984]`):
  - `6c` (`0x457080`): calls `0x486cf0`; compares signed `[0x6dd9a5]`
    against `[brain+0x2a]+0x7e`; requires room kind 7; calls
    `0x4e7bb0(room, creature, &thing, 0x64)`, picks species `0xe` randomly
    and `0x1d` via `0x4e7ee0`; posts `0x6f` flag `0x80` or falls back to
    `0x4d9e80`; a timeout starts job `0x2c` via `0x48e430` and posts `0x6e`.
  - `6d` (`0x457780`): calls `0x473b80`, takes room `creature+0x3b8`,
    `0x4d9e80(..., 1, 0, 0)` and tile `0x44c150`; posts `0x6c`.
  - `6e` (`0x4572f0`): returns active-job non-`0x15` status while under the
    level limit, otherwise 0.
  - `6f` (`0x457330`): works on the tile cached at `brain+0xab`/`+0xaf`;
    searches species `0x1d` then `0xe`; turns via `0x4a96b0`; reads
    `0x4e7b10(room)`; takes permission `0x48c5d0(owner, 6)` or
    `(owner, 5)`; starts job `0x1f` or `0x1e`; stores now at
    `brain+[slot*4+0x41a]`; posts `0x70`; plays sound `0xd3`.
  - `70` (`0x457570`): caches position at `brain+0xb5`/`+0xb9`, cancels the
    job with `0x48ea30` and posts `0x6c`.
**Port status for kinds 11, 12 and 13.** `run_kind_room_job_handler_at`
now runs `61`, `62`, `64`, `65`..`6a` and `6c`..`70` on both actors.
`KindRoomJobContext` carries the room/tile gates, level and training
limits, timer span, target, route branch, timeout, training slot, level
array count, sound id, radius, permission and room object count;
`KindRoomJobEffects` records owner messages, sounds, manager calls,
permission ids, used things, scanned entries, training timer stamps and
cleared flag bits. The world builds the context from the grid and owned
room objects in both passes. `0x486cf0` clears reach bits 17/18 and the
path target through `kind_cancel_path_motion`, the level
vtable sound lookup for `6a` is represented by `sound_id`, the grid
searches for `61`/`6c` use the same owned-room object set, and
`0x48c5d0` permissions are a context gate with recorded requests.

- Kind 14 (`0x72`..`0x79`; imprisoned, think `0x476480`, enter `0x476400`,
  leave `0x4765d0`):
  - `72` (`0x453fd0`): calls `0x486cf0`; requires room kind `0xb` via
    `0x44c570` and `0x44cc60`; posts `0x73`; sets
    `brain+0x3ca = room+0x1d`; calls `0x44e4a0` and `0x4b5900`; queues
    `0x36` via `0x4ba8e0`. The port models the tile check, accepted
    `0x73` post, `PrisonOwner` write, the `0x44e4a0`/`0x4b5900` owner
    comparison (the same-side/ally test is supplied by the world from
    the tile owner and script alliances) and the `0x36` queue when the
    room owner is hostile and the clock is past 4. `0x486cf0` clears
    reach bits 17/18 and the path target through `kind_cancel_path_motion`.
    The `PrisonOwner` clear from `01` is applied when message 1 is active
    and CombatPitFighter is clear.
  - `73` (`0x454090`): scales `[owner+0x66d]` with level table
    `+0x171`/`+0x692` and timer `[0x6dd620]`; posts `0x75` or point `0x74`
    via `0x4da230`/`0x46e650`.
  - `74` (`0x454210`): finds a class-2 tile occupant via
    `0x44c1c0(tile, 2, &thing)` of species `0x31..0x33` in the same room
    `+0x137`; turns via `0x4a96b0`, sets `brain+0xac`, adds the facing
    vector `0x1000` through `0x4a8ae0(thing, &vec)` and calls
    `0x495fd0(thing, 0x1c)`; otherwise checks the active job and a
    `0x48c770(owner, 9)` roll starts job `0x29` or `0x483240(brain, 0x73)`.
  - `75` (`0x454430`): room kind `0xb`; scans the grid for the nearest
    class-2 thing with `+0x12c`/`+0xf4 & 0x80`; posts point `0x76` flag
    `0x80`; on acceptance sets `thing+0x151`/`+0x14d`, calls
    `0x495fd0(thing, 8)` and clears `brain+0xab`; fallback
    `0x473800(brain, 1, [owner+0x6c3], 1)`, queues `0x3a` and posts `0x74`.
  - `76` (`0x454650`): scans the tile for a class-2 thing flag `0x80`;
    none posts `0x75`. On a hit it calls `0x47f410(brain+0x20, 1)`, heals
    `+0x692`/`+0x694` through `0x4a98b0`, calls vtable `+0x20`, clears bit 0
    of `thing+0x145`, calls `0x4729d0(brain, scaled +0x66d)`,
    `0x48c5d0(owner, 0xd)` and `0x48e6b0(creature, 0x1a, ...)`, posting
    `0x77`.
  - `77` (`0x454620`): active job returns 1; otherwise posts `0x75`.
  - `78` (`0x454830`): tail-jumps to `0x46d8a0`, the same handler as kind
    7's `4d` and kind 5's `43`: starts or cancels job `0x13`, tests
    `[creature+0x36f]+0x686` bit `0x4000` for `0xeb`, maps room type
    `+0x18` (`0xa` to `0x3f`, `0xb` to `0x73`, `0xc` to `0x7f`), and checks
    a class-4 thing of the same species `+0x110`.
  - `79` (`0x4548e0`): room kind `0xb` plus `0x44cc60`; calls
    `0x4d8380(room, &ptA, &ptB)` for the cell points; posts point `0x79`
    flag `0x6c` or `0x68`; compares the creature tile with the room points;
    posts message 1 via `0x471c10` and point `0x57` flag `0x80`; uses room
    helpers `0x4d87a0`/`0x4d86e0`, an LCG lower-12-bit value and
    `0x486c00(creature, x, y)`.
**Port status for kind 14 tail.** `run_kind_room_state_handler_at`
now runs `73`..`77` and `79` on both actors (`78` uses the shared
`0x46d8a0` handler above). `KindRoomStateContext`/`KindRoomStateEffects`
carry the room/target gates, timer due and owner timer, heal values,
level/scratch/neighbour tests, room points, point flag and fallback
word; effects record owner messages, sounds, manager calls, permission
ids, used things, heals, cleared things, target velocities, timer writes,
LCG samples and fallback calls. The world derives the context from the
grid and owned room objects in both passes. `0x4e6d60`-style station
selection is approximated by the owned-room target, and the coordinate
and fallback helpers are represented by context values and recorded
calls.

- Kind 15 (`0x7f`..`0x82`; tortured, message `0x7f` handler `0x455e50`
  raises creature event 8 at `0x455ffe`):
  - `7f` (`0x455e50`): room kind `0xc`, room `0x44e4c0`,
    `0x4e6d60(room, creature, &thing) == 1` and the same tile slot;
    distance `(dx²>>12)+(dy²>>12)` below `0x1000`; `0x44cd80(tile, &dir)`;
    sets the facing and `brain+0x101`; copies the thing point to
    `brain+0xf5`; calls `0x471c10(brain, 0x80, 0)`, raises creature event 8
    with `0x491be0(creature, 8, 0, 0)` and sets `brain+0x3ca = room+0x1d`.
    `0x4e6d60` walks the room object chain at `room+0xe` (next `+0x129`),
    accepts species `+0x12b` 8 or `0x3d`, resolves each fixed position
    `+0x1a/+0x1e` to its tile and skips a station whose tile class-0 chain
    (thing `+0x12 == 0`) holds another actor in message `0x80`/`0x85`.
    The first unblocked station on the actor tile returns at once; else the
    nearest strict shifted squared distance wins, keeping the first on a
    tie. The port narrows stations to the connected room, scans them in
    reverse spawn chain order and applies this selector before the
    same-tile and
    distance gates. The owner write, `0x80` post, event 8 and both `0x44cc60`
    tails run on creatures and heroes. On a `0x44cd80` hit it sets the
    facing, `brain+0x101` and `brain+0xab`; otherwise it keeps the station
    point. The coordinate helpers `0x4e7510`/`0x4e74f0`/`0x4e74d0` supply
    the parity product: indoor species 8 clears `brain+0x95`/`+0x97` and
    sets `+0x99` to `0x200` or zero from `[0x749804]`; indoor species
    `0x3d` with level `+0x686 & 0x80000` clears the words and facing,
    otherwise vtable `+0x20` (`0x4a96a0`) clears actor health at
    `creature+0x40` and returns 0, modelled by zeroing `hp`; outdoor
    species 8 updates `creature+0x68`, clears `+0x66`, sets the stride
    words at `+0x44+0x51..55` from table `0x6b0dd0` and starts job `0x24`
    when idle or on job `0x15`.
  - `80` (`0x4562e0`): restores the facing from `brain+0xab` direction
    unless `0xff`, takes permission `0x48c5d0(owner, 0x11)`, requires room
    kind `0xc` and `0x4e6d60`, uses the coordinate helpers and starts job
    `0x24` or `0x25` for species 8/`0x3d`; the tile obstacle branch sets
    `creature+0x64 = 0x600`, `creature+0x66 = 0` and rotates the facing.
    The port models the facing restore, action-slot `0x11` gate, exact
    connected-room station selection, coordinate point/tail (including
    the indoor obstacle face and chair bit) and job start on creatures
    and heroes.
  - `81` (`0x6172d0`): shared no-op returning 0.
  - `82` (`0x4569d0`): clears `creature+0x64`/`+0x68`/`+0x66`, cancels
    the active job via `0x48ea30` when it is not `0x15`, returns 0.
  - `84` (`0x456a20`, a kind-0 row): clears `creature+0x64`/`+0x68`/
    `+0x66` and returns 0.
- Kind 16 (`0x86`..`0x89`; enter `0x475820` sets bit 15 (`0x8000`,
  CombatPitFighter) of `creature+0x3e5`, leave `0x4765d0`):
  - `86` (`0x450330`): requires tile kind `0x10` via `0x44c570` (twice),
    `0x44d110(tile, pos) == 0x400`, room `0x44e4c0`, `0x4cdfa0(room)`, and
    posts `0x87`.
  - `87` (`0x4503a0`): think 1 calls `0x486cf0`; tile kind `0x10`. When
    `0x44d110 == 0x400` it sets bit 15 of `+0x3e5`, posts `0x88` and on
    acceptance sets `brain+0x3ca = room+0x1d` and returns 1; otherwise
    `0x44c500(tile, 0x10, species, 0)` and posts `0x8b`.
  - `88` (`0x450470`): compares the level byte with `[0x6dd9fe]`, requires
    `brain+0x4f5 == 0`, room kind `0x10`, room `0x44e4c0`,
    `0x4ce070(room, creature, &thing)` and `0x4873a0(thing)`; sets bit
    `0x8000` on `creature+0x3e5` and on the found thing's `+0x3e5`; think
    above 1 starts job `0x2c` via `0x48e430`; otherwise `0x44e4c0`,
    `0x4da230(..., 4, ...)`, posting point `0x88` flag `0xe8` when the
    neighbour cell is non-zero.
  - `89` (`0x450610`): while think ≤ `4 * [0x6dd618]`, an active job
    returns 1, otherwise it starts job `0x23` via `0x48e430` and returns
    1; later, with no active job it posts `0x87` via `0x471c10` and queues
    `0x473800(brain, 5, signed word [0x6dd990], 9)`.
- Kind 17 (`0x8e`..`0x96`; casino, think `0x475ab0`, leave `0x475c70`):
  - `8e` (`0x44e8b0`): think 1 calls `0x486cf0`; requires tile kind `0xf`
    via `0x44c500` and room `0x44e4c0`. When `[room+0x41]` is non-zero it
    posts point `0x96` flag `0x80` at the creature position through
    `0x46e650` and returns 1; otherwise it requires `[room+0x53]` non-zero,
    sets `brain+0xac = 1`, clears `brain+0xb1`, compares `creature+0x3fa`
    against `abs([0x6dda10])` and requires word `[creature+0x3b8]`. An LCG
    bit selects `0x4cd320`/`0x4cd4b0` and `0x44ec60`/`0x44ee70`; fallback
    `0x4d9fc0(room, &point)` posts point `0x93` flag `0x80`.
  - `8f` (`0x44f3a0`): turns toward the class-2 thing at `brain+0xb1` when
    `brain+0xac` is set via `0x4a96b0`. It rolls `LCG % 100`: below `0x4b`
    it draws again and, when below `0x19` with permission
    `0x48c5d0(owner, 0x22)`, sets `creature+0x4c1 = 45 * period`, counts
    room chain `+0xa`/`+0x237` things with `+0x4c1 > 0`, and queues `0x50`
    (count above 10) or `0x45` (count above 2). Permission
    `0x48c5d0(owner, 0x13)` starts job `0x27` and posts `0x90`; otherwise
    permission `0x25` starts job `0x38` and posts `0x90`.
  - `90` (`0x44f5b0`): movement cache and active job; an active job plays
    sound `0xe1` every `8 * period`, otherwise it posts `0x8e`.
  - `91` (`0x44efc0`): turns toward the thing at `0xac`/`0xb1`; rolls
    `0x48c770(owner, 0xe)`, `0x48c770(owner, 8 if 0x4cc930(thing) else 9)`
    and `0x48c770(owner, 0x14)`; the LCG job pick chooses
    `0x41`/`0x42`/`0x43`/`0x44` through `0x4cc930(thing)` and starts it via
    `0x48e700(..., 3, 0, 0)`, posting `0x92`; an invalid `ac` posts `0x8e`.
  - `92` (`0x44f190`): movement cache; an active job every `4 * period`
    checks the class-2 thing at `brain+0xb1`, species `0x57`, and the chain
    for a class-2 species `0x1e`, calls `0x495fd0(thing, 0x12)` and plays
    sound `0xd5`; with no match it plays `0xd5` every `8 * period`; with no
    job it posts `0x8e`.
  - `93` (`0x44eb80`): starts job `0x44` through `0x48e700(0x44, 1, 0, 0,
    0)` and posts `0x94`.
  - `94` (`0x44ebc0`): movement cache; an active job returns 1, otherwise
    posts `0x8e`.
  - `96` (`0x44f690`): think 1 cancels the active job; permission
    `0x48c5d0(owner, 0x1c)` starts job `0x39`, otherwise permission
    `0x48c5d0(owner, 8)` starts job `0x23`, both through
    `0x48e700(..., 0x40, ...)`; later an active job returns 1, otherwise it
    posts message 1 and `0x8e`.

**Port status for kind 17.** `run_kind_room_state_handler_at` now runs
`8e`..`94` and `96` on both actors (`95` is the earlier steal-gold
handler). The context carries room flags `+0x41`/`+0x53`, rolls, chain
count, period, target species/chain flags, permission gates and owner
word; effects record sounds, manager calls, permissions, used things,
timer writes and owner messages. `0x486cf0` clears reach bits 17/18 and
the path target through `kind_cancel_path_motion`, and `0x48c5d0`
permissions are a context gate with recorded requests.
`0x4cd320`/`0x4cd4b0` now scan the room auto-list chain for the nearest
object in species slots 0..2 or 3..5 using the scaled squared distance;
the caller then resolves the selected tile by slot priority (`0x44ec60`)
or fixed species `0x44` (`0x44ee70`). Both write the target id to
`brain+0xb1`, add an interaction radius along a sin/cos table direction,
and post point `0x91` or `0x8f` with flag `0x80`; species `0x57` uses
the deterministic coordinate LCG rather than the tile manager RNG.
The port models the slots, selection order, RNG draws and points, with
the definition half-size sum behind the radius still a `0x800` stand-in.

**Room manager and permission audit.** The permission helper
`0x48c5d0(owner, id)` is two functions: `0x48c5f0` maps id `0x25` to
`0x24`/1 from owner `+0x3f2` bit 0, `0x26` to `0x25`/1 from `+0x40d`,
`0x28` to `0x27`/1 from `+0x443`, `0x27` to `0x26`/1 from `+0x428`,
and `0x29` to `0x28`/1 from `+0x45e`; other ids use the 24-byte entry
at `owner + id*24`, returning the id when byte `+0xb` bit 0 is set and
otherwise a default from the `0x48c6bc` jump table. That table maps ids
2->1, 3->10, 4->1, 6->5, 9->5, 10->1, 13->8, 14/15->5, 16..19->9,
20/21->1, 22->5, 23->8, 24->4, 25/26->9, 27->1, 28->8, 29->1, 30->9,
31..34->1, 35->8, 36->1, 39/40->1 and 0 for ids 0, 1, 5, 7, 8, 11,
12, 37, 38 and 41. `0x48c5d0` then returns `owner + mapped_id*24`;
callers test byte `+0xb` bit 0 (`0x48c770` tests the special flags or
entry bit directly). The port models this with `OwnerPermissions`,
stored per side in `World::owner_permissions`: 42 entry bits plus the
five special flags, with the room-job and room-state context builders
resolving their permission gates through `granted`/`raw_granted`. The
casino managers `0x4cd320`/`0x4cd4b0` now select the nearest auto-list
slot object and `0x44ec60`/`0x44ee70` resolve the target tile and
jittered approach point as described under the kind-17 status above;
only the definition-size source for the radius stays a stand-in.

### Kind 3: the 43 job handlers

Kind 3 is the per-job state machine (`0x0a`..`0x34`, plus the trailing
`0x33`/`0x34` pair). Its leave `0x462f60` cancels the active job and
releases carried or dragged ids. The 43 rows were audited against the
message-table constructor `0x476850`: every `+0` handler address below
matches the stored row, `+4`/`+8`/`+12` are zero, `+16` copies the row id,
`+20` is the listed word, `+22` is 8 and `+23` is kind 3 on all of them.
The `+24` flags byte is 1 on `0a`..`0c` and `1b`..`31`, and 0 on
`0d`..`1a`, `32`, `33` and `34`. The kind-3 state-table entry at
`0x689c10` (`0x689c10 + 3*0x40`) holds leave `0x462f60`, preemption mask 3
and class 29. Most handlers drive a small job-record
manager reached through the creature's `+0x2a` pointer: `0x4fcae0(mgr,
id, slot)` selects or allocates a record, `0x4fcab0(mgr, id)` releases it,
`0x4fcbd0(mgr, id, a, b, c)` configures it, `0x4fcc30(mgr, id, &out)` reads
its cell, `0x4fcc70(mgr, slot, &x, &y)` queries a cell, `0x4fc620(mgr,
slot, &x, &y)` clears or checks it, `0x4fcb20(mgr, id)` returns its state
and `0x4fcb50(mgr, id, 0)` clears it. Messages are posted with
`0x471c10(brain, msg, flag)` or point posts `0x46e650`, `0x46e840` and
`0x463940(brain, &pt, msg, radius, flag)`; movement and job helpers are
`0x48e6b0(creature, kind, ...)`, `0x48e700(creature, job, arg, ...)`,
`0x48e430(creature, job)`, `0x48e3f0`, `0x48e760`, `0x4839b0(creature, id)`,
`0x483a10(brain)`, `0x483240`, `0x483380`, `0x483460`, `0x483d60`,
`0x48ea30` (cancel), `0x48c5d0(owner, id)` permission, `0x48c770(owner,
id)`, `0x48c160` and `0x48c3c0`.

- `0a` (`0x462570`): main job tick and idle fallback. Species
  `[0x6dd5d0]` posts `0x0c`; timer `brain+0x9e`, manager `+0x7a`; saved mode
  `brain+0x98` selects a dispatch table at `0x688ea0` (stride 36) yielding
  messages `0xe`, `0xd`, `0xc`, 9, 1 or `0x0b`, and `0xf` for `0x0b` modes
  1 and 2 through `0x466d70(brain, msg, MAX)`; it scans byte table `0x688e58`
  until `0xff`, calls `0x467b40`/`0x467a40`/`0x467d80` through `0x467560`,
  posts `0x0c`, and sets `brain+0x7e = now + [0x6dd64d] + word [brain+4] *
  29`.
- `0b` (`0x462530`): clears `creature+0x3d0 = 0`, posts `0x0a`; on
  acceptance sets `brain+0x98 = 0`, `brain+0x99 = 1` and `brain+0xa2 = 0`.
- `0c` (`0x4629b0`): sets `creature+0x3d0 = 1`; active job returns 1.
  Before deadline `brain+0x7e` an LCG roll starts job `0x2b` for
  `0x1a..0x4a`, job `0x2c` above `0x4b` (through `0x48e3f0`/`0x48e700`), or
  posts `0x57` and sets `brain+0xa7 = now + 0x20`. At the deadline it posts
  `0x0a` and clears `0x3d0`.
- `0d` (`0x463cb0`): slot 1 via `0x4fcae0`; must be within one tile of the
  cache `brain+0x8c`/`0x90`; turns via `0x4a96b0`; otherwise posts `0x0e`.
  An invalid or distant target calls `0x462f60`, clears `brain+0x8a` and
  posts `0x0a`.
- `0e` (`0x463d90`): active job returns 1; slot 1; builds the cached
  tile-centre point via `0x44c860`. A walkable cell calls `0x48e6b0(...,
  1, ...)`; otherwise `0x4fcc30` compares the cell, `0x4fcab0` releases and
  posts `0x0a`; then `0x44cb10`/`0x44c680`/`0x4fcc70(0xe)`/`0x4fc620(0xe)`.
- `0f` (`0x4643a0`): the same active/slot-3/`0xe` checks; must stand on the
  cached tile; target cell `0x44c680`/`0x44cb10`; posts `0x10`; otherwise
  queries and releases slot 3, cancels and posts `0x0a`.
- `10` (`0x4644b0`): active job returns 1; requires slot 3 or `0xe`; a
  target from `0x44c680`/`0x44cb10` calls `0x48e6b0(creature, 4, ...)`;
  otherwise `0x4fcc70(0xe)` and `0x4fcc70(3)`, `0x4b1210(creature+0x2a, x,
  y)`, release, posts `0x0a` and sets `brain+0x98 = 3`.
- `11` (`0x464880`): active job returns 1; slot 3; the target and
  `0x4fcb20 == 1`, `0x44cb90(tile, species)`, occupant `word [tile+2] &
  0xfff`; posts `0x12`; on acceptance gets the room via `0x44e4c0` and
  queues owner message `0x1f` via `0x4ba8e0(level+0x2de4, 0x1f, ..., 1)`;
  else releases and posts `0x0a`.
- `12` (`0x464980`): active job returns 1; slot 3; target
  `0x44c680`/`0x44cb90` calls `0x48e6b0(creature, 0xa, ...)`; else it
  walks the room grid `0x44e4c0` bytes `+0x2d`/`+0x2e`, calling
  `0x4b1210(creature+0x2a, x, y)` and level vtable `+0x1d8` for the next
  cell; release and `0x0a`.
- `13` (`0x464650`): active job returns 1; slot 3 else cancel and `0x0a`;
  target `0x44c680`, `0x4fcb20 == 2` and `0x44cb50(tile, species)`; posts
  `0x14` on acceptance; else release and `0x0a`.
- `14` (`0x464710`): active job returns 1; slot 3; target
  `0x44c680`/`0x44cb50` calls `0x48e6b0(creature, 5, ...)`; else it walks
  the tile chain via `0x44db30` for class-3 and class-4 things, calling
  `0x4a98b0(thing, -thing+0x40, species, 0)` on each; releases `0x4fcb50`
  and posts `0x0f`.
- `15` (`0x464af0`): requires slot 6; tile-centre point; turns via
  `0x4a96b0`; posts `0x16`; else `0x0a`.
- `16` (`0x464ba0`): active job returns 1; slot 6; tile centre
  `0x44c910`/`0x44c680`, `0x48e6b0(creature, 7, ...)`; else, when
  `0x44c810` holds, scans table `0x6891dc` (stride `0x18` through
  `0x68923c`) testing `0x44cac0` and `0x449520(level+0x9da)`, then
  `0x4fcc30` compares the cell; byte 6 releases the record and posts
  `0x0a`, returning the acceptance.
- `17` (`0x464e80`): requires slot `0x10`; tile-centre turn; posts `0x18`;
  else `0x0a`.
- `18` (`0x464f30`): active job returns 1; slot `0x10`; tile centre;
  `0x44c980(tile, species)` calls `0x48e6b0(creature, 8, ...)`; else
  `0x4fcc30` byte 6 releases and posts `0x0a`.
- `19` (`0x463f60`): slot 2; within one tile of the cache; turns to the
  cached centre; posts `0x1a`; else `0x462f60` and `0x0a`.
- `1a` (`0x464040`): active job returns 1; slot 2; calls
  `0x462b10(brain, 1)`, `0x462bb0(brain)` and `0x4fcbd0(mgr, id,
  brain+0x94, brain+0x96, 0)`; else it scans the tile thing chain for a
  class-2 species-1 thing with `thing+0x149 <= [0x6dd655]`, and
  `0x44c8d0(tile)` calls `0x48e6b0(creature, 2, ...)`; `0x4fcc30` byte 1
  releases; it posts `0x0a`, then `0x44cb10`/`0x44c680`/`0x4fcc70`/
  `0x4fc620`.
- `1b` (`0x465080`): computes `ebx` as scaled `[owner+0x69c]` through level
  table `+0x13b` (or direct player level 1) minus `creature+0x3fa`;
  requires slot 7; `0x4fcbd0(mgr, id, 0, 0, 0)`; scans the tile chain for a
  class-2 thing owner `[0x6dd5d0]`, species 1..3 within `0x555`;
  `edi = min(thing+0x149, ebx)`; `0x4938c0(thing, -edi)`, vtable `+0x20`
  when zero, `0x483380(brain, edi)` and `0x462b10(brain, 1)`; fallback
  `0x462bb0`; else `0x0a`.
- `1c` (`0x465270`): turns toward the current tile centre via `0x4a96b0`;
  posts `0x1d`; else returns 0.
- `1d` (`0x4652f0`): tile occupant and `word [tile+8] & 0xfff ==
  creature+0x28`; object `0x44e4c0`; amount `ebx`: type 5 with
  `[object+0x97] & 1 == 0` gives `16 * [0x6dd62c]`, type 1 gives `word
  [object+0xa4] * [0x6dd62c]`, minus `object+0x49`; clamped to
  `creature+0x3fa`; calls `0x4e8860(object, tileX, tileY, edi)`,
  `0x483460(brain, edi)` and level vtable `+0x188(1)`; sound `0x10e`,
  audio `0xc4`, posts `0xa`.
- `1e` (`0x4653f0`): slot 8; `0x4fcbd0`/`0x4fcab0`; scans the tile chain for
  a class-2 thing with `+0x28 == [0x6dd5d0]`, vtable `+0x28 == 0` and
  definition `+0x12c`/`+0xf4 & 0x1c`; calls `0x46cbf0(brain, thing)`; else
  `0xa`.
- `1f` (`0x4654e0`): thing id `creature+0x3c4`; tile at the creature via
  vtable `+0x1d8`; `0x483a10(brain)`; requires a class-2 thing with
  definition `+0xf4 & 8` and no tile occupant; calls `0x46cbf0(brain,
  thing)`; room `0x44e4c0` with `room+0x1d == creature+0x28`,
  `0x4d6b80(room, creature+0x1a)` and `0x4d6460(room)`; sound `0x326`,
  posts `0xa`.
- `20` (`0x465620`): the same pattern with definition `+0xf4 & 0x10`,
  `0x4da4f0(room, defByte 0x114)` and `0x4ea410(room)`; sound `0x326`,
  posts `0xa`.
- `21` (`0x465760`): the same pattern with definition flag 4,
  `0x4d6b80` and `0x4d6460`, posting `0xa`.
- `22` (`0x465870`): scans the tile for a class-2 thing with vtable
  `+0x74 == 0`, definition `+0xf4 & 0x10`, `thing+0x149 == 1` and byte
  `thing+0x14d == word [brain+0x94]`; calls `0x463940(brain, &pt, 0x23,
  0xe8, 1)` at the cached tile centre; on acceptance it gets room
  `0x44e4c0`, calls `0x4ea480(room)`, clears room `+0x44+0x51..55`,
  `0x4aa680(room)` and `0x4839b0(creature, thing+4)`; else releases and
  posts `0xa`.
- `23` (`0x4659e0`): thing id `creature+0x3c4`; `0x483a10`; walks creature
  `+0x2a` link `+0xc` for a creature on the cached tile with `+0x10b` bit
  `0x20`, definition `+0xf4 & 0x10`, `+0x149 == 1` and `+0xf6` matching
  `ebx+0x14d`; on a match it calls vtable `+0x20`, `0x4a06a0(other)`,
  plays sound `0x328`, calls `0x4fa180(owner+0xa21, other+4)`, releases
  the record and posts `0xa`.
- `24` (`0x465b20`): like `22` but with `thing+0x149 == 0` and point
  message `0x25` via `0x463940`; on success it calls `0x4ea480`, clears
  room velocity, `0x4aa680(room)` and `0x4839b0`; else releases and posts
  `0xa`.
- `25` (`0x465c90`): thing id `creature+0x3c4`; `0x483a10`; walks `+0x2a`
  link `+0xe` for a creature on the cached tile with `+0x108` pointer,
  definition flag `0x10`, `+0x149 == 0` and `+0xf6` byte `+0xb1` matching
  `ebx+0x14d`; on a match it calls vtable `+0x20`, plays sound `0x327`,
  `0x49d560(other)` and `0x4fa180(owner+0xa21, other+4)`; when `other`
  `+0xf6+0x8b & 0x20` it calls `0x50b3b0(level, struct)` and
  `0x449b80(level+0x9da, x, y, 1)`; releases and posts `0xa`.
- `26` (`0x465e80`): slot `0xb`; within one tile of the cache; turns to
  the cached centre; posts `0x27`; on acceptance it tests tile occupant bit
  `tile+0xb & 1` and calls `0x48e760(creature, 1, 1, &pt, 0, 0, 0)`; else
  `0x462f60` and `0xa`.
- `27` (`0x465fc0`): active job returns 1; builds the cached tile centre;
  clears bit 0 of `tile+0xb`; builds the struct and calls
  `0x50b3b0(level, struct)`; releases the record and returns 0.
- `28` (`0x4660e0`): active job; requires slot `0xc` else posts `0xa`;
  releases the record; builds the tile at the creature and searches the
  `0x555` box for a class-6 thing with `+0x40` non-zero and vtable `+0x74
  == 0`; otherwise checks creature `+0x2a` manager `+0x36` chain for a
  class `0xe` thing with capacity and `0x4dbb90`; posts point `0x29` via
  `0x463940`; on acceptance sets `brain+0x8a = 0xc`, caches tile
  coordinates and `0x4839b0(creature, thing+4)`; else `0xa`.
- `29` (`0x4662e0`): class-6 thing at `creature+0x3c4`; plays sound `0x10d`
  through `0x74b100`; when the tile occupant is a class-2 thing and
  `0x4db4f0` plus `0x4db600` succeed it calls `0x4ac0d0(thingPos)` and
  posts `0xa`; else `0x4bc670(creature, 0xe, defByte, roomTile, &room, 0)`
  and chain, `0x4dbb90`, point `0x29` via `0x463940`, and on acceptance
  `brain+0x8a = 0xc` with cached coordinates; else `0x483a10` returns 0.
- `2a` (`0x466540`): slot `0xd`; releases the record; walks the tile chain
  for class-0 things calling `0x46cd80(brain, thing)` and returns 1 on
  success; else posts `0xa`.
- `2b` (`0x466610`): class-0 thing at `creature+0x3c4`; checks tile
  occupant room object type `0xb`, `+0x59` non-zero and capacity `word
  [+0x68] + owner byte 0x672 <= word [+0x4b]`; cell `0x4d83a0`; on the same
  tile it computes an offset point and `0x463940(brain, &pt, 0x2c, 0xe4,
  1)`, sets `brain+0x8a = 0xd`, caches coordinates, `0x4860d0(0)` and
  `0x486040(creature, 0)`; on another tile `0x4d7a50` and point `0x2b` via
  `0x463940`; fallback `0x4bc670` room kind `0xb`, `0x4d83a0`, point
  `0x2b`; else `0x483a10`.
- `2c` (`0x466860`): class-0 thing at `creature+0x3c4`; tile occupant
  room type `0xb`, `0x44cc60` non-zero, capacity; calls
  `0x483d60(thing)`, `0x483a10`, `0x4d7d90(object, thing)`, sets
  `thing+0x3ca = owner id`, `0x4860d0(1)`, `0x486040(creature, 1)`, cell
  `0x4d83a0`, `0x4d7b00(object)` and point `0x2e` via `0x463940`; fallback
  `0x4bc670` room `0xb` point `0x2b` sets state `0xd`; else room type
  `0xb` with a cell high-bit test uses point `0x2f`; else `0x483a10`,
  `0x483d60(thing)`, `0x4860d0(1)`, `0x486040(creature, 1)`, posts `0xa`.
- `2d` (`0x466c70`): class-0 thing at `creature+0x3c4`; when owner
  `+0x36f+0x686 & 1` it calls `0x483a10`, `0x483d60(thing)` and
  `0x483240(thing, 1)` and returns 0; else a tile occupant room type 2
  does the same with `0x483240(thing, 0x4f)`; then `0x46cd80(brain, thing)`
  returns its truth; else posts `0xa` and returns 0.
- `2e` (`0x466c40`): calls `0x4860d0(1)` and `0x486040(creature, 1)`,
  posts `0xa`.
- `2f` (`0x466ac0`): calls `0x4860d0(1)` and `0x486040(creature, 1)`; when
  the tile occupant is a room type `0xb` and `0x4dd5b0(room, &pt)`
  succeeds it posts point `0x30` via `0x463940`; else it posts message 1
  via `0x471c10` and `0x30`; returns the acceptance.
- `30` (`0x466b80`): class-0 thing at `creature+0x3c4`; rounds the position
  (`or ah, 4; or dh, 4`), sets facing `0x300`, calls `0x4ac0d0(thingPos)`
  and `0x483a10`; posts `0xa`.
- `31` (`0x466d60`): calls creature vtable `+0x20`, returns 1.
- `32` (`0x475660`): trivial return 1.
- `33` (`0x463b90`): an active action other than `0x15` returns 1; it
  starts action 61 (job `0x3d`) via `0x48e430`; posts `0x34`; on acceptance
  it plays level vtable `+0x388` sound `0x142` and audio `0x342`.
- `34` (`0x463c50`): active job returns 1; `0x4860d0(1)`,
  `0x486040(creature, 1)`; posts stored outer message `brain+0xdf` flag 0;
  returns the acceptance.

The port runs all 43 bodies through `kind3_step` from both creature and
hero passes via `run_kind3_job_handler`. `Kind3Actor` borrows the brain,
position, facing and action fields; `Kind3Context` supplies the tile,
owner, room, cache, target/occupant things, slot state and permission.
The world builds that context from the tile under the actor and its live
cache (tile-derived room occupant and an averaged room centre for
`0x44c910`). Job-manager slots and states become `MessageBrain` fields,
with explicit stand-ins for manager queries, room geometry and thing
mutation; posting another kind clears the action and carried/dragged ids.

## Still open

Conditions 40..42 read the terrain code and owner kept on each tile: the
loader copies the claimable terrain owners from the map, so Reinforced Wall
9 and the bridges 17/26 keep their own codes even though the simulation
folds them into Rock and Floor, and the Keeper writes its id as it claims
path, portals, rooms and doors. An owner-only condition requires terrain
whose shipped `Terrain.kwd` flag word has bit 2 (`0x4`) set; an explicit
terrain compares codes without that flag test. Everything else in the action
point walk is implemented and tested against the shipped level 1.

### Running the retail executable

The retail executable does run under Wine 11.0; it needs a healthy prefix, not
a kernel driver. This was established by accident. The default `~/.wine` prefix
is broken: *any* process started in it, including `wine cmd /c exit`, dies with
`Call from 00006FFFFF5A5017 to unimplemented function ntoskrnl.exe.ExAllocatePoolWithTagPriority, aborting`,
because something registered in that prefix (the C-Dilla/SafeDisc service; its
`secdrv.sys`, `drvmgt.dll`, `clcd32.dll` and `clokspl.exe` ship beside the
executable) starts `secdrv.sys`, which needs kernel surface Wine's `ntoskrnl`
leaves as a stub. The game was never the caller. A fresh 32-bit prefix runs
`DKII.exe` with no driver at all:

    WINEARCH=win32 WINEPREFIX=$HOME/.wine-dk2clean wineboot -i
    WINEPREFIX=$HOME/.wine-dk2clean wine DKII.exe -NOMOVIES

and it prints `Calculating Julian date for today (...)`, the Julian date and
`The moon is ... days old` (all strings in `DKII.exe`) after opening
`Dungeon Keeper 2\MESSAGE.LOG`, `Data\Frontend.WAD`, the font set and the
speech banks. `-NOMOVIES`, `-NOFILECHECKSUM`, `-NOCHECKSUM` and `-CDPATH` are
recognised options; none of them changes the start-up checks below.

So the disc is not consulted in-process. `DKII.exe` imports no protection
entry point (`objdump -p` lists only the ordinary Win32 DLLs, with no
`DeviceIoControl`, and it never opens `DKII.icd`, `drvmgt.dll` or `secdrv.sys`
in a `WINEDEBUG=+file` trace). `Crack\DKII.exe` in the install is byte-for-byte
the same file as `DKII.exe` (both SHA-256
`93e826a142f677ef5120699feddb0572799d93399167ef1d05ec4b48a8b2a342`), so the
no-CD release patched nothing: the executable shipped here is already the
plain, unpacked image. `DKII.icd`, which has the same PE header, section table,
entry point (`0x00629f50`) and image size, is its encrypted twin - every
section differs except `.rsrc` (99.6% of `.text`, 0.4% of `.rdata`), which fits
SafeDisc's habit of keeping an enciphered copy of the executable for its
integrity check rather than wrapping the shipped image in a loader.

The run reaches the front end, holds it, and can be driven from there into a
level. `0x54aae0` is not a `DKII`-file
check: the settings object at `0x7481a0` holds the HD path at `+0x108`
(`0x7482a8`) and the buffer at `+0x61c` (`0x7487bc`) is `<HD path>data\Text\`;
`0x5cee00` joins it and calls `GetFileAttributesA` at `0x5cee2a`, failing on
`-1`. With a normal launch that directory exists and `0x54aae0` returns 1. The
earlier "missing file" result came from `winedbg` itself: run as `winedbg
DKII.exe …` the child's command line is `"DKII.exe" -NOMOVIES`, and the HD-path
derivation at `0x5538a0` walks back to the last `\` of a quoted command line
that has none, so the whole tail becomes the HD path
(`…\DKII.exe" -NOMOVIESdata\Text\`) and the check fails. Pass the full
`Z:\…\DKII.exe` path to `winedbg` and it passes. (The compiler default
`D:\DEV\DK2\`, string `0x6b1554`, is only used when the command line is not
quoted at all.)

The remaining early exit was the settings loader, not the disc. The game keeps
its configuration in the registry under

    HKCU\software\Bullfrog Productions Ltd\Dungeon Keeper II\Configuration\
        Video  Sound  Game  Player  Paths  Network

and opens each group with `RegOpenKeyExA(hKey, "Video", 0, 0, &out)` from the
shared helper at `0x5b01b0`, which pushes `samDesired` `0` at `0x5b01bd`.
Windows accepts that; Wine 11 answers `STATUS_ACCESS_DENIED` (`c0000022`,
Win32 error 5) for a relative open with zero desired access, so every group
failed to load, `Configuration` was never read, and the front end quit six
seconds after `ddraw` had initialised (`ExitProcess(1)` from `0x62a0ab` via
the normal `WinMain` return path). `wine reg query` on the same keys works
because it opens them from the root handle rather than from a just-created
parent handle.

Two environment-side workarounds make the retail run stay up. Both are Wine
quirks, neither is a crack, and neither is needed on Windows:

* in a **copy** of the executable, change the single `push 0` at `0x5b01bd` to
  `push 0x19` (`KEY_QUERY_VALUE|KEY_ENUMERATE_SUB_KEYS|KEY_NOTIFY`). That is
  file offset `0x1AF5BE`, one byte, `00` → `19`; the retail `DKII.exe` must
  not be modified in place.
* give `Configuration\Video` the values the config system reads by name (all
  `REG_DWORD`): `Screen Width`, `Screen Height`, `Screen Depth`,
  `Screen Windowed`, `Screen Hardware3D`, `Screen Swap`, `Screen Mode Type`.
  The names are in the executable's own string table (`0x6b1fd4`…`0x6b2008`).
  `Sound` uses `MasterVolume`, `MusicVolume`, `SoundEffectVolume`,
  `SpeechVolume`, `SoundQuality`, `NumberOfVoices`, `QSound`, `Headphones`,
  `FlipSpeakers`, `EnvironmentalEffects`, `MusicSwitch`, `SpeechSwitch` and
  `SFXSwtich` (sic, `0x6b1d00`); `Game` uses `ShowIntro`, `NewCampaign`,
  `GameSpeed`, `Language`, `Use Blood`, `World Tooltips Enabled`,
  `Message Tabs Enabled`; `Player` uses `Multiplayer Name`,
  `Multiplayer Game Name`, `ScrollSpeed`, `Mouse Sensitivity`, `Invert Mouse`,
  `Alternative Scroll`, `Key Table`.

With the settings present the game creates its `Dungeon Keeper II` window, sets
`800x600x16` fullscreen (`ddraw1_SetDisplayMode`, real window handle
`0x70062`) and keeps rendering its front end indefinitely (90 s observed,
window mapped, over 100% CPU).

That fullscreen mode is not safe to run directly on a workstation: it grabs
the display, and on the development machine it once locked the X session hard
enough to need a server restart. `scripts/run-retail-wine.sh` therefore starts
the game inside a Wine virtual desktop (`wine explorer /desktop=dk2,1024x768
...`, override with `DK2_DESKTOP`, empty to disable). The mode change is then
emulated inside an ordinary X window: the front end comes up as a 640x480
`Dungeon Keeper II` child window of the `dk2 - Wine Desktop` window and runs
at over 100% CPU indefinitely. The script reproduces it end to end.

The front end does not respond to synthetic X input until the game is started
with `-NOINTMOUSE`. With the default mouse path `xdotool mousemove` and `click`
land on the right pixels and nothing happens; with the switch the front end
follows the pointer normally. From there a level is reachable by hand: Single
Player Game, New Campaign, the confirmation tick, the campaign map's first
marker and the mission briefing's tick, after which `Warcrey - Smilesville`
loads and runs. So gameplay proper is now driven from the retail binary as
well as the front end.

Two details matter when driving it with `xdotool`. First, the front end
tracks a pointer move immediately, but a 1 ms synthetic click is ignored even
when the item is highlighted: hold the button for about half a second
(`xdotool mousedown 1; sleep 0.6; xdotool mouseup 1`). Second, the game's
confirmation and briefing screens put the **cancel X on the left** and the
**accept tick on the right**, which is easy to read backwards.

Running fullscreen straight on a workstation has twice hard-locked the X
session, so do not do it. `scripts/run-retail-wine.sh` already wraps the game
in a Wine virtual desktop for that reason, and now has a strictly private
mode:

    DK2_HEADLESS=1 scripts/run-retail-wine.sh -NOMOVIES

That starts `weston --backend=headless-backend.so --xwayland` on a private
display, exports it, runs the game inside a 640x480 Wine virtual desktop there
(the virtual desktop is required because Xwayland's root is 24 bpp and the
game asks for 16 bpp), and kills weston when the game exits. Nothing appears
on the caller's desktop and no pointer or mode change can escape. Capture with
`import -display <the display the script prints>` or `ffmpeg -f x11grab`. This
is the safe way to drive the retail binary from an agent session.

Emulating the start-up code by hand is still not an option for the BSS tables.
The start-up constructors fill them at run time: the message table at
`0x6cd5a8` and the variable slots at `0x6dd970`/`0x6dd97e` (ids 102 and 115)
all lie past the end of the file, whose last byte is at `0x2C9800`. They can
however be read from a live process, and no debugger is needed: the game is an
ordinary Linux process, so `/proc/<pid>/mem` serves the same window, and a
snapshot of `0x6c0200`..`0x7a6000` every few seconds makes the front end and
the in-level state directly comparable. Reading `0x6cd5be` (row+0x16 of the
message table) from a front-end process gives `64 00 00 90 22 47 00 00 ...`:
the table is already complete there, and it is unchanged in level 1. The two
variable slots are filled at start-up as well, and hold `-275` (`0x6dd970`)
and `33` (`0x6dd97e`) in both states, so a level load changes neither.
Debuggers are the weak channel here — `winedbg` faults with `c0000005` once a
breakpoint is set past display init, and `gdb`
attaches and sets both software and hardware breakpoints at game addresses but
never observes a hit — so `/proc/<pid>/mem` is what this note relies on.

## Recovered: the 80-entry creature action table

`0x449520` resolves the targeted tile for a work order and hands its
coords to `0x44bab0(amount_ptr, coords)`. That function reads the tile's
wall health (`+0x10c`: rock and gold 660, gems 100, reinforced 900) and
applies `*amount_ptr` with sign: negative amounts damage the wall with
underflow clamped to zero, non-negative amounts build it back (the repair
direction — record 6 ships +125). The tile pointer arrives in `ecx`; the
callers span the dig/mine/claim family (`0x464d75`, `0x464de4`, `0x48ebed`,
`0x48ee39`, the `0x48f032`..`0x48fd7d` tile-work cluster, `0x4908e1`,
`0x4a9150`, `0x4b2281`).

The dig step proper is `0x48eb10`, action-table entry 1 (the table at
`0x6cf088` holds 80 29-byte entries, installed by `0x48ce30`: entry 1 holds
`0x48eb10`, entry 9 the wall step `0x490890`). The port's table in
`creature_actions.rs` has been checked against all 80 rows of that installer:
every handler pointer, flag, type, sound, duration and id copy agrees, as do
the constant fields (`ThisOffset` 0 at `+0x04`, zero dword at `+0x08`, the
`-1` sentinel at `+0x0c` on handler-less rows and the trailing `+0x1c` byte
1). It gates on the tile being
diggable, pays experience (variable 179's word, shipped 8) before the mode
split, then picks a signed power by ownership: slot 16 (`0x6dd60c`, file
record 9, shipped -130) when the tile-owner word equals `creature+0x28`,
slot 8 (`0x6dd5ec`, record 8, -5000) when it equals the side word
`0x6dd5d0`, slot 17 (`0x6dd610`, record 10, -8) otherwise. (An earlier
reading of this document tied slot 16 to the side word; the branch compares
with `creature+0x28` first and the side word second. Both cells' gameplay
identities stay open — the design-coherent reading is own tile / neutral
ground / enemy tile, but the port does not assert it.) The lift is 12.12:
the slot is shifted `<< 12`, scaled once through `0x42f650`
(`*out = (*this * *factor) >> 12`) with a per-call factor summed by
`0x436980` from creature state, and charged shifted back down. The `+0x36e
== 1` arm (TypeId, see below) multiplies the other way: three times slot 16
lifted `<< 13`, i.e. six times the normal path, with no ownership split.
Possessed creatures (`+0x3e5` 0x80) take their power from `0x48cc60` (see
below), not melee damage. The no-XP wall step `0x490890` charges slot 17
directly with no scaling at all; its predicate `0x44c890` accepts a diggable
tile owned by a non-neutral player whose yield word is zero, and the party
formation job `0xb6` (`0x458610`) issues it to clear a standing spot.

The low setter chain is fourteen verified 13-byte dword-writers covering
slots 4..17 in address order (`0x510924` writes slot 4 `0x6dd5dc`, through
`0x5109cd` writing slot 17 `0x6dd610`), plus two byte-region writers
(`0x5109da` to `0x6dd9d7`, `0x5109e7` to `0x6dd9db`); the applier also has
an id-`0xae` prologue that stores at `0x6dd9d3` before the switch. The
17-dword table at `0x5109f4` holds entries 0..15 for those stubs and the
no-op default at index 16 (`0x5109ec`), and the 0xad-byte table at
`0x510a38` chooses among them from the incoming id: identity for 4..16,
`0x0d` at id `0x88`, `0x0e`/`0x0f` at `0xaf`/`0xb0`, and `0x10` (the
default) everywhere else. The id → slot map is therefore exact: 4..8 →
slots 4..8 (claim 825, attack -140, repair 125, mine -300, dig -5000), 9 →
slot 16 (-130), 10 → slot 17 (-8), 11..15 → slots 9..13 (5, 50, 22, -4000,
-1500), 16 → slot 15 (20000), `0x88` → slot 14 (-20000), `0xae` → the
`0x6dd9d3` byte, `0xaf`/`0xb0` → the two byte-writers (4 and 20), and
every other id returns 1 without storing. That retires the `index = record
id - 4` inference (it holds only because the index table is the identity
over 0..12) and corrects an earlier reading: id 17 is **not** in this chain
— its registry entry is `0x511830` and its file rows are the 44 research
steps — so slot 14 belongs to shipped id `0x88`, not to a (3, 5, 1000)
triple. The three dig slots are ids 8, 9 and 10, which is why the shipped
-5000, -130 and -8 land on the branches `0x48eb10` reads.

The two cached player globals settle the branch names: `0x6dd5d4` is
the Good Player's id and `0x6dd5d0` the Neutral Player's, while
`creature+0x28` is the creature's owner id, so the three branches read
own, neutral and enemy. The port routes Rock work through these slot
powers and the per-creature work factor in ordered digs, burrowing and the
hero tunnelling stand-in. Ordered digs, burrows and imp/rival mining now hold
an action block (`action_id`, `action_bits`, `action_timer`, `action_flags`,
`action_target`). No creature writer sets `+0xdc` and nothing sets bits 1-2
of `+0xf0`, so the dispatcher opens bit 1 at once, skips the countdown and
clears the block on the same call; the AI reissues next tick, one swing per
tick. The possessed factor's runtime source (`Creatures.kwd` `+0xEF8` into
`definition+0x5c6`) and slot 25's writer (`0x51113a`) are recovered below.
The `Level+0x1ed4`
registry, its appliers and its dispatch are now mechanism and semantics, not
inference (below).

The per-call factor is `WorkModifier + WorkEnhancement`. `0x436980` adds
`[creature+0x3ae]` (`WorkModifier`, the name the shipped thing dump prints)
and `[creature+0x3b2]` (`WorkEnhancement`); the other writers of `+0x3ae`
are the level-up gain (definition `+0x797`, filled from `Creatures.kwd` row
`+0xCF2`, which is 0 in all 44 shipped rows) and the Imp-only branch of the
dig step itself, and the constructor `0x47f730` initialises `+0x3ae = 0xCCC`
and `+0x3b2 = 0`. The campaign factor is therefore the constant 0xCCC
(3276, about 0.8 in 12.12), and one unpossessed swing lands
`slot * 0xCCC >> 12` (arithmetic, floor): own-tile -104, neutral -4000,
enemy -7, non-TypeId-1 arm -624. Against rock/gold 660, gems 100 and
reinforced 900, neutral rock breaks in one swing and an enemy reinforced
wall takes 129 — the original's dig pacing is animation-bound for open
ground and damage-bound for walls, which is why the port cannot take the
per-swing amounts without the re-fire gate below. Mine (slot 7, -300)
lands -240 a swing, repair (record 6, +125) +99. The `+0x36e` byte is
`TypeId` in the same dump; value 1 selects the ownership-split arm, and
the constructor calls an extra initialiser (`0x4b7db0`) for exactly that
value, consistent with 1 being the Imp — but the callee is unidentified, so
the Imp reading stays inference.

The re-fire rate is the dispatcher's untimed path, now read verbatim. Entry
`+0x1b` is the duration: all nine paying actions carry 0, and a nonzero
byte takes the timed path (`now - creature+0x3a4 <= duration`, else the
action block clears). Duration 0 with type (`+0x15`, int) 3 runs the tile-
work path: the handler runs until it returns 0, which sets bit 0 of
`creature+0x3ac`; bit 1 then needs the flag byte at `+0x14` nonzero *and*
either `creature+0xdc == 0` or the `+0x3ad` countdown (paced by `+0xf0`
bits 1-2, reloaded to 0xff); only with both bits does the action block
(`+0x38c..+0x3ad`) clear and the AI re-issue. One handler run is one full-
power swing plus one XP grant; the cycle end is gated on the animation
state (`+0xdc`) or its countdown, not on a tick count. (An earlier reading
of this document said the path tests `+0x14 == 0` and clears the block on
the handler's 0 return; the verbatim logic is flag-*nonzero* arms bit 1,
and the clear needs both bits.) The dig handler itself returns 0 while
`0x44c860` still holds and nonzero once the tile is no longer diggable,
setting `+0xf0` bit 3 on the way out.

The installer `0x48ce30` is parsed field by field from its immediates
(entry = `0x6cf088 + id * 0x1d`; `+0x10` echoes the id, confirming the
stride). It writes all **80** entries (ids 0..79, `0x00..0x4f`), ending at
`0x6cf998`. Every entry has a handler slot (empty or a code address),
this-offset 0, sentinel at `+0x0c` (`-1` when there is no handler, 0
otherwise), the id copy, flag (`+0x14`), type (`+0x15` dword, 3 on 36
entries and 0 on 44), sound (`+0x19` word), duration (`+0x1b` byte) and
byte 1 at `+0x1c`. The role column names the handler described below; `-`
means no handler.

| id | handler | role | flag | type | sound | dur |
| --- | --- | --- | --- | --- | --- | --- |
| 0 | none | - | 0 | 3 | 0 | 1 |
| 1 | 0x48eb10 | dig | 5 | 3 | 820 | 0 |
| 2 | 0x48eec0 | mine | 5 | 3 | 265 | 0 |
| 3 | 0x6172d0 | return 0 | 5 | 3 | 0 | 0 |
| 4 | 0x48f1b0 | claim | 13 | 3 | 0 | 0 |
| 5 | 0x48f360 | attack tile | 13 | 3 | 229 | 0 |
| 6 | 0x48f4e0 | attack chain fallback | 13 | 0 | 229 | 0 |
| 7 | 0x48f650 | tile action | 12 | 3 | 0 | 0 |
| 8 | 0x48f7b0 | tile action | 12 | 3 | 268 | 0 |
| 9 | 0x490890 | wall | 5 | 3 | 265 | 0 |
| 10 | 0x48f8e0 | room/tile action | 13 | 3 | 0 | 0 |
| 11 | 0x48fae0 | side-dependent action | 5 | 3 | 215 | 0 |
| 12 | 0x48fe10 | room action | 13 | 3 | 0 | 0 |
| 13 | 0x48ff30 | timer 5 | 5 | 0 | 0 | 0 |
| 14 | 0x48ffa0 | point shot | 6 | 0 | 216 | 0 |
| 15 | 0x4901c0 | aimed/targeted shot | 6 | 0 | 216 | 0 |
| 16 | 0x490550 | cast | 6 | 3 | 216 | 0 |
| 17 | 0x490b10 | thing damage/effect | 5 | 3 | 215 | 0 |
| 18 | 0x4915b0 | selected-thing reaction | 11 | 0 | 0 | 0 |
| 19 | none | - | 4 | 3 | 197 | 0 |
| 20 | none | - | 21 | 0 | 219 | 8 |
| 21 | none | - | 4 | 0 | 219 | 0 |
| 22 | none | - | 24 | 0 | 0 | 0 |
| 23 | none | - | 24 | 0 | 230 | 0 |
| 24 | none | - | 12 | 0 | 206 | 0 |
| 25 | none | - | 9 | 0 | 222 | 4 |
| 26 | none | - | 13 | 0 | 205 | 0 |
| 27 | none | - | 23 | 0 | 212 | 0 |
| 28 | none | - | 23 | 0 | 224 | 0 |
| 29 | none | - | 14 | 0 | 209 | 0 |
| 30 | 0x490980 | thing timer/vtable | 5 | 3 | 211 | 0 |
| 31 | 0x490550 | cast (same as 16) | 6 | 3 | 211 | 0 |
| 32 | 0x490a00 | brain point search | 22 | 3 | 210 | 0 |
| 33 | none | - | 8 | 0 | 202 | 8 |
| 34 | none | - | 9 | 0 | 204 | 8 |
| 35 | none | - | 8 | 0 | 202 | 0 |
| 36 | 0x490e80 | room handler (shared) | 17 | 0 | 0 | 0 |
| 37 | 0x490e80 | room handler (shared) | 25 | 0 | 0 | 0 |
| 38 | 0x490e80 | room handler (shared) | 26 | 0 | 0 | 0 |
| 39 | none | - | 19 | 0 | 225 | 0 |
| 40 | 0x491370 | face thing | 5 | 0 | 215 | 0 |
| 41 | none | - | 9 | 0 | 208 | 0 |
| 42 | none | - | 16 | 0 | 208 | 48 |
| 43 | none | - | 20 | 3 | 0 | 0 |
| 44 | none | - | 31 | 3 | 0 | 0 |
| 45 | 0x48ff50 | delayed thing vtable | 25 | 3 | 230 | 0 |
| 46 | none | - | 35 | 0 | 230 | 0 |
| 47 | none | - | 23 | 0 | 230 | 0 |
| 48 | none | - | 26 | 0 | 230 | 0 |
| 49 | none | - | 30 | 0 | 0 | 0 |
| 50 | 0x4913b0 | flag-gated damage | 23 | 0 | 212 | 0 |
| 51 | none | - | 14 | 0 | 209 | 0 |
| 52 | 0x4913f0 | reaction check | 24 | 0 | 0 | 0 |
| 53 | none | - | 27 | 3 | 0 | 0 |
| 54 | none | - | 32 | 0 | 0 | 0 |
| 55 | none | - | 35 | 0 | 0 | 0 |
| 56 | none | - | 37 | 0 | 0 | 0 |
| 57 | none | - | 28 | 0 | 0 | 0 |
| 58 | none | - | 9 | 0 | 301 | 0 |
| 59 | none | - | 3 | 0 | 0 | 0 |
| 60 | 0x4916f0 | point-rewrite timer | 32 | 3 | 0 | 0 |
| 61 | 0x491750 | timer toggle | 32 | 3 | 0 | 0 |
| 62 | none | - | 7 | 3 | 0 | 0 |
| 63 | none | - | 32 | 3 | 207 | 0 |
| 64 | none | - | 24 | 3 | 0 | 0 |
| 65 | none | - | 14 | 0 | 209 | 0 |
| 66 | none | - | 8 | 0 | 202 | 0 |
| 67 | none | - | 9 | 0 | 222 | 0 |
| 68 | none | - | 20 | 0 | 0 | 0 |
| 69 | none | - | 8 | 0 | 202 | 0 |
| 70 | none | - | 20 | 0 | 0 | 0 |
| 71 | none | - | 20 | 3 | 0 | 0 |
| 72 | none | - | 31 | 3 | 0 | 0 |
| 73 | none | - | 5 | 3 | 0 | 0 |
| 74 | none | - | 9 | 3 | 0 | 0 |
| 75 | none | - | 8 | 3 | 0 | 0 |
| 76 | none | - | 28 | 3 | 0 | 0 |
| 77 | none | - | 37 | 3 | 0 | 0 |
| 78 | none | - | 19 | 3 | 0 | 0 |
| 79 | none | - | 29 | 3 | 0 | 0 |

Thirty entries name a handler slot: **1..18, 30, 31, 32, 36, 37, 38, 40,
45, 50, 52, 60 and 61**. Id 3's `0x6172d0` is a bare `xor eax,eax; ret` in
`.text`; the other 29 are substantive handlers. Id 0 has no handler but type
3, so the dispatcher sets bit 0 without calling anything. Ids 19..29, 33..35,
39, 41..44, 46..49, 51, 53..59 and 62..79 have no handler. Duration is
nonzero only on ids 0 (1), 20 (8), 25 (4), 33 (8), 34 (8) and 42 (48), all
handler-less; the nine XP payers (1, 2, 4, 5, 7, 8,
10, 11 and 12) all have duration 0 and type 3. (The `0x48eec6`-style
addresses cited elsewhere in this document are XP-grant call sites six bytes
inside these handlers, not table entries.)

### Handler behavior

The nine XP granters share the gate-and-settings shape above. **1
(`0x48eb10`)** and **9 (`0x490890`)** are detailed above. **2
(`0x48eec0`)**, **4 (`0x48f1b0`)** and **5 (`0x48f360`)** are the mine,
claim and attack-tile steps:

- **2 (`0x48eec0`)** reads the tile under `creature+0x38c` through level
  vtable `+0x1d4` and requires `0x44c8d0(tile)`: tile owner bits
  `[tile+8] & 0xfff` equal `0x6dd5d0`, terrain `+0x17b` bit 0 set and the
  yield word `+0x185` nonzero. It pays XP and reads the cell's terrain
  definition (cell address `(([game+0x9e6] * y) + x) * 16 +
  [game+0x9ee]`). On terrain whose `+0x17b` has bit 1 set (the shipped
  Gems row) it takes slot 20 (`0x6dd61c`, 25) directly as the gain and
  leaves the tile untouched. Otherwise it sums the work factor with
  `0x436980`, scales slot 7 (`0x6dd5e8`, -300) through `0x42f650`, and
  while possessed (`+0x3e5` bit 0x80) scales that result by
  `0x48cc60(definition, creature)` again. It applies the amount with
  `0x449520`, whose return is the new wall health (`& 0xffff`), and
  computes the gain as `old_health * +0x185 / +0x1ad - new_health *
  +0x185 / +0x1ad` with the cell's pre-call `+6` word as `old_health`.
  It adds the gain to the owner thing's `+0x15a` counter, banks up to the
  creature's level-scaled gold capacity (`definition+0x69c`, direct at
  level 1 and `+0x13b` row / 100 above) into `GoldHeld` through
  `0x483380`, and hands any remainder to `0x449c50(level+0x9da,
  creature+0x1a, remainder)`. When the apply result is zero,
  `[0x74aa3a] == 4` and owner byte `[owner+0x1000] >= 3`, it calls level
  vtable `+0x340` with `word[0x6dda65]` and then `0x485190(creature)`.
  It returns 0 while `0x44c8d0` still holds; when the predicate fails it
  sets `+0xf0` bit 3 and returns 1 unless bit 1 was set.
- **4 (`0x48f1b0`)** gets the tile through `+0x1d4` and requires
  `0x44cb10(tile)`: owner bits `0x6dd5d0`, terrain `+0x1cb` bit 0 set and
  `+0x17b` bit 0 clear. It pays XP, scales slot 4 (`0x6dd5dc`, 825) the
  same way, applies it with `0x449520`, and re-tests `0x44cb10`. While
  the predicate still holds it returns 1; once clear it plays sound
  `0x10b` when tile occupant bits `[tile+2] & 0xfff` are nonzero, else
  `0x10a`, through `[0x74b100]` vtable `+0x20` (audio handle
  `creature+0x2e`, sound bank `owner+0x6e3`, position `creature+0x1a`,
  stored back at `+0x2e`), then sets `+0xf0` bit 3 and returns 1 unless
  bit 1 was set.
- **5 (`0x48f360`)** requires `0x44cb50(tile, creature+0x28)`: owner bits
  differ from `creature+0x28`, terrain `+0x17b` has bits 2 and 5 set and
  bits 0 and 4 clear. It pays XP, scales slot 5 (`0x6dd5e0`, -140) the
  same way, applies it with `0x449520` and re-tests the predicate. It
  returns 0 while the predicate still holds; otherwise it sets `+0xf0` bit
  3 and returns 1 unless bit 1 was set.

The remaining XP granters and the non-XP fallback are:

- **7 (`0x48f650`)** tests `0x44c910(tile, owner)`, pays XP, scales slot 10
  (`0x6dd5f4`, 50) through `0x436980`/`0x42f650` and applies it with
  `0x449520`; it plays sound `0x33d` once the finish bits are armed.
  **8 (`0x48f7b0`)** does the same with `0x44cc20` and slot 11
  (`0x6dd5f8`, 22).
- **10 (`0x48f8e0`)** tests `0x44cb90` and pays XP, then chooses slot 14
  (`0x6dd604`, -20000) when the tile owner word (`[tile+8] & 0xfff`) equals
  the side word `0x6dd5d0`, otherwise slot 12 (`0x6dd5fc`, -4000). It scales
  the chosen slot and calls `0x4da440(room, &amount, owner)`, re-checking the
  room's `+0x1d` word; if it changed it calls `0x44e4a0` then `0x4bbc40`.
- **11 (`0x48fae0`)** compares the creature owner with `0x6dd5d4`. The
  equal arm pays XP and applies slot 13 (`0x6dd600`, -1500) tenfold without
  work scaling; the other arm scales slot 13 normally. Both wrap the
  application (`0x449520`) in level grid calls `0x4e5620`/`0x4e5790`,
  require the room-definition bit `+0x43d & 0x80`, and queue messages
  `0x21`/`0x22` when the room count from `0x4bc050` decreases.
- **12 (`0x48fe10`)** requires a populated tile, pays XP, takes the room
  via `0x44e4c0`, tests `0x4dbda0(room, owner)`, scales slot 15
  (`0x6dd608`, 20000) and applies it with `0x4da440`; the test is repeated
  after applying.
- **6 (`0x48f4e0`)** grants no XP. It tests `0x44cb50` and applies slot 5
  (`0x6dd5e0`, -140) scaled like attack; when the tile predicate fails it
  walks the tile's linked thing list (`0x44db30`) and damages class-3 and
  class-4 things by `-thing[+0x40]` through `0x4a98b0`. It always returns 0.
- **9 (`0x490890`)** is the direct, unscaled slot 17 wall step. Its gate is
  `0x44c890`: tile owner bits differ from the neutral word `0x6dd5d0`, the
  terrain `+0x17b` bit 0 is set, and the yield word `+0x185` is zero — a
  yieldless diggable wall owned by a player, not a seam. That is why it sits
  beside dig (`0x48eb10`): job `0xb6` (`0x458610`) uses action 9 to carve a
  party member's standing spot through such a wall, so this step pays no XP
  and always charges fixed slot 17 (`-8`) instead of dig's ownership split.
  When the wall finally clears (`0x449520` returns zero) and the tile owner
  differs from `creature+0x28`, it queues message `0x0b` to that owner at
  the action point and calls `0x4bdae0` with `0x38` on `creature+0x2a` and
  `0x39` on the owner thing, then `0x485190(creature)`; it returns 0. If the
  predicate is false it sets `+0xf0` bit 3 and returns 1 unless bits 1-2
  are set.

The remaining handlers split into timers/state flips, target resolvers and
one shared room handler:

- **13** returns 1 while `now <= stamp + 5`. **45 (`0x48ff50`)** returns 1
  while `now <= stamp + 8`; past that it resolves thing id
  `creature+0x398` (requiring nonzero table byte `0x6d85c8[id]`), requires
  class 2 (`+0x12 == 2`), calls its vtable `+0x20`, and returns 0 whether
  or not the call ran. **60 (`0x4916f0`)** returns 1 while
  `now <= stamp + 3`; otherwise it clears bit 0 of `+0xf2`, calls
  `0x4ac0d0(creature, &creature+0x38c)`, copies the three dwords it wrote
  at `creature+0x38c` to `creature+0xf5`, and returns 0. **61
  (`0x491750`)** returns 1 while `now <= stamp + 1`; past that it clears
  then sets bit 0 of `+0xf2` (an unconditional set, not a toggle) and
  returns 0.
- **14 (`0x48ffa0`)** and **15 (`0x4901c0`)** first fetch the selected
  19-byte player spell row with `0x48c160(player=creature+0x36f,
  slot=creature+0x398)` and walk `player+0x789` rows at `player+0x5e1`.
  Every row whose spell id (`+0`) matches the selected row mirrors its
  `+0x12` bit 0 into bit 10 (`0x400`) of `creature+0x3e9` (clear, then
  OR). Unless `+0x3e5` bit 7 (`0x80`) is set, both return 1 while
  `now <= creature+0x3a4 + row[+2]`; that dword is the cooldown. They
  then check spell presence through game vtable `+0xe4`, fetch the
  70-byte spell record through `+0xe8`, and read shot type
  `record+0x44`. The muzzle point is `creature+0x1a` plus the row's
  offsets `+6/+0xa` rotated by facing `creature+0xf3` with trig tables
  `0x6b59e8`/`0x6b61e8`, plus z `row+0xe`;
  `0x4ae830(level+8, shot type, creature+0x28, &pos, &facing, &out, 1)`
  spawns the shot. Both store `record+0x1f`/`+0x23` in
  `shot+0x13c`/`+0x140`, play audio through vtable `+0x20` with audio
  handle `creature+0x2e`, shot definition `+0x72` and `record+0x3f`,
  and store the returned handle at `creature+0x2e`.
- **14** then writes caster id (`creature+4`) to `shot+0x144`, calls
  `0x4a2820(shot, creature+0x38c)`, then calls `0x4a2890` with the same
  point, writes the caster id to `shot+0x16c`, and returns 0.
  `0x4a2820` copies the point to `shot+0x130` and, when table
  `0x6c9158[shot+0x12a]` is nonzero, calls `0x42e9c0` on that entry
  and the point. `0x4a2890` derives an aim vector from `shot+0x1a` and
  the point (`0x6500d4`/`0x650060`, shot definition `+0x4b`, trig
  tables), passes it to `0x4a2a00`, and updates `shot+0x101`/`+0xf3`.
- **15** wraps in SEH, sets `shot+0x150=1` when `+0x3e5` bit 7 is set,
  `shot+0x164=1` when bit 31 is set, and sets `shot+0x144` to the
  caster id. If `record+0x44 == 0x1e`, it treats `creature+0x39c` as a
  thing id, requires nonzero thing-table byte `0x6d85c8[id]` and class
  `+0x12 == 0`, writes that id to `shot+0x146`, calls
  `0x4a2820(shot, thing+0x1a)`, and returns 0. Otherwise it treats
  `creature+0x39c` as an angle, scales the shot-definition `+0x4b`
  word shifted left 4 through the trig tables, calls shot vtable
  `+0x68` and adds `0x400` to the local z when it returns true, writes
  `creature+0x3a0`
  to `shot+0x154`, copies the spawn point to `shot+0x158..+0x160`,
  restores the saved facing in `shot+0x101`/`+0xf3`, then runs the same
  `0x4a2820`/`0x4a2890` tail with `creature+0x38c` before returning 0.
- **17 (`0x490b10`)** mirrors owner-definition bit 29 (`owner+0x686`)
  into bit 10 of `+0x3e9`. Unless `+0x3e5` bit 7 is set, it returns 1
  while `now <= stamp + owner[+0x5ca] - 1`. It then resolves thing id
  `creature+0x398` (nonzero table byte), skips `+0x16 == 2`, calls
  `0x48ca70(owner, creature)` and negates the result as the damage
  amount, calls the target's vtable `+0x34`, and exits with 0 when that
  returns zero. For class 0 it checks target invulnerability word
  `+0x444 == 0`; when owner-definition bit 14 (`0x4000`) and matching
  owner words (`+0x28`) hold, it calls `0x487400(creature)`, queues
  message `0xef`, clears bit 5 (`0x20`) of target `+0x3e5`, calls
  target vtable `+0x20`, and returns 0. Otherwise it passes a per-class
  definition byte (classes 0, 2, 3, 4) through `0x491410` and, when the
  amount is nonzero, damages the target with `0x4a98b0`; a creature with
  `+0x36e == 0x13` hitting class 0 sets target `+0x3e9` bit 2 around
  the damage and clears it after. It calls `0x488160` in the bit-14
  same-owner class-0 path when `0x48c0d0(owner) == 0x1c`, queues `0xec`
  when the target's vtable `+0x28` is nonzero, and plays sound `0xdb`
  using owner sound bank `owner+0x6e3`.
- **18 (`0x4915b0`)** reads the selected thing from level vtable `+0x264`,
  requires its `+0x1bf` byte to resolve (via `0x4b3560`, minus 1) to this
  creature's id, then runs the `0x48e690`/`0x436960` two-stat test. It
  plays sound through owner sound bank `owner+0x6e3` when the owner
  definition's bit 0 is clear or its bit 8 is set: `0xc9` when
  `20 / period <= creature+0x2cb - now`, else `0xcc`, storing the
  handle at `creature+0x2e`. It always returns 1.
- **30 (`0x490980`)** waits on `now <= stamp + owner[+0x5ca] - 1`, then
  requires nonzero thing id `creature+0x398`; it rejects `+0x16 == 2`,
  calls vtable `+0x34` (exiting 0 if that fails), and if class (`+0x12`)
  is 2 calls `0x495fd0(thing, 0x12)`, returning 0.
- **32 (`0x490a00`)** waits the same owner delay, requires
  `0x472f30(brain+0x24d)` to be 5, takes `brain+0xa9/+0xad` with z 0 as
  a point for level vtable `+0x200`, resolves the tile through vtable
  `+0x1d4`, and walks its thing chain (`+0xc`) until a class-2 thing
  has species byte `+0x12b == 0x0f`. It plays sound `0x112` through the
  found thing's sound bank (`thing+0x12c` -> class `+0x10e`) at its
  position and stores the handle at `thing+0x2e`. It returns 1 when bit
  1 of `creature+0xf0` is clear.
- **36, 37 and 38 (`0x490e80`)** share one room handler. It gets the
  tile under the creature through level vtable `+0x1d4`, requires its
  owner bits (`[tile+2] & 0xfff`) nonzero, takes the room thing through
  `0x44e4c0`, requires `0x4e6d60(room) == 1`, and requires the room's
  centre tile (room thing +0x1a through vtable `+0x1d4`) to equal that
  tile. When the tile owner bits (`[tile+8] & 0xfff`) differ from
  creature side `creature+0x28`, it queues message `0x32` through
  `0x4ba8e0(level+0x2de4, 0x32, side, 0, 0, 1)`. It then branches on
  `0x44cc60(room)` and species `room+0x12b`:
  - `0x44cc60` zero: only species 8 continues. It tests `0x44c330` id
    `0x3f`, then id `0x3e`, each with a point output. A true test plays
    sound `0xfb` (when global `0x749804 == 1`); when creature health
    `+0x68` lies in `[0x3a0, 0x460)` and `now % period == 0`, it posts
    message `0x117` (id `0x3f`) or `0x112` (id `0x3e`) through level
    vtable `+0x388` and plays sound `0x31c`/`0x31b`; otherwise it
    returns 1 immediately.
  - `0x44cc60` nonzero: species 8 calls `0x495fd0(room, 0x1e)` and
    plays sound `0xcf` (when global `0x749804 == 1`), then returns 1.
    Species `0x3d` uses elapsed `now - stamp - 1`: when divisible by
    `6 * period`, it sets room `+0x91` bit 7 and, if `creature+0x4c0`
    is `0xff`, plays sounds `0xfb` and `0x156`; it then advances the
    level LCG at `game+0x15a0` (`* 0x19660d + 0x3c6ef35f`, rotate right
    13), divides by 6 (or 1 when owner player `+0x87c` bit 0 is set),
    writes the remainder to `creature+0x4c0`, and sets bit 10 (`0x400`)
    of `creature+0x3e5`. When the elapsed stamp is divisible by
    `3 * period`, it clears `creature+0x4c0` to `0xff`, clears room
    `+0x91` bit 7, and sets the same bit 10. Either way it returns 1.
    Other species return 1 immediately.
  - The failure exit calls `0x486cf0(creature)` first. It clears the
    action block (`creature+0x38c` through `+0x3ad`) only when the old
    action id has a nonzero descriptor `+0x1c` byte and was neither 0
    nor `0x15`; an old id of 0 or `0x15` returns 1 without clearing.
- **40 (`0x491370`)** resolves thing id `creature+0x398` (requiring
  nonzero table byte), and when class `+0x12` is 0, turns toward
  `thing+0x1a` via `0x4a96b0`; it always returns 1.
- **50 (`0x4913b0`)** tests bit 13 (`0x2000`) of `+0x3e5`; if clear it
  returns 0, otherwise it calls `0x4a98b0` on the creature itself with
  amount `word[0x6dd97e] / period` (integer division), owner side
  `creature+0x28`, and a zero argument, then returns 1.
- **52 (`0x4913f0`)** sets `+0xf0` bit 3 and returns 1 iff `creature+0x25d`
  is `0xfc`.

### Remaining unrecovered creature action handlers

The table has 80 entries; 30 name a handler address and 50 name none. The
50 handler-less ids — 19..29, 33..35, 39, 41..44, 46..49, 51, 53..59 and
62..79 — run no table code. Several are still issued from message, spawner
or think paths (see "Who issues creature action ids 14–18 and 45–61"
below for 46, 47, 49, 51 and 53..59), so any effects they have live outside
this per-tick table and are not documented here. Id 3's `0x6172d0` is a
bare `xor eax,eax; ret`; id 0 has no handler and type 3, so the dispatcher
only sets bit 0.

Among the 29 substantive handlers, the per-tick paths in this section cover
1, 2, 4..15, 16/31 (in the cast section above), 17..18, 30, 32, 36..38,
40, 45, 50, 52, 60 and 61. Still open:

- The **possessed dig factor** source at `creature+0x5c6`
  is unrecovered (`0x48cc60` reads it, shipped rows leave it zero); **slot
  25** (`0x6dd630`) has no writer; the **`[0x749814]`** cell guarding the
  early portal branch has no writer in the image; and the **global pool
  array `0x74aba6`** has no located population (see the portal roster
  section).

### Who issues creature action ids 14–18 and 45–61

Direct calls to the four action starters `0x48e430`, `0x48e6b0`,
`0x48e700` and `0x48e760` were scanned across `.text`; computed ids
resolve to 1, 27, 35, 41, `0x45`/`0x46` and `0x47..0x4e`, none in this
set. Ids **14, 48, 51 and 58 have no issuer** in the shipped image.

- **15, 16, 17** come from the possessed-command click handler
  `0x5083e0` (command `0x1a` in table `0x696d4c`). Slot values 0..2 run
  its cast path; slot 3 adds a follower and bit `0x8000000` runs its
  attack branch. Its no-target branch builds an angle point and starts 15
  at `0x508efd` unless shot type `record+0x44` is `0x1e`, which skips the
  start. With a picker target it starts 16 at `0x508e23`; its attack branch
  starts 17 at `0x508917`.
  The `spFighting` attack routine `0x45e2f0` also starts 16 (job `0x10`)
  at `0x45ee6c`/`0x45f324` and 17 (job `0x11`) at `0x45f3e5`.
- **18** has one site, `0x46da5f` in message `4e` (`0x46da30`), when
  no action other than `0x15` is active; see the `4e` bullet above.
- **45** has one site, `0x470403` in message `ed` (`0x470290`): the
  later-think class-9 hit whose LCG roll is divisible by 3 starts it
  with the hit thing id in the slot field (handler 45 reads `+0x398`).
- **46** starts at `0x46faf6` (`e4`, `0x46fae0`), `0x46ff95` (`ea`,
  `0x46ff80`) and `0x4704d6` (`ef`, `0x470480`, skipped when action
  `0x2f` is already active); each plays event `0x12c`.
- **47** starts at `0x46fd14` in `e6` (`0x46fc20`) think 1, then sets
  facing `0x400`, effects, and `+0xf0` bit 3. **59** starts at
  `0x46fa36` in `e3` (`0x46f8e0`) think 1, with event `0x7e`, audio
  `0x32d`, effects, and toggling `+0xf2` bit 0.
- **49** starts at `0x4d2040` in the portal arrival spawner
  `0x4d1de0` (called from `0x4d1a28` and `0x4d1d84`) on the new
  creature `edi` at its position. It sets facing `0x400`, posts `0xbe`,
  clears `+0x95`/`+0x97`, sets `+0x99=0x1000`, and copies the source
  portal thing id `+0x4` to `+0x4de`.
- **50** starts at `0x481ac6` in the per-creature update `0x480e40`
  (creature vtable slot `+0x14`), only when possessed bit 7 and bit 13
  of `+0x3e5` are set and the current action id is not `0x32`.
- **52** starts at `0x47ba22` in message `ce` (`0x47b9e0`), which
  plays sound `0xc7`, starts it, then posts `0xfc`; and at `0x489785`
  in the shared helper `0x489760` (callers `0x46d859`, `0x497df6`,
  `0x4a621e`, `0x4a6544`), which starts it for `0xfc`/`0xfd` then
  raises condition 15.
- **53** starts at `0x47bb88` in message `fc`'s failed type-`0x65`
  creation path, at `0x47bd72` in helper `0x47bd50` called at
  `0x4842a6` from the `0x484208` damage tail (`0xce`/`0xfc` messages;
  only when current message is `0xfc` and `+0xf0` bits 1–2 are set),
  and at `0x47bf92` in message `104` (`0x47bf40`); each posts `0xfe`
  (or `0x105` for `104`).
- **54** starts at `0x47063d` in `ff` (`0x4705b0`) and `0x47074b` in
  `103` (`0x4706c0`), after target validation/line-of-sight.
- **55** starts at `0x4603e9` in special attack helper `0x4602c0`
  (kind-22 block nibble `0xf`) and `0x460496` in `100` (`0x460410`),
  using `0x48e760` at the creature position after posting `0x101`.
- **56** starts at `0x44f56c` in `8f` (`0x44f3a0`) after permission
  `0x25`, then posts `0x90`. **57** starts at `0x44f7a6` in `95`
  (`0x44f750`) after permission `0x1c` at the current position; without
  it permission 8 starts action `0x23` instead.
- **60** starts at `0x463aeb` in the point/message helper `0x463940`
  (brain, `&pt`, msg, radius, flag). The helper scans the player's three
  spell slots: a record with `+0x27` bit `0x20` is selected and, when
  flag is zero, the point is more than two tiles away in x or y,
  `0x46e3f0` succeeds, and message 1 posts, it calls `0x4860d0`/
  `0x486040`, stamps the per-slot clock `+0x41a+4*slot`, and
  starts 60 at that point; success then posts `0x33` and plays `0x141`
  and audio `0x343`. Records with bit `0x40` are applied immediately
  through `0x485010` and stamp the same per-slot clock while the scan
  continues.
- **61** starts at `0x463bc5` in message `33` (`0x463b90`) when no
  action other than `0x15` is active; on success it posts `0x34` and
  plays `0x142`/`0x342`.

The `Level+0x1ed4` fill is mechanism and semantics, not inference. The
initialiser at `0x50e860` (ending `0x510714`) writes straight-line
immediates into 20-byte records `[key, applier, arg, pad, pad]` from
`0x6974c8`: the key is the record's first dword, the applier the second,
and `arg` is zero on every record (a single `xor` zeroes it up front); a
record with all five dwords zero terminates the block. There are **206**
records, keys 1..0xef with gaps, and the earlier count of 158 under a
`[applier, 0, 0, 0, key]` layout came from a disassembly window that stopped
at `0x50f000`, while starting four bytes late also shifted every
key/pointer pairing by one record. The level loader `0x507640` zeroes two
tables then copies each record's four payload
dwords to `level + 0x1ed4 + key * 0x10`, so the key *is* the slot index,
and the `0x1684` sibling is filled the same way by its own 26-record
registrar near `0x505a40` (first key `0x2b`, stored in the image, then 1,
`0x28`..`0x3c`, `0x7d` and above; appliers `0x5066e0`..`0x507500`).

At runtime `0x515170` reads the id from the command's `+0x10`, rejects ids
`>= 0xf1`, and calls `slot[0]` with `ecx = level + slot[1]` and the command
on the stack; the sibling `0x503000` does the same against `+0x1684` for ids
below `0x85`. Each applier re-reads the id at `+0x10` and the value at
`+0x14` and routes on that id itself, ignoring the `ecx` it is handed, so
the table is a presence filter rather than a router.

Routing over all 206 keys: 1 → `0x510720` and 2 → `0x5107c0` (thing-list
walkers); 3 → `0x510af0`; 4..0x10, `0x88` and `0xae`..`0xb0` → `0x5108e0`;
`0x11` → `0x511830`; `0x2b` → `0x511860`; `0x3d`..`0x40` → `0x511940`;
`0x41` → `0x511960`; `0x42` → `0x5119b0`; `0x4d` → `0x511a30`;
`0xe0` → `0x511990`; and the remaining 177 → `0x510af0`.

The two appliers that mattered are no longer open. `0x5108e0` is the low
setter chain's front end: it returns 1 without storing unless the id is one
of its seventeen, stores id `0xae` at `0x6dd9d3` before the switch, and
otherwise selects a 13-byte stub from the 17-entry `0x5109f4` table using
the 0xad-byte index table at `0x510a38`. `0x510af0` is the setting-block
dispatcher: `id - 3` indexes the 0xed-entry `0x511478` table (ids 3..0xef)
and the stubs write the dword slots from `0x6dd5d8` plus the `u16`/`u8`
cells in `0x6dd92b`..`0x6dda71` — id 3 → `0x6dd5d8`, 18 → `0x6dd614`,
19 → `0x6dd618`; id 25 stores slot 26 (`0x6dd634`). Slot 25 (`0x6dd630`),
the Heart's Increase Gold capacity, is written by variable 178's stub
`0x51113a` instead. Both appliers read the command, store, and return 1;
neither consults the level object.

The possessed arm multiplies the truncated first result by what `0x48cc60`
returns. That function builds a level-table-scaled melee factor (level
`+0x351`/`+0x460` through `0x436980`/`0x43ab00` starting from 0x1000) and
ends with `*out = local * ([creature+0x5c6] << 12) >> 12`, returning
`*out >> 12`. The runtime source of `definition+0x5c6` is shipped data:
`0x55f5c2` copies `Creatures.kwd` record `+0xEF8` into settings `+0x12e8`
behind presence `+0x1b4`, and `0x48b566` computes `(record * cadence) >> 12`
into definition `+0x5c6`. With the shipped cadence 4 every one of the 44
rows is nonzero; the Keeper kinds are Imp 4, Goblin 5, Skeleton 5, Warlock
9, Dark Elf 8, Mistress 7, Troll 5, Salamander 5, Vampire 10, Bile Demon
14, Black Knight 6, Dark Angel 7 and Horny 6. The port stores that factor
per creature (`possessed_work_factor`), initialized from the kind's shipped
value, and applies it to possessed dig and mine work.

The work-bonus gate around `creature+0x2bb` is now recovered. `0x481b20`
selects between the two flags by definition `+0x686` bit 0, loaded by
`0x48ba92` from `Creatures.kwd` record `+0xEFC` behind presence `+0x25c`;
only Imp and Dwarf have bit 0 set in the shipped 44 rows. The same word's
bits 9 and 17 gate Turncoat and Chicken immunity (see the spell section).
The byte `creature+0x2ea` is read at `0x481b03`, but an exhaustive scan
finds no writer in the executable, so it stays zero. The dword
`creature+0x2bb` is written only at `0x4de1ff` and `0x4de214` inside
`0x4ddf30(creature, mode)`'s mode-0 path. That path first returns
untouched when word `creature+0x3f1` (`CasinoBigWinnerGameTickRemaining`)
is nonzero. It
resolves the room descriptor from the tile, looks up the 0x29-byte table
row at `0x693d37 + kind * 0x29`, and reads the row's `+0x19` use action
and `+0x25` permission id. A Torture Chamber row also runs `0x4e6d60`.
Nonzero shipped permissions are Hatchery 2, Library 3, Training Room 4,
Workshop 5, Guard Room 6, Torture Chamber 7, Temple 8, Casino 9 and
Prison 22; Treasury, Lair, Heart, Bridges, Graveyard and Combat Pit are
zero.

Good and Neutral owners (`0x6dd5d4` and `0x6dd5d0`) skip the permission
check. Every other owner calls `0x48c1f0(definition, row+0x25)`, which
returns false for a zero argument and otherwise scans the four-byte list
at `definition+0x66e` (count `definition+0x78e`) for a matching byte; a
hit returns 0 without touching `+0x2bb`. `0x48bddd` fills that list from
the low bytes of `Creatures.kwd` record `+0xE74`, `+0xE78`, `+0x14E1`
and `+0x14E5`, which the filler `0x55fd1a`/`0x55fd47` copies through
settings `+0x1264..` with presence `+0x2b4..`. In every shipped row the
last two dwords are `0xF0000000` and `0x4C00E872`, so their low bytes are
0 and 0x72 and never match a room permission. The effective first two
bytes for the Keeper kinds are Imp `[0,0]`, Goblin `[3,5]`, Skeleton
`[5,3]`, Warlock `[5,0]`, Dark Elf `[3,5]`, Mistress `[3,5]`, Troll
`[3,0]`, Salamander `[3,5]`, Vampire `[5,0]`, Bile Demon `[3,0]`,
Black Knight `[5,3]`, Dark Angel `[5,9]` and Horny `[0,0]`; the hero
rows repeat the same groups and every unique row is `[0,0]`.

If the gate lets the path continue, it posts message 1 and the row's
`+0x19` action through `0x483240(creature, id)`, which calls
`0x471c10(creature+0x24d, id, 0)`. The action post's result gates the
write: only when it returns nonzero does the code store row `+0x25` at
`0x4de1ff` (or zero at `0x4de214` when the row lookup failed) and return
1. The port models the `+0x3f1`, owner and permission-list gates in
`Creature::refresh_room_work_bonus`, exposes the room permission via
`RoomKind::work_bonus_permission`, the definition list via
`CreatureKind::work_bonus_permissions` and the use action via
`RoomKind::use_action`; it dispatches message 1, the action and the
no-action `0xf7` through the recovered 270-row table and `0x471c10` rules
in `freedkii_core::message`, where the action post's acceptance now gates
the write. `MessageBrain::think` advances the think count like `0x471e90`,
and `Creature::post_message_at` runs the recovered room-member enter/leave
bodies: states 4, 5, 11, 12, 13, 14, 15, 16, 17 and 31 set
`Creature.room_member`, leave clears it, state 16 sets `combat_pit_fighter`
and state 31 clears it. The room-work flag now checks that membership. The
five recovered kind-0 room-presence handlers (`63`, `6b`, `71`, `8a`, `97`)
post their follow-up messages after the grace think through
`Creature::run_room_presence_handler_at`. The simple kind-0/26 handlers also
include `fb`'s counter at `brain+0x7e`, which returns 1 for the first 30
calls and clears movement mode 0 on the 31st (both creature and hero).
The kind-0 `d2`, `f2`, `f7`, `d4`, `ff` and `103` handlers now run from
the creature and hero loops as described above. The remaining
per-message handler bodies that join the job and room-object managers
are still unported.

No creature animation timer is produced: no shipped instruction writes
`creature+0xdc` for a creature or bits 1-2 of `+0xf0`, so the dispatcher's
untimed type-3 arm clears the action on the same call (`+0xdc == 0` opens
bit 1, `+0xf0 & 6 == 0` skips the countdown) and the AI reissues per tick.
