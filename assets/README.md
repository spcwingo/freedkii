# FreeDKII's original art pack

Everything under `assets/art` is new work generated for this port. No file is
copied, traced or recoloured from a retail Dungeon Keeper II install, and no
prompt names Dungeon Keeper, its creatures or its artists. The pack is what a
shipped build draws the dungeon from, so the game does not need EA's artwork to
run.

## Layout

```
assets/art/
  manifest.json          provenance for every file
  tiles/<name>.png       terrain and floor textures, 256 px, seamless
  rooms/<name>.png       one floor per room, 256 px, seamless
  creatures/<name>.png   one sprite per creature, 512 px, transparent
  heroes/<name>.png      one sprite per hero, 512 px, transparent
  traps/<name>.png       one sprite per trap, 384 px, transparent
  doors/<name>.png       one sprite per door, 384 px, transparent
  props/<name>.png       heart, gold pile, portal, torch, brazier
```

A sprite's key is `<set>.<name>`: `creature.imp`, `tile.rock`,
`room.treasury`, `trap.spike`, `door.magic`, `prop.heart`. The front end looks
the key up in `ArtPack` (`crates/freedkii-gui/src/lib.rs`) and prefers it over
the retail mesh or texture. A key the pack does not carry falls back to the
retail art, then to the procedural shapes, so a partial pack is still playable.

## Generating

```sh
export FAL_KEY=...            # https://fal.ai/dashboard/keys
python3 tools/fal_art.py plan # the inventory, offline
python3 tools/fal_art.py generate
```

`generate` is resumable: it skips files that already exist, so an interrupted
run continues where it stopped. `--set creatures`, `--only creature.imp` and
`--force` narrow or repeat work. `--model` defaults to `fal-ai/flux/schnell`;
`fal-ai/flux/dev` gives cleaner sprites at a higher price.

Each file is written at twice its final size, then:

* sprites are keyed against the flat magenta backdrop, trimmed to the subject
  and scaled down with Lanczos filtering;
* tiles are mirrored into a 2×2 block and cropped back to the centre, which
  makes them repeat without a seam.

`manifest.json` records the model, prompt, seed, source URL and SHA-256 of every
asset, so the provenance of the pack can be checked without regenerating it.

## What the pack does not cover yet

The in-game dungeon is covered. The front end still reads the retail
`Frontend.WAD` and `EngineTextures.WAD` for the logo, title screen, button
frames, level vignettes, campaign map, panel icons and the `.bf4` typefaces,
and cutscenes still come from the install's `.tgq` files. Those are the next
art sets: they need their own prompts and, for the fonts, a new bitmap face
rather than a generated picture.
