# Tremor and Inferno: the recovered area rule

Evidence notes for replacing the port's old world-wide damage with the
landing-point area rule the retail handlers actually run. All addresses are
in `DKII.exe` (SHA-256
`93e826a142f677ef5120699feddb0572799d93399167ef1d05ec4b48a8b2a342`); table
offsets are into the shipped `.kwd` records (header 56 bytes; `Shots.kwd`
stride 239, `KeeperSpells.kwd` stride 406).

## How a cast picks its numbers

`FUN_004b2a40` (CastSpell) resolves the keeper spell's shot and picks the
amount pair by whether the click named a thing: the runtime spell's
`+0x42`/`+0x43` (record `+0xD0`, bare) against `+0x4B`/`+0x4C` (record
`+0x114`, targeted). It writes the chosen amount into **both** `Data1`
(thing `+0x13c`) and `Data2` (thing `+0x140`), the shot id byte into the
thing's type, and spawns the shot at the target thing's position (`+0x1a`).

Shipped pairs (`KeeperSpells.kwd` idx5/7/8): Thunderbolt 150 bare / 200
targeted, Tremor 5 / 7, Inferno 100 / 125. (`Shots.kwd` record `+0x98` —
Inferno 100, Tremor 64 — is the fallback for a shot spawned without a keeper
spell; the record copier `0x564990` puts the definition at record `+0x88`,
`+0x98` → def `+0x120`, `+0xbc` → thing health `+0x40` (Inferno 30, Tremor
10), and byte `+0xc7` is the handler slot (Tremor 27, Inferno 30).)

## The shared area walk (0x4a9e20)

Both handlers call this walk with the shot in `ecx`, owner word
`[shot+0x28]`, an amount and a radius. `r = radius >> 12`; the threshold is
`radius * r`. It counts things passing the filter `FUN_004b58c0` (not the
same owner; alliance byte at owner `+0x1ae` zero) with scaled squared
distance below the threshold and `FUN_00449e70` line-of-sight nonzero. If
the count is nonzero a second pass at radius `max(1, r-1)` tiles calls
`FUN_0045b970(amount / count, shotid)`, which adds the share to the target's
short at `+0x517` — the dread accumulator (see `docs/reversing-dkii-exe.md`
~1377) — and sets `+0x526` when the share exceeds the word at `+0x528`.

Both handlers pass the radius **raw**, where the walk expects a 12.12
value, so `r = raw >> 12` is 0 for the shipped amounts and the walk is
inert as shipped. (Inferno's call site disassembly at `0x4a658e` pushes the
raw register with no `shl 12`.)

## Tremor (handler 0x4a6230)

Pushes literal radius `2`, the definition word at `+0x52` (record `+0xc4`;
shot 24) and the shot word, then calls the walk. Shot 24's `+0xc4` is 0
(58 of 60 shots are 0; only shots 16 and 23 differ), so as shipped the walk
adds nothing to any dread accumulator, and the `>> 12` makes its first
pass empty anyway. Tremor then spawns its effect through `0x5047f0`
(position `shot+0x1a`, `Data2 << 12`, `Data1 * [0x6dd618]`). **Tremor deals
no health damage at all.** The port does not model the `+0x517` accumulator
(its dread is a sampled panic counter), so Tremor spends its mana and
shakes the landing point; its 5/7 tiers reach only the effect spawn's
cadence/size arguments, which the port does not model either.

## Inferno (handler 0x4a6550)

Two passes. First the shared walk with the definition amount word
(`+0x52`, shot 15 record `+0xc4` = 0) and the raw `Data2` as radius — inert,
as above, and dread-only in any case. Then Inferno's own tile loop: it
walks the square of `Data2` (`+0x140`) tiles around the landing point,
clamped to the map, and for every thing passing its qualifiers (byte
`[thing+0x12] == 0`; the definition dword at `+0x686` damages when bit
`0x20` is clear **or** bit `0x2000` is set) with scaled distance below
`Data2²` (halved via `sar` when `[shot+0x12c] == 1`), it calls
`FUN_00486be0(1, owner)` then `FUN_004a98b0(-Data1, ...)` — the **full**
tier amount, no split, and no line-of-sight test.

Because CastSpell writes the same amount to `Data1` and `Data2`, the tier
amount is both the damage and the radius: **100 tiles on a bare cast, 125
when the click names a thing**, centred on the shot's landing point. On the
port's 40x24 map that covers the realm either way, so the radius is
recovered but the practical reach matches the old world-wide damage for
Inferno only.

## What the port does

- Aimed cast centred on the clicked tile (recovered: the shot spawns at the
  target thing's position, and both handlers work from `shot+0x1a`). A click
  with no hero in radius still succeeds and lands there.
- Bare cast centred on the nearest living hero — a labelled port-policy
  stand-in, as for Thunderbolt; the original has no bare-cast centre to
  recover because the Hand always names something.
- Inferno: 100 bare / 125 aimed HP damage to living heroes within
  Chebyshev ±radius of the centre **and** Euclidean distance ≤ radius
  (the tile square plus the walk's scaled circle). The handler's flag
  filters (`+0x12`, `+0x686`) are simplified to "every living hero"; there
  is no line-of-sight test in either version.
- Tremor: no HP damage, mana spent.

Deliberately not modelled: the `+0x517` dread accumulator and its split
share, Inferno's `sar` halving when `[shot+0x12c] == 1`, and the effect
spawns.

## GUI palette names (related, resolved earlier)

Spaced names wrap over the palette slot's two lines ("SALAMANDER" is one
word, so it still truncates to `SALAM..` via `palette_lines()` →
`fit(name, 7)`). This is the existing pinned behaviour
(`spaced_palette_names_use_both_lines`); the slot has no room for a full
long name at a legible icon size, so the truncation stands as documented.
