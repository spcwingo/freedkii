# FreeDKII

A portable, from-scratch reimplementation of **Dungeon Keeper II**
(Bullfrog / EA, 1999) for Linux, macOS and the BSDs, in Rust.

FreeDKII ships no game code or assets. It reads the data directory from your
own copy of the game, and it runs as a self-contained game with a native
window, a terminal front end, and the game's own sound banks when the retail
install is present (synthesised cues otherwise).

## Native window

```sh
cargo run --release -- gui
```

![FreeDKII native window](docs/gui.png)

The picture is the retail `level12Map` (61x66) — one of the twenty original
campaign layouts — with its heart chamber, built rooms, seams and corridors.

You are the Keeper. You begin with imps, a pair of warlocks, gold, mana and a
dungeon heart. Carve rooms out of the rock, summon the creatures of the
underworld, lay traps and hang doors, and hold the heart against every wave of
heroes the surface sends at you. Hero wizards, elven archers and monks spend
their attacks on their shipped spell rows: fireballs, arrows and healing. There are **twenty levels**, one for each
Portal Gem. Claim the portal hidden in the rock, attract minions by building
the rooms they want, then kill the realm's guardian so Horny can seize the
Gem. Winning a level opens the next, and your surviving army follows you down.

The window draws the dungeon: raised rock, gold and gem seams,
textured room floors with room props, creature silhouettes, heroes, traps,
doors, torchlight and a pulsing dungeon heart. The layout follows the
original's screen: a narrow status strip along the top for the heart and
resources, a cropped isometric viewport, and a command bar along the bottom
with a circular minimap, four DK2-style tabs (Creatures, Rooms, Spells,
Workshop), an icon palette, a details card and the transport controls. When the
player's `Data/EngineTextures.WAD` is present, the creature, room, trap and
door buttons use the original DK2 PNG icons, and the pointer is the shipped
Hand of Evil itself; otherwise procedural art is drawn instead. Creatures look after themselves:
hungry minions walk to a hatchery, tired ones sleep in a lair, and the rest
train between waves. Hover a creature and press `V` to possess it, `B` to slap
it back to work, or `Esc` to let go. `H` picks a creature up; click any open
floor to drop it, and non-imps are briefly stunned by the fall as in the
original. The command bar's SAVE and LOAD buttons open a six-slot window over
the paused dungeon (`freedkii-save1.txt` … `freedkii-save6.txt`), each slot
showing the realm and tick its file records; the front end's LOAD GAME entry
opens the same window, and loading from it enters that realm. `F5`/`F9` and
`G`/`L` keep the separate quick slot. The top strip tracks Portal Gems and the panel shows the current
objective. The simulation runs in real time at twelve ticks per second; `F`
cycles 1x, 2x and 4x speed.

| Input | Action |
| --- | --- |
| left click | act with the current mode; drag to build a room rectangle, or to tag an area for digging in Dig mode; pick up a gold pile; drop what the Hand carries |
| right click | sell the tile under the cursor; while possessing with a group, send the group to the clicked tile |
| `1`–`4` | Creatures, Rooms, Spells, Workshop tabs |
| `5` / `6` | sell tool / dig tool |
| `Q` / `E`, `Tab` | previous / next palette entry |
| WASD/arrows, drag, minimap | pan; WASD moves a possessed creature |
| `Shift` / `Ctrl` (possessed) | run / creep while moving |
| `Z` / `X`, mouse wheel | zoom out / in |
| `C` or `Home` | centre the camera on the dungeon heart |
| `V` | possess the creature under the cursor, or release it |
| `H` | pick up the gold pile or creature under the cursor, or drop what is carried; a dropped creature is stunned, a pile dropped on a treasury or the heart is banked, and a pile dropped on a creature is a treat that prepays its next wage |
| `B` | slap the creature under the cursor |
| `Space` | pause; while possessing, fire the selected attack or spell |
| `Insert` | toggle sniper view (closest zoom, restored on next press) |
| `F` | cycle speed |
| `G` / `L`, `F5` / `F9` | quicksave / quickload |
| `N` / `R` | next level after a win / restart the level |
| `M` | toggle sound |
| `Esc` | skip a cutscene, release possession, or quit when not possessing |

While possessing, manual 15.2's keys take over: `1` selects melee, `2`–`4`
select spell slots 1–3, and `5`/`6` run the creature's primary and secondary
abilities (Dark Elf Sniper Mode, Vampire bat form and Hypnotise, and Bile
Demon Dwarf Chucking: press `5`, click an Imp, then click a tile to throw
it; the Imp flies in 12.12 fixed point, bounces off walls and creatures, and
damages what it hits and itself on landing). Left click or `Space` strikes
or casts the selected spell toward the clicked or hovered tile; a possessed
blind aim launches a physical shot at the shipped `Shots.kwd` speed that
stops at walls, creatures, heroes and dead bodies. Holding `Shift` sets the
run mode (`+0x5b8`) and `Ctrl` sets the Creep bit. A run step uses the
shipped run speed; Creeping does not load `+0x5bc`, which belongs to the
AI's movement mode two rather than command `0x22`.

With FFmpeg installed, every realm opens with its own `CutSceneLevelN.tgq`,
decoded from `Data/Movies` and skippable with any key; the outro plays when all
twenty Portal Gems are won. The shipped brand film (`BullfrogIntro.tgq`, the EA
and Bullfrog logos) is not played.
Each film's EA ADPCM soundtrack is played through the same system player as
the game's sounds; `M` silences it, `--mute` starts muted, and a skipped film
stops its sound with it. `--no-movies` turns the films off.

```sh
freedkii gui --level 4 --difficulty hard --seed 12
freedkii gui --map "King Of The Hill"
freedkii gui --mute
freedkii gui --no-movies
freedkii gui --shot preview.png       # render one full frame without a window
```

