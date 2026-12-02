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

`DKII.exe` and `DKII.icd` are the same size; `icd` is the SafeDisc image and
`Crack/` contains a replacement executable. FreeDKII does not use either
binary at runtime — it only uses the data.

## The playable slice

`freedkii play` is a complete twenty-level campaign built on the deterministic
core in `crates/freedkii-core`. Its shape is the original's — imps dig and bank
gold, a hidden portal is claimed and brings creatures according to the rooms
you build, rooms give income, healing, research or defence, the Keeper summons
creatures and casts spells, heroes arrive in waves at a gate, and the final
wave carries the realm's Portal Gem guardian. Kill the guardian and Horny
claims the Gem; twenty Gems complete the campaign. Creature health, melee
damage and payday wages are now the shipped values (see "Recovered: creature
record fields" below); wave pacing, hero statistics, room costs, spell costs
and research tiers remain FreeDKII's own.

What is implemented and verified:

- a 40x24 map per level, generated deterministically from the seed and level:
  a starting hall, an L-shaped corridor to the gate and six diggable seams;
- digging, mining (40 gold per tile, 130 for gems) and claiming;
- 13 rooms, all with real effects: treasury and casino income, lair healing,
  training and combat pits, hatchery food capacity and starvation, library
  research, guard-room damage bonus, workshop-gated traps and doors, temple
  heart healing and resurrection, prison capture and conversion, graveyard and
  torture-chamber prerequisites;
- 13 creature types with distinct hit points, damage, range, speed, mana cost
  and research tier; shipped health/damage/pay values; experience and levelling
  to 10; a claimed portal that attracts them according to the rooms built, and
  drop-stun for every non-imp;
- a Portal Gem guardian in the last wave of every realm, with Horny claiming
  the Gem on the guardian's death; twenty realms named in the original order;
- 11 Keeper spells, including single-target, area, transformation, conversion
  and gold-generation effects;
- 6 traps and 3 doors; heroes break doors down when they are the only route to
  the heart;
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

## Verified: payload kinds

| Signature | Kind | Seen in |
| --- | --- | --- |
| `\x89PNG\r\n\x1a\n` | complete PNG image | `Frontend`, `EngineTextures`, `Sprite` |
| `PSFB` | Bullfrog sprite sheet (`.spr`) | `Sprite` |
| name ends in `.kmf` | mesh; payload headers are **not** uniform, so the name is the only reliable classifier | `Meshes` |
| printable ASCII | text (camera path notes) | `Paths` |

Measured over `EngineTextures.WAD`: 102 PNG, 27 other. Over `Meshes.WAD`:
1,950 `.kmf`, of which only the `G_*-Torture` family shares a 12-byte
`10 FB 00 00` prefix — an early assumption that this was the mesh signature was
wrong and was removed after measuring all 1,950 entries.

`EngineTextures.WAD` is predominantly PNG, which means the original did not
need a custom texture codec for those: any PNG-capable renderer can load them.
That is the single most important fact for the port's renderer plan.

## Verified: `.kwd` rule table format

`Data/editor` holds ten fixed-stride tables that the editor and the game both
read. Format, recovered from the shipped files and checked on all ten:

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
| `Effects.kwd` | 363 | 246 | `Explosion` |

Cross-checks that make this more than a fit: record strides divide the payload
exactly with zero remainder in every table; the first record of every table is
the entity the editor lists first; `Creatures.kwd` record 1 is
`Prince Tristran`, record 9 is `Troll`, and `KeeperSpells.kwd` records 0-3 are
`Sight Of Evil`, `Possession`, `Call To Arms`, `Create Imp` — all at exactly
`56 + index * stride`. `GlobalVariables.kwd` is *not* fixed-stride (its stored
size disagrees with its length) and `freedkii-kwd` rejects it rather than
mis-parsing it.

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

Every one of the thirteen matches; no other offset pair does. The game stores
fixed-point tenths, so the vampire's 67 appears as 66.6 and the bile demon's 53
as 52.5 — the original's own truncation, not a transcription error.

`freedkii tables Data/editor --creatures` reads and prints these fields from the
user's copy, and `freedkii-core` uses the recovered health and damage values
for all thirteen Keeper creatures (`CreatureKind::base_hp`, `base_damage`,
`pay`). Movement speed was not recovered; it remains an abstraction.

## Verified: the game's own rule tables

`Data/editor/*.kwd` are the editor's entity tables and contain the names and
GUI asset paths of every creature, room, door, spell, object and effect
(`Treasury`, `ROOM_TREASURE`, `gui\rooms\treasury`, `CREATURE_BILE_DEMON`,
`Bile_Demon-Walk`, …). `Data/editor/maps/` holds 337 files covering the
shipped levels (`*.kwd` level metadata, `*Map.kld` tiles, `*Things.kld`,
`*Players.kld`, `*Triggers.kld`, `*Variables.kld`).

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

Heroes in FreeDKII cannot dig, while the original expects imps to open the
route to the hero gate. When a loaded gate is sealed in rock the loader carves
**the cheapest corridor** (fewest rock tiles, weighted shortest path) from the
gate to the heart, so no shipped map is unwinnable. This adaptation is the one
place the loaded level differs from the shipped bytes.

`freedkii-level` exposes the parser, the terrain-name table, the code-to-tile
mapping, level lookup (case-insensitive, first part of split missions such as
`Level6a` and `level11A`) and the world construction. `DK2_DATA` enables two
real-install tests: one parses every shipped map and checks the perimeter
invariant, the other loads all twenty campaign levels and flood-fills from the
gate to the heart the way a hero walks.

## Open questions

1. Meaning of the `0x4C` header word and of entry `group`/`hash`.
2. `PSFB` palette. The frame table and RLE are decoded; the retail install does
   not ship the palette used by these legacy sheets, so exported colours are an
   approximation.
3. `.kmf` mesh layout (vertex format, skinning, animation tracks).
4. `.kwd` binary record layout (fixed-size strings visible; creature
   health/damage/pay mapped, the remaining fields not yet mapped). The `.kld`
   terrain layer is decoded; its `Things`, `Players`, `Triggers` and
   `Variables` layers are not, so placed creatures, starting gold and scripted
   events are not yet read (the heart, portals, gates, rooms and seams come
   from the terrain layer).
5. `.sdt` sound bank tables (offset arrays) and the `.map` sound mapping files,
   which carry a 16-byte GUID (`{E9612C01-31D0-11D2-B409-00A0C993F203}`).
6. `DKII.exe` import table and subsystem layout — not yet inspected. This is
   the next RE task and the source of the real simulation constants.
7. Whether the original used Miles Sound System for `.sdt` playback; the
   install ships `SFMAN32.DLL`, `QMIXER.DLL` and `dplayerx.dll`.

## Milestones

- **M0 (done)** — workspace builds on any Unix; verified WAD reader; verifiable
  install inspection (`freedkii inspect`); deterministic core; tests.
- **M0.5 (done)** — a complete playable game: a twenty-level campaign with a
  guardian-held Portal Gem in every realm, digging and mining, gold and mana
  economies, claimable portals and room-based creature attraction, 13 rooms,
  13 creatures, 11 spells, traps, doors, prisoners, levelling, save/load,
  difficulty, scoring, army carry-over, a native isometric GUI, a PNG renderer,
  truecolour terminal tiles, synthesised audio, scripted replays, and tests
  that pin the winning, losing and every-level paths.
- **M1 (partly done)** — the native isometric GUI (camera pan/zoom, circular
  minimap, four DK2-style tabs, original PNG panel icons) works; `PSFB` frame
  tables and RLE are decoded by `wad sprites`; `.kmf` meshes, the `PSFB`
  palette and original frontend screens are still open.
- **M2 (partly done)** — the `*.kld` terrain layer is decoded and the twenty
  campaign levels are playable on the original maps; the placed-object layers
  (`Things`, `Players`, `Triggers`) and the original tile art are still open.
- **M3 (partly done)** — creature health, damage and pay recovered from the
  `.kwd` records and used by the core; room costs, spell costs, mana rates,
  movement speed and hero statistics are still FreeDKII's own. Replace every
  remaining placeholder constant.
- **M4 (partly done)** — creatures have hunger and fatigue, choose eat, sleep
  and training jobs, can be possessed and moved directly, slapped, picked up
  and dropped with the original's drop-stun; portals attract them from built
  rooms, every payday charges the shipped wages, unpaid morale drives creatures
  away, and each realm ends when its guardian's Portal Gem is claimed. Full job
  priorities, the complete 20-realm map set and real combat pacing are still
  open.
- **M5** — decode the original `.sdt` sound banks and music, movies (204 MB in
  `Data/Movies`), editor compatibility. (Procedural audio and save/load already
  work; reading the original's saves is still open.)

A full behaviour-identical clone is a multi-year project of the scale of
KeeperFX. M0, M0.5 and part of M3 give a verified data foundation and a playable
game to grow the real rules into; the remaining tuning constants, original
art/sound decoding and creature AI are still ahead.

## Legal

FreeDKII contains no Dungeon Keeper II code or assets and does not
redistribute them. It reads a data directory supplied by the user from their
own licensed copy. Dungeon Keeper is a trademark of Electronic Arts; the
original game remains their copyright.
