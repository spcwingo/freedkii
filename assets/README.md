# FreeDKII's original art pack

Everything under `assets/art` is new work generated for this port. No file is
copied, traced or recoloured from a retail Dungeon Keeper II install, and no
prompt names Dungeon Keeper, its creatures or its artists. The pack is what a
shipped build draws from, so the game does not need EA's artwork to run.

## Layout

```
assets/art/
  manifest.json            provenance for every generated file
  tiles/<name>.png         terrain and floor textures, 256 px
  rooms/<name>.png         one floor per room, 256 px
  creatures/<name>.png     one sprite per creature, 512 px, transparent
  heroes/<name>.png        one sprite per hero, 512 px, transparent
  traps/<name>.png         one sprite per trap, 384 px, transparent
  doors/<name>.png         one sprite per door, 384 px, transparent
  props/<name>.png         heart, gold pile, portal, torch, brazier
  front/<name>.png         logo, first screen, menu hall, campaign map,
                           menu button plates (plain and selected)
  front/vignette_<n>.png   one framed picture per realm, numbers 1 to 20
  icon_room/<name>.png     build-menu icon per room, 128 px
  icon_creature/<name>.png build-menu icon per creature, 128 px
  icon_spell/<name>.png    spell-book icon per spell, 128 px
  icon_tab/<name>.png      the four panel tabs, 96 px
  font/face.png            a specimen of the typeface, never loaded by the game
```

A sprite's key is `<set>.<name>`: `creature.imp`, `tile.rock`,
`front.logo`, `icon_room.treasury`, `icon_tab.spells`. The front end looks the
key up in `ArtPack` (`crates/freedkii-gui/src/lib.rs`) and prefers it over the
retail art. A key the pack does not carry falls back to the retail picture and
then to the procedural shapes, so a partial pack is still playable.

## Generating

```sh
export FAL_KEY=...            # https://fal.ai/dashboard/keys
python3 tools/fal_art.py plan # the inventory, offline
python3 tools/fal_art.py generate
```

`generate` is resumable: it skips files that already exist, so an interrupted
run continues where it stopped. `--set creatures`, `--only creature.imp` and
`--force` narrow or repeat work. `--model` defaults to `fal-ai/flux/dev`.

Every file is drawn at 1024 px and then prepared:

* sprites get their backdrop removed by `fal-ai/birefnet/v2` (falling back to
  the offline chroma keyer), are trimmed to the subject and scaled down with
  Lanczos filtering;
* tiles lose the vignetted border and have their soft lighting gradient
  flattened so it does not repeat, and their opposite edges are faded into one
  another so a repeated tile has no seam;
* wide pictures — the title screen, backdrop, campaign map and vignettes — are
  drawn at 16:9 and only scaled.

`manifest.json` records the model, prompt, seed, source URL and SHA-256 of every
asset, so the provenance of the pack can be checked without regenerating it.

## The typeface

`tools/make_font.py` designs the port's own 5×8 pixel face and writes it into
`crates/freedkii-gui/src/font_face.rs` as data, plus a specimen at
`assets/art/font/face.png`. The renderer builds the small, label and heading
sizes by scaling the face 1×, 2× and 3×, so no retail `.bf4` file is needed for
any printable ASCII character; a shipped font is only laid underneath to cover
anything outside ASCII. Edit the glyph table in the tool, not the generated
Rust.

## What the pack does not cover yet

Sound and the `.tgq` cutscenes are not part of the pack; they need new
recordings rather than generated pictures. `freedkii-audio` already covers the
gap for sound: `Library` plays the install's `.sdt` bank when one is present,
and `wav`/`write_bank` synthesise a deterministic wave for each of the nine
cues (`dig`, `mined`, `build`, `summon`, `cast`, `herofell`, `trap`, `victory`,
`defeat`) so the game has sound with no install and no sample library. Replacing
those with recorded cues means writing the nine files and pointing the cue
lookup at them; the music and the briefing films have no such stand-in yet.