Run `freedkii gui` with no `--level` and the game opens on the front end: the
shipped title picture (`TitleScreen\Titlescreen.png`), dismissed by any key or
click, then the shipped hall backdrop under the DK2 logo, with New Campaign,
Level Select (the twenty realm pictures from `Frontend.WAD`), Campaign Map
(the shipped map table with every realm placed by the front end's own
`2dFEcrop.txt` coordinates), Skirmish Maps (every one of the thirty-one
non-campaign maps in `Data/editor/maps`, secret and `mpd` levels included),
sound and film toggles and Quit. Each menu button
is drawn with the front end's own `Bigbutton.PNG` frame, lit by
`BigBtonSel.PNG` while the Hand is over it. Front-end lettering uses the
shipped `FONT_FRONTEND*.bf4` typefaces (`crates/freedkii-gui/src/font.rs`),
with the built-in bitmap font as a fallback. `--level` skips straight into
a realm, and `--map NAME` opens one shipped map instead (see
[Skirmish and secret maps](#skirmish-and-secret-maps)).

The GUI front end uses `winit` for the window, `softbuffer` for presentation
and `font8x8` for the bitmap text. The game core and the terminal/asset tools
remain dependency-free; `unsafe` is forbidden in every FreeDKII crate.

## Terminal game

```sh
cargo run --release -- play
```

```
FreeDKII - Level 1: The First Vault  [normal]  score 0
tick   840  level 1/20  gems 0/20  gold   640  mana   74  research  28  heart 1200/1200  creatures 9  heroes 4  wave 3/5
objective: survive 5 waves and destroy every hero
########################################
####$$$$$$######################$$$$$###
####..--TTTT----------------------######
################--LLLL--XXXXXXXX--######
################--H-HH---------W--------
legend: i imp  g goblin  s skeleton  w warlock  e dark elf  m mistress  t troll
        a salamander  v vampire  b bile demon  k black knight  n dark angel  Z Horny
        W hero  c chicken  ! trap  H heart  G gate  $ gold  * gems
  Wave 3 of 5: 5 heroes (guard, thief, dwarf, elven archer)!
  Imps mine gold at (6, 4) for 100 gold.
  A warlock joins your dungeon.
  Thunderbolt hits a dwarf for 200.
```

`#` rock, `$` gold, `*` gems, `.` dirt, `-` floor, `+` door, `!` trap,
`H` heart, `G` hero gate. Rooms each have a letter (`T` treasury, `L` lair,
`X` training, `F` hatchery, `Y` library, `D` guard room, `K` workshop,
`C` casino, `M` temple, `P` prison, `V` combat pit, `A` graveyard,
`Q` torture chamber). Creatures are lowercase, heroes are `W`, and a
chicken is `c`.

### Options

```sh
freedkii play --difficulty easy|normal|hard
freedkii play --seed 7 --level 6
freedkii play --tiles          # truecolour ANSI tile view
freedkii play --sound          # play synthesised cues for game events
freedkii play --script FILE
freedkii play --plain
freedkii play --map "King Of The Hill"   # one shipped map, not a realm
freedkii maps                             # every map the install ships
```

Difficulty changes the heroes' hit points and damage (+25% on hard, −20% on
easy), the size of each wave, and your starting gold and mana. The difficulty,
score and carried army are all saved.

### Graphics

Three views, all drawn in safe Rust:

* the **native window** above, with the isometric dungeon and control panel;
* `--tiles` draws the dungeon as solid 24-bit colour cells in any ANSI
  terminal, with terrain colour, room letters and unit glyphs;
* `shot FILE` writes a **640×384 PNG** of the current dungeon, and
  `freedkii render out.png` renders a fresh level without a session.

The PNG encoder is written from scratch (RGBA, stored-deflate zlib, CRC-32,
Adler-32); there is no image crate.

### Audio

```sh
freedkii sound out/cues      # write the nine fallback WAV cues
freedkii sound out/cues --play  # write them, then play each one for a hear check
freedkii play --sound        # play events as they happen
```

The `--play` run walks the bank one file at a time and leaves
`out/cues/hear-check.md`, a checklist naming the shipped bank and entry each
cue stands in for. The port mixes by measurement and cannot judge a sound by
ear, so that checklist is the only listening test there is.

When the retail data is found, each event plays the game's own wave from the
`.sdt` banks under `Data/Sound/Sfx/Global`: the dig, mined, build, summon, cast,
hero-down, trap, victory and defeat cues map to shipped entries (the exact bank
and name for each is in `Cue::source`). The MPEG audio is decoded to WAV with
FFmpeg when it is installed. Without the data or FFmpeg, the deterministic
synthesised cue stands in, so audio is never required.

There is no in-process audio device access (that needs `unsafe`); playback is
handed to the first installed player among `paplay`, `aplay`, `afplay` and
`play`, and the game is silent and unaffected when none is available.

### What you can do

| Command | Effect |
| --- | --- |
| `dig X Y` | send imps to dig rock or mine gold / gems |
| `build ROOM X Y [W H]` | build a room; `W` and `H` default to 1 |
| `sell X Y` | sell one room tile, trap or door for half its cost |
| `trap KIND X Y` | place a trap; needs a workshop |
| `door KIND X Y` | hang a door; needs a workshop and the points its workers banked |
| `summon KIND` | summon a creature at the heart |
| `cast SPELL [X Y]` | cast a Keeper spell; `heal`, the strikes, `creategold`, `calltoarms`, `tremor` and `inferno` name the tile they act on |
| `wait [N]` | advance N ticks (default 1) |
| `rooms`, `creatures` | list rooms, costs, creatures and prisoners |
| `save FILE`, `load FILE` | write or read a save |
| `shot FILE` | write a PNG picture of the dungeon |
| `next`, `restart` | descend after a win, or retry the level |
| `map`, `status`, `help`, `quit` | inspect the dungeon or leave |

### Rooms

Rooms are areas, not single tiles: a bigger room is stronger, and every tile
costs gold. All thirteen are useful.

Costs are the shipped `Rooms.kwd` values (record offset `0x0378`).

| Room | Cost/tile | Effect |
| --- | --- | --- |
| treasury | 200 | stores gold; its tiles add no mana |
| lair | 300 | heals your creatures |
| training room | 500 | creatures gain experience |
| hatchery | 300 | feeds two creatures per tile; unfed creatures starve |
| library | 600 | a researcher studies here; research unlocks summons and spells |
| guard room | 600 | defenders within five tiles hit 50% harder |
| workshop | 600 | makes traps; trolls and bile demons bank door points |
| casino | 750 | gold income |
| temple | 3000 | heals the heart and raises skeletons |
| prison | 750 | captures heroes, who convert into skeletons |
| combat pit | 750 | trains past the training-room cap; needed for Horny |
| graveyard | 2000 | needed to summon vampires |
| torture chamber | 1500 | faster conversions and bonus mana |

### Creatures

Thirteen Keeper creatures, with the genuine DK2 names, **shipped health,
melee damage and payday wages**, plus FreeDKII's mana cost and research tier.
Imps dig and claim; the rest fight. Vampires heal as they strike; ranged
creatures fire over the front line.

| Creature | Health | Damage | Pay | Mana | Research |
| --- | ---: | ---: | ---: | ---: | ---: |
| imp | 50 | 3 | 0 | 20 | 0 |
| goblin | 150 | 17 | 500 | 35 | 0 |
| skeleton | 150 | 28 | 0 | 40 | 0 |
| warlock | 100 | 13 | 600 | 60 | 0 |
| dark elf | 100 | 14 | 600 | 55 | 20 |
| mistress | 200 | 48 | 600 | 85 | 40 |
| troll | 100 | 13 | 500 | 90 | 30 |
| salamander | 150 | 20 | 500 | 95 | 60 |
| vampire | 250 | 67 | 750 | 110 | 80 (graveyard) |
| bile demon | 600 | 53 | 600 | 130 | 100 |
| black knight | 400 | 40 | 750 | 160 | 140 |
| dark angel | 300 | 84 | 750 | 185 | 180 (temple) |
| horny | 600 | 70 | 0 | 300 | 250 (combat pit, one per level) |

Pay is the shipped payday wage. Every payday the treasury pays the whole army
at once, on the period `Variables.kld` sets (600 seconds globally, 1200 on
level 1); a paid payday raises morale, while a short treasury lowers it by
25. A creature whose morale reaches zero gives up, walks to a claimed portal
and leaves through it, holding the portal's next arrivals for a moment. Free creatures
(imps, skeletons, Horny) draw no wages. Creatures earn experience from fighting
and training, and level up to 10, gaining hit points and damage. Skeletons,
warlocks, vampires and dark angels can also research: each walks to a library
tile and banks one point a second there, and a library with no researcher
banks nothing. The rate is the creature's shipped skill (`Creatures.kwd`
`+0xF08`) divided by the level's cadence (4 in every shipped level).

### Spells, traps, doors

Spells: `sightofevil`, `calltoarms`, `thunderbolt`, `heal`, `chicken`,
`oneshotreaper`, `tremor`, `creategold`, `inferno`, `turncoat`, `summonhorny`.
`heal` names one creature (cast it on the creature's tile), and
`thunderbolt`, `chicken`, `turncoat`, `creategold`, `calltoarms`, `tremor` and `inferno` act on the tile they are
cast on; a bare cast keeps FreeDKII's nearest-hero / beside-the-heart stand-in.
Traps: `spike`, `lightning`, `gas`, `fireburst`, `boulder`, `alarm`,
`sentry`, `freeze`, `fear`, `trigger`, `guardpost`.
Doors: `wooden`, `steel`, `braced`, `magic`, `secret`, `barricade`; each
realm's own `Variables.kld` availability picks which it offers. Heroes break
doors down rather than walk around them — if it is the only way in.

### The campaign

Twenty realms in the original campaign order: *Warcry — Smilesville*,
*Enchantments — Sing-Song*, *Greed — Ramshackle*, *Snipers — Shadygrove*,
*Fear — Elmshadow*, *Besieged — Sweetwater*, *Caverns — Emberglow*,
*Aftermath — Snapdragon*, *Ambush — Silverstream*, *Smash — Woodsong*,
*Carnage — Sparklydell*, *Scavenge — Goldenglade*, *Conversion — Cherish*,
*Reap — Peachtree*, *Crusade — Fluttershine*, *Creep — Stonekeep*,
*Angelic — Moonshine*, *Brotherhood — Cherry Blossom*, *Interception —
Butterscotch*, and *Regicide — Heartland*.

Each realm hides a Portal in rock. Dig it out and let an imp claim it, then the
portal starts bringing creatures: a shipped map sends exactly the species
and counts its Creature Pool names, while the generated campaign realms bring
what the rooms you own attract — a Library warlocks, a Guard Room dark elves,
a Workshop trolls. A claimed portal supports fifteen creatures and each
additional portal five more, the shipped capacity variables, and a level's
pool is all it will ever send. Each
realm sends up to ten waves, 400 ticks apart, drawn from a hero pool that
widens as the campaign advances; the last wave carries the realm's guardian.
Kill the guardian and Horny claims its Portal Gem. Later hearts have more hit
points.

Win a level and `next` descends, carrying up to `6 + 2 × level` surviving
creatures with their experience and wounds. Lose the heart and `restart`
retries the level. At the end you get a score covering heroes slain, gold
mined, levels cleared and creatures kept. Twenty Gems complete the campaign.

### The original levels

When your copy's `Data/editor/maps` can be found, the twenty realms are played
on **the original `.kld` maps**, not generated ones. The loader reads the
terrain layer: rock and impenetrable rock, dirt paths, gold and gem seams,
claimed paths, every room, the 5x5 dungeon heart, 3x3 portals, hero gates and
the map edge. Level sizes are the real ones — 30x38 for the first realm up to
121x66 and 120x103 later. The window draws the real layout, and the HUD says
`Original map level1Map: 30x38.` when it is in use. Heroes keep the gold the
author gave them: it is added to their bounty, so a slain hero's purse is
collected — the manual's Hero Bounty, 12190 gold across the first maps'
good-creature and hero-party records.

```sh
freedkii gui --level 3                       # found automatically
freedkii play --maps "/path/to/Data/editor/maps" --level 3
freedkii render out.png --maps "/path/to/Data/editor/maps"
```

The directory is found automatically from `FREEDKII_DATA`, the working
directory, its parents, or the executable's ancestors, so an install beside the
binary needs no flag. Maps whose hero gate is sealed in rock get a corridor
dug from the gate to the heart — the original expects imps to open that route,
and heroes in FreeDKII cannot dig.

The `Things` and `Players` layers are decoded too. A campaign level now starts
with the army, gold and mana its author wrote into the file: level 1 opens with
its four imps, an empty treasury and 100 mana, level 2 with 16000 gold, and
level 12 with 2000. Placed Keeper creatures keep their authored tile and
experience level, good creatures and hero parties become the heroes, and the
named princes and kings are counted as bosses. Every computer Keeper a map
names (player id 4 and up) is staged as its own faction: the 5x5 heart block
the map paints in its colour becomes its heart, its authored Keeper creatures
become its army, and it defends its ground — its creatures answer intruders
within sight, fight the player's army and try to break the player's heart.
Rival economy now uses the shipped player and variable records: a rival keeps
its authored treasury, earns from its own Casinos, pays its army and draws its
`CREATURE_POOL` rows through its own portal. Its imps mine the gold and gem
seams around its heart into that treasury and claim local dirt and portals,
and the shipped free-imp rule tops up every Keeper's dungeon.
A rival also builds and expands its rooms, sizing its Lair and Hatchery to
the army it holds (one Lair tile per living creature, one Hatchery tile per
two, every other room at its fixed size), and casts Keeper spells from its own
mana when it can pay the shipped `KeeperSpells.kwd` cost. What it may use is
its own: the realm's `AVAILABILITY` rows are per player, so each rival's build
menu, spell book, workshop and library queue come from its own rows and not
the human Keeper's, and a library it raises studies its own `RESEARCH_ORDER`
steps at the shipped creature skill rate, opening new rooms, spells and traps
as it goes. Once it owns a Workshop it defends its dungeon too: it hangs doors
on its own corridor tiles and lays traps near its heart, paying the shipped
costs. Rival researchers take the same library job as the human Keeper's:
they walk to a free seat in their own library and study there, banking into
their own Keeper's queue, and the `Players.kld` research-move chance gates
each new assignment (`random % 3` below the policy byte skips the step).
Rival creatures also hunger and tire on the human
Keeper's clocks: a hungry one eats at its own Hatchery, a tired one sleeps in
its own Lair, and an idle one trains in its own Training Room or Combat Pit,
never the human's. The top bar names each rival's current library step and,
once a rival's heart falls, the side that felled it, and the map repeats the
library label over the rival's own heart. The original's spell-choice, room-plan and defence
tables are not recovered, so all three are FreeDKII policy. A fallen heart
takes its army with it, and razing every rival heart wins the realm. The `Variables` layer is now read (global table merged under the
level's own overrides), and it replaces FreeDKII's guesses for the 200000-point
mana bar and the payday period: the shipped ten minutes, or level 1's twenty.
It also supplies the shipped free-imp rule: while a dungeon holds fewer imps
than the authored minimum, another one arrives every five seconds. That is how
level 18, whose file places no worker because the original expects a carried
army, still gets its first imp.
The campaign continues on the real maps: winning a realm descends to the next
level file with the surviving army, restarting reloads the same file, and a
quicksave is reattached to that level's script so its events keep running.
The `Triggers` tree now runs. Its 27-chain level 1 script, and the scripts of
every other retail level, are polled each tick: flags, timers, level time,
gold, mana, creature and room counts, action-point occupancy and slab claims,
paydays and defeat all feed the authored conditions, and the actions set
flags, start timers, show objective and information text, queue speeches,
spawn the authored hero parties, order creatures to action points, open rooms
with the original's `Make` action, open or close portals, alter terrain, set
time limits and win or lose the level. The walk starts where the original's
does: the level file's entry word (`levelN.kwd` record 223 at +0x1180, level
1's is 89) plus each player's own chain from `Players.kld`; unreferenced roots
the map leaves behind are no longer run, which is why mpd3 runs its real
script from player 3's chain even though its entry is zero. A placed
creature's tree is separate: a keeper creature, a good creature and each
party member carry a trigger id at +24, and the port walks that tree from the
creature or hero each tick, keeping its nodes out of the level's roots; 29
`Make Hungry` makes the creature whose tree fired hungry at once, 35 `Remove
From Map` takes that creature or hero off the map, 20 `Attach Portal Gem`
gives it the realm's Gem (the Gem falls with its holder, and a holder the tree
then removes leaves it in the realm), 21 `Force First Person` possesses that
creature, 36 `Set Fight Flag` writes its fight-flag bit and 43 `Zoom To`
looks at it; a `Create Creature` record's fourth parameter now writes its
recovered behavior bits too. A tree's 36 `Creature Health`, 37
`Creature Gold Held` and 49 `Creature Experience Level` conditions read the
creature they belong to, while every other condition still asks the level.
The carried gold 37 reads is the creature's treat purse, seeded from an
authored creature's record; its ceiling comes from `Creatures.kwd` scaled by
the level's own gold row. The Keeper's group is real too: while possessing,
press 7 and click creatures to add them, up to variable 223's 8; Ctrl+G
releases them, leaving possession disbands the party, and the followers walk
after their leader; a right click while possessing sends them to the clicked
tile instead, and they follow again once they arrive. Condition 73 counts the living ones, and mpd3's `>= 5`
record now holds when five are grouped. A
bare 12 `Creature Afraid` hook holds once a fear trap catches something, the
only fear the simulation deals out. Keeper
spell casts and build-menu
presses feed their own authored hooks: `Create Imp`, `Summon Horny` and
possession report the matching `KeeperSpells.kwd` record, and every palette
selection reports its original `Rooms`, `Creatures`, `Doors`, `Traps` or
`KeeperSpells` id. A realm's build menu is the original's:
the level's `AVAILABILITY` rows say which rooms its Keeper may raise (level 1
withholds the treasury and library and locks the portal, level 20 offers all
thirteen), rooms not mentioned stay available, and the GUI greys out the ones
the realm has not opened. The creature event hooks the tutorials watch — being
hit, dying, slapped, tortured, picked up or dropped, and party casualties —
now fire from combat and the hand, a prison conversion raises "Creature
Converted" on the new creature, a captured hero lifted out of a prison and
put on a temple tile fills the hero slots of the sacrifice recipes, a thief's theft raises "Creature Steals" on
the thief, a fear trap raises "Creature Afraid", and an imp digging a wall
that borders another player's ground counts for "Player Enemy Breached". The scripts' camera requests are applied: 26 and
27 centre the viewport on their action point and 27 also carries its turn
(degrees and seconds), and 31 names a camera path and its action point. The
remaining effect actions are recorded but ignored. The level text
comes from the shipped `Data/Text/Default` tables: `MBToUni.dat` maps the
glyph-coded bytes to Unicode, so the tutorial speaks its real words ("Observe.
Red flowers float above your imps…") rather than placeholder ids. The lines
are voiced too: each realm ships `speech_levelNHD.SDT` with one recording per
level line, played through FFmpeg when audio is on, with the line shown as a
subtitle above the command bar for its length. Timed waves from the
script and FreeDKII's fallback waves can both run; the fallback remains for
levels whose scripts do not script every wave.

### Skirmish and secret maps

`freedkii maps` lists every map the install ships: the campaign's own realm
files, marked `(campaign)`, and the maps the original's Setup screen offers
plus the secret levels, each labelled with the rival Keepers it stages.

```sh
freedkii maps
freedkii play --map "King Of The Hill"
freedkii play --map Secret3 --difficulty hard
```

A map is read exactly as the campaign reads it — the same terrain, `Things`,
`Players`, `Triggers` and `Variables` layers, the same authored army and gold.
Only the game around it differs: the campaign's wave clock, Portal Gem
objective and descent do not apply. The map's own trigger tree sends whatever
it sends, and the win is the skirmish one — raze every rival Keeper's dungeon
heart. `next` refuses, `restart` reloads the same map, and a save records the
map's name so a load reattaches its script.

The nineteen Setup maps (*Alcatraz*, *Bottleneck*, *Caverns*, *Clover*,
*Gonzalez*, *HeroCove*, *Hopping*, *Islands*, *King Of The Hill*, *Onslaught*,
*Platform*, *Siege*, *Small*, *Spiral*, *Swiss Cheese*, *The Deep End*,
*The Pass*, *U Turn*, *Warrens*) stage one to three rival Keepers each, as
does *Secret5*. The other eleven — *Secret1*–*Secret4*, *Sec* and
*mpd1*–*MPD6* — stage none; their own trigger trees end them. *Secret1*,
*Secret3* and *Secret4* lose, *Secret2* and *Sec* win after the transition,
*mpd1*–*mpd5* set a 60-second limit, and *MPD6* is won on score: two Dark
Angels and 25 Temple slabs add 22,500 each, and at 50,000 the script speaks,
starts a three-second timer and sends Win Game. The mpd maps' original
multiplayer rules are still not modelled.

The original's Setup screen (map picker, player slots and rules) is still
open; `--map` starts a map directly, in either front end: `freedkii play
--map NAME` in the terminal and `freedkii gui --map NAME` in the native
window. There RESTART rebuilds the named map, a save records its name, and a
won map offers no next realm because it has none.

### Scripted play

The same commands run non-interactively, which makes a whole game reproducible:

```sh
cargo run --release -- play --script scripts/demo-win.txt --plain
cargo run --release -- play --seed 7 --level 3 --script scripts/demo-win.txt
```

Scripts comment with `#`, and commands that cannot be paid for are reported and
skipped so a script can be written loosely.

## What this is, honestly

The *content* is real: names and entity lists come from the shipped
`Data/editor` tables. The creature **health, melee damage and pay** values are
also the shipped ones. Their record offsets were recovered from
`Creatures.kwd` and verified against the published DK2 creature table for all
thirteen Keeper creatures:

```
health  record+0x0F0C   u16, tenths   (50 → 50.0, 6000 → 600.0)
damage  record+0x0F14   u16, tenths   (30 → 3.0, 840 → 84.0)
pay     record+0x0F1C   u16, gold     (0, 500, 600, 750)
```

The game's own truncations are visible in the file: the vampire stores
`666` (66.6) and the bile demon `525` (52.5) where the published table says
67 and 53. `freedkii tables Data/editor --creatures` prints these fields
straight out of your copy, so the claim is checkable rather than asserted.

Room costs, spell mana costs and creature summoning costs are now on the
shipped 200000-point mana bar (`MAXIMUM_MANA_THRESHOLD`): Sight of Evil 5000, Call to Arms 10000,
Thunderbolt 6000, Heal 5000, Chicken 10000, Create Gold 15000, Tremor 30000,
Turncoat 20000, Inferno 50000 and Summon Horny 100000, read from
`KeeperSpells.kwd` offset `0x011C`. A level's own `startMana` is used, including
the zero most realms ship with.

The library now studies the shipped `RESEARCH_ORDER`: each realm's
researchable records, in the table's order, at the table's 1000-point cost.
The rate is the researcher's own shipped skill — `Creatures.kwd` `+0xF08`
over the level's cadence of 4, floored at one — multiplied by the level's
row-17 percentage and banked once a second, so a level-10 warlock studies at
seven points a second and a library without a researcher banks nothing.
Still FreeDKII's own numbers: the creature and spell research tiers beside
that queue, room effects, wave pacing and scoring. Hero health and damage are
not among them: each hero type takes its shipped `Creatures.kwd` row
(`0x0F0C`/`0x0F14`), so a Guard is 3000 health and 40 damage at level 1 and a
Rogue 1650 and 40.
Attracting a creature with mana stands in for the original's portal queues.
Creature movement uses the original's ten-turn speed reload, which counts
turns rather than seconds, so there is no fixed tiles-per-second rate to
recover; see `PORTING.md`. The world renderer is procedural and the dungeon
is drawn from terrain rather than the original tile art; the panel icons are the original PNG
art when the retail data is available, and the legacy `PSFB` sheets decode
through `wad sprites`, though their palette is not shipped and remains
approximate.

## Status

| Area | State |
| --- | --- |
| Builds on Linux/macOS/BSD, no C build deps, no `unsafe` in FreeDKII code | working |
| `DWFB` WAD archive reader | working, verified against all 5 retail archives (2,611 entries) |
| Asset classification (PNG / `PSFB` / compressed `.kmf` / text) | working |
| `.kmf` decompression and chunk parsing | working, verified against all 1,950 retail meshes |
| Install inspection CLI, extraction | working |
| Playable game: 20 levels, 13 creatures, 13 rooms, 2 buildable bridges, 13 spells (aimed spells act on the clicked tile; Possession takes one of your creatures and Create Imp calls a worker), portals, Portal Gems, loose map-placed Portal Gems, traps, workshop-manufactured doors, prisons, levelling, selling, difficulty, scoring, army carry-over, creature groups that turn on the Keeper's possessed attack target, temple sacrifice rewards, map-placed spell books, shipped wall health and its collapse table (ordered digs and imp tunnels alike, one swing per tick), Make Safe/Destroy Walls/Kill Creatures, name-linked creature spells with the Bile Demon's gas sleep and the Vampire's Slow as documented port policies (the engine's own three-row selection is recovered in `docs/reversing-dkii-exe.md`; what fills its table stays open) | working, 338 core tests |
| Save/load | working, round-trip tested, carries any map size, the creature group, loose map-placed Portal Gems, rival portal pools and names the single map it belongs to |
| Skirmish and secret maps | **working** — `freedkii maps` lists all 55 maps and `play --map NAME` / `gui --map NAME` starts any of them on its own `.kld` with its authored army and trigger tree (the window's RESTART rebuilds the same map); the 19 Setup maps and Secret5 stage rival Keepers, so razing their hearts wins; the 11 maps with no rival Keeper (Secret1–4, Sec, mpd1–6) run only their own trigger trees: Secret1, Secret3 and Secret4 end on their scripts' Lose Game, Secret2 and Sec win shortly after the front end's transition, mpd1–mpd5 set a 60-second limit that defeats the player when it expires, and MPD6 wins on its script's own score threshold — two Dark Angels and 25 Temple slabs pay 22,500 each, a 50,000 score plays its speech and a three-second timer then sends Win Game. A right click while possessing orders the group to a tile
(`World::order_group_move`), but the original's own selection and command
interface stays unrecovered, so that order is a port policy built on the
script's walk-to-a-point path; a rival heart is still razed by a Keeper
creature that reaches it (PORTING open question 15). The original multiplayer rules for those demo
maps are not modelled |
| Original `.kld` campaign maps | **working** — all 56 terrain maps parse, all 20 campaign levels playable on the retail layouts |
| Water, lava and bridges | **working** — water and lava are impassable tiles (7,616 and 4,309 in the campaign) and the 255 authored bridge tiles carry the paths; wooden bridges (200 a tile, water) and stone bridges (500 a tile, water or lava) can be built, and selling restores the hazard |
| `.kwd` rule-table reader | working, verified against all 10 shipped tables |
| Creature health / damage / pay / training / chicken heal / mana / hunger step from those tables | **working** — offsets 0x0F0C, 0x0F14, 0x0F1C, 0x0F06, 0x0F0E, 0x0F18, 0x0F4E, verified |
| Room costs and Keeper spell mana costs from those tables | **working** — `Rooms.kwd` 0x0378, `KeeperSpells.kwd` 0x011C |
| Trap, sentry and magic-door damage from those tables | **working** — each `Traps.kwd` record names its `Shots.kwd` row at 0x20D and fires that row's 0x98 (spike 50, lightning 25, gas 50, fireburst 50, freeze 12, alarm 5, cannon ball 50), and `Doors.kwd` 0x227 names the magic door's own trap row, `Magic Door`, whose shot `Door Fireball` carries 50; `freedkii tables Data/editor --traps` prints the chain |
| `.kld` `Things` and `Players` layers | **working** — placed creatures, hero parties with their authored purses, loose gold piles and trap/door crates an imp hauls in, loose authored Portal Gems, the 180 map-placed `Special [ ... ]` pickups (click one to run its recovered effect), traps, doors, starting gold and mana for all 20 levels |
| `.kld` `Variables` layer and `GlobalVariables.kwd` | **working** — every shipped scalar, pool, availability, research, sacrifice, stat and alliance record; mana ceiling, pay period and the library's research order and costs now drive the game |
| `.kld` `Triggers` layer | **working** — decoded and interpreted: flags, timers, time, gold, mana, room and creature counts, action-point conditions, creature- and hero-owned trees, creature attacked/killed/captured/dropped events, Keeper spell casts, GUI palette presses, objectives, speeches, hero parties, creature orders, room availability, portals, terrain, time limits, win/lose, 2 `Create Portal Gem`, 29 `Make Hungry`, 35 `Remove From Map`, 36 `Set Fight Flag`, 20 `Attach Portal Gem`, 21 `Force First Person`, 18 `Set Alliance`, 30 `Show Health Flower`, 38 `Set Widescreen Mode`, 42 `Make Objective`, 43 `Zoom To`, 50 `Set Slaps Limit`; `Create Creature` applies its flag byte and 25 `Display Text String` is performed as its original no-op |
| `Data/Text` string tables | **working** — `BFST` tables decoded through the shipped `MBToUni.dat` glyph map; level objectives and speech subtitles are the original English |
| Install high-score table | **working** — `Data/Settings/HiScores.dat` is read in its original ten 76-byte rows (score, UTF-16 name, map code); a won realm is offered to the port's own table under `$XDG_DATA_HOME/freedkii`, so the install is never written |
| Possessed casting | working — 1–4 pick rows; click casts along the ray |
| Native GUI | working — campaign realms and named maps (`--map`), a front-end skirmish/secret map picker, original-style status strip, cropped isometric view, camera pan/zoom, circular minimap, four DK2-style tabs, original PNG creature/room/trap/door icons with procedural fallback, the shipped level picture and DK2 logo on each briefing, mouse build/summon/cast/trap/door/sell/dig (the Dig card names the hovered wall and its remaining shipped health, and a damaged wall under the picks shows that health on the map), wages and morale in the details card, portal and Portal Gem objective, loose map-placed Portal Gems, scripted objective markers, the script's widescreen view, creature needs/jobs, possession, pickup/drop, drop-stun and slapping, possessed-group selection with teal follower rings and an armed group-select banner, right-click group orders, speed, a six-slot save/load window, quicksave, and each boulder trap's rolling object drawn between tile centres as it travels |
| Other renderers | working — 640×384 PNG and truecolour terminal tiles |
| Audio | working — the shipped `.sdt` waves and `.tgq` film soundtracks decoded with FFmpeg, synthesised cues as fallback; with `FREEDKII_RETAIL_AUDIO` set the install's own music banks (`Track_ZeroHD.sdt` on the menus, `Track_1_1HD.sdt` in a realm) play their numbered segments in order as the loop, and the loop pauses while a film, which carries its own soundtrack, is on screen |
| `PSFB` sprite sheets | working — frame table and RLE decoded, `wad sprites` writes every frame as PNG; the retail palette is missing, so colours are approximate |
| `.kmf` meshes | **working** — the WAD compressor is reversed and all 1,950 meshes decompress and parse byte-exactly (1,102 animated, 840 static, 8 groups); the GUI draws every creature and hero from its shipped animation, blending between the recorded keyframes, as a posed flat-shaded model |
| `.KCS` camera paths | **working** — `Paths.WAD`'s 79 paths parse as 56-byte keyframes (position, a verified 3x3 rotation, field of view and a distance scalar); `wad paths` lists each path, its bounds and FOV range. The retail player's clock and sampling are recovered (30 keyframes/s, linear positions and FOV, slerped rotation, tiles at 4096 units, action point as origin, paths 50–99 starting seven keyframes in and returning to the prior camera), and action 31 pans the isometric camera along the path; the fixed projection cannot render the path's rotation or lens yet |
| Original in-world art | **partly done** — the portal arch and the hero gate are drawn from their shipped `PORTAL0.kmf` and `3Tile_Hero_Gate0.kmf` meshes, each room tile carries its own shipped furniture (`Gold Chest2.kmf`, `Training Dummy.kmf`, `WorkShop Anvil.kmf`, `Temple_Hand.kmf`, `Torture_Pendulum.kmf`, `TombStone1.kmf` and the rooms' `*_Pillar.kmf` models), all eleven traps are drawn from their own `Trap_*.kmf`/`TRAP_*.kmf` models, each workshop door is drawn shut from the `-Close` model its own `Doors.kwd` row names (`DoorA`, `DoorD`, `DoorB`, `DoorC`, `DoorF`; the barricade rows name none and stay fences), the wall torches are `Torch1.kmf`, gold piles are `Gold Pile.kmf`, and the dungeon heart stands under its own `DHeart Arches.kmf` with `DHeartPlug.kmf` as its base (the beating heart itself is still FreeDKII's own shape, since the models ship no single heart body); rock, gold and gem tiles still use the engine's `MapRock.png`/`Map-BG.PNG` sheets and FreeDKII's own shading |
| Camera and effect trigger actions | **partly done** — 26 `Zoom To Action Point` and 27 `Rotate Around Action Point` centre the viewport and carry the scripted turn; 31 `Follow Camera Path` pans the view at the retail 30 keyframes/s; the native view keeps its fixed isometric angle, so the turn, path rotation and lens are reported rather than rendered, and the effect actions are recorded |
| Rival Keepers | **working** — a map's named computer Keepers field their authored armies, guard their own hearts and fight other rival Keepers unless the level's script allies them, and raze an enemy heart — the Keeper's or another rival's — when one of their creatures reaches it; they keep their shipped `Players.kld` gold and mana and carry each rival's shipped 158-byte AI settings block, whose last four bytes decode to the shipped research-move probability, special-search and special-find chances and imprisoned-creature action (the research-move probability now gates new rival research assignments; the imprisoned-creature action is not yet acted on), earn from their own Casinos, pay their own creatures' wages, draw their own `Variables.kld` `CREATURE_POOL` rows through their own portals, mine and bank home gold and gem seams with their imps, receive free workers like the human Keeper, raise rooms on their own ground with the shipped per-tile `Rooms.kwd` costs, expand them from their own treasuries and size Lair and Hatchery to the army they hold, hang doors on their own corridors and set traps near their hearts once they own a Workshop, follow a difficulty-specific defence and spell plan, cast Keeper spells from their own mana at the shipped `KeeperSpells.kwd` costs, lose unpaid creatures, and keep the realm's per-player `AVAILABILITY` rows as their own build menu, spell book, workshop and library queue — a rival's library researches its own `RESEARCH_ORDER` steps at the shipped creature skill rate, the top bar names what each living rival is studying and, once a rival falls, the side that felled it, the map repeating the study label over that rival's heart; its creatures eat at their own Hatchery, sleep in their own Lair, train in their own rooms, cast their shipped creature spells at intruders out of melee reach and mend wounded allies in front of them |
| Wild creatures | **working** — the map's own record-198 creatures are staged as the neutral player's units and fight heroes and Keeper creatures alike; 86 of the campaign's 88 records are staged (two hero-type Fairies are left out) |

## Build

```sh
cargo build --release
```

Requires a Rust toolchain (1.75+). The core, the rule and level readers and the terminal
front end use only the standard library. The native GUI adds `winit`,
`softbuffer`, `font8x8` and `png`; it needs a display server (X11 or Wayland)
and is absent from headless builds in effect, though it still compiles. Audio
playback is delegated to an installed system player.

## Asset tools

```sh
# Summarise every archive
cargo run --release -- inspect "/path/to/Dungeon Keeper 2/Data"

# List one archive
cargo run --release -- wad list "/path/to/Dungeon Keeper 2/Data/EngineTextures.WAD"

# Extract every entry (paths preserved, traversal rejected)
cargo run --release -- wad extract "/path/to/Dungeon Keeper 2/Data/Frontend.WAD" out/frontend

# Decode every PSFB sprite sheet to one PNG per frame
cargo run --release -- wad sprites "/path/to/Dungeon Keeper 2/Data/Sprite.WAD" out/sprites

# List the scripted camera paths and their keyframes
cargo run --release -- wad paths "/path/to/Dungeon Keeper 2/Data/Paths.WAD"

# List the game's real rule tables
cargo run --release -- tables "/path/to/Dungeon Keeper 2/Data/editor"

# Print the recovered creature fields from the shipped records
cargo run --release -- tables "/path/to/Dungeon Keeper 2/Data/editor" --creatures

# List the install's own high-score table
cargo run --release -- hiscores
```

Example:

```
creatures        Creatures.kwd          44 records x  5449 bytes  Imp, Prince Tristran, Bile Demon, Mistress, Warlock, Dark Elf

shipped creature stats (health 0x0F0C, damage 0x0F14, pay 0x0F1C):
  Imp                      health   50.0  damage   3.0  pay    0
  Bile Demon               health  600.0  damage  52.5  pay  600
  Black Knight             health  400.0  damage  40.0  pay  750
  ...
```

## Layout

```
crates/freedkii-wad     DWFB archive reader, asset classification, tests
crates/freedkii-kwd     .kwd rule-table reader (creatures, rooms, spells, ...)
crates/freedkii-level   .kld level-map reader and world construction
crates/freedkii-core    the game: rules, map, simulation, save format (no I/O, no clock)
crates/freedkii-render  framebuffer, procedural dungeon art, PNG encoder
crates/freedkii-gui     native window: isometric view, camera, minimap, HUD, input, real-time loop
crates/freedkii-audio   .sdt sound banks, FFmpeg decoding, fallback cue synthesis
crates/freedkii-cli     the `freedkii` binary: gui, play, render, sound, inspect, wad, tables
scripts/                example playthrough scripts
```

`freedkii-core` has no clock, no threads and no I/O, so results are identical
across platforms.

## Test

```sh
cargo test --workspace

# Also validate the asset readers against a real install:
DK2_DATA="/path/to/Dungeon Keeper 2/Data" cargo test --workspace -- --nocapture
```

The real-install tests skip with a message when `DK2_DATA` is unset; they never
pass silently.

The suite covers the asset readers, the `.kld` level reader, the PNG and WAV
encoders, the isometric
projection and a full GUI frame, digging, mining,
building costs, mana and research income, summon gating, levelling, trap
damage, doors blocking heroes until broken, creature needs and room jobs,
possession, carrying and slapping, drop-stun, portal attraction, guardian and
Portal Gem victory, starvation, prison conversion, determinism, save/load
round-trips, difficulty scaling, army carry-over, an idle player losing, a
scripted player winning, all twenty campaign levels being winnable, every one
of the install's maps stepping without a panic and loading the same way twice,
a shipped skirmish map's rival heart being razed by the Keeper's own army
to win it, and an ordered group marching across a shipped map to raze one.

## AI assistance

FreeDKII is partly created using **Freebuff** and **Codebuff**, AI coding
tools. Large parts of the code, including the native GUI and its tests, were
written with their help; the maintainer reviewed, tested and remains
responsible for all of it. AI tools are not credited as commit authors.

## Legal

Dungeon Keeper is a trademark of Electronic Arts. FreeDKII redistributes
neither the game's code nor its assets and is intended for use with a legally
obtained copy.
