#!/usr/bin/env python3
"""Generate FreeDKII's original art pack with fal.ai.

The port must never ship artwork copied from a retail Dungeon Keeper II
install.  This tool draws every visual asset from scratch: it asks a text to
image model for a generic dark-fantasy subject, keys the flat backdrop out of
creature and prop sprites, and records the model, prompt, seed and digest of
every file in ``assets/art/manifest.json`` so the provenance of the pack is
auditable.

Nothing here reads the retail install, and no prompt names Dungeon Keeper, its
creatures or its artists.  The subjects are described generically ("a small
horned goblin miner", "a stone dungeon floor"), so the output is new work.

Usage::

    python3 tools/fal_art.py plan
    python3 tools/fal_art.py generate                 # everything
    python3 tools/fal_art.py generate --set creatures
    python3 tools/fal_art.py generate --only creature.imp --force
    python3 tools/fal_art.py selftest

``FAL_KEY`` must be set for ``generate``.  ``plan`` and ``selftest`` run
offline.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
import time
import urllib.error
import urllib.request
from collections import deque
from pathlib import Path

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "assets" / "art"
MANIFEST = OUT / "manifest.json"

QUEUE = "https://queue.fal.run"
DEFAULT_MODEL = "fal-ai/flux/schnell"
MANIFEST_VERSION = 1

# A flat, saturated backdrop is the one colour a hand-painted fantasy subject
# is unlikely to contain, so it keys cleanly.  The keyer samples the actual
# border colour instead of assuming this exact value survived the model.
KEY_COLOUR = (255, 0, 255)

SPRITE_STYLE = (
    "hand-painted late-1990s dark fantasy strategy game sprite, single subject, "
    "full body, three-quarter view, centred, strong readable silhouette, "
    "warm rim light, rich saturated palette, crisp edges, "
    "isolated on a flat solid magenta background, no shadow, no ground plane, "
    "no text, no border, no interface"
)

TILE_STYLE = (
    "hand-painted dark fantasy dungeon texture, seamless tileable, "
    "top-down orthographic, even diffuse lighting, no vignette, "
    "no text, no border, no interface"
)

# ---------------------------------------------------------------------------
# The inventory.  Keys are stable: the renderer looks art up by these names.
# ---------------------------------------------------------------------------

TILES = {
    "rock": "bare dark slate bedrock, chisel marks, cold blue-grey stone",
    "dirt": "packed cave earth, small stones and roots, warm brown",
    "water": "deep dark underground water, faint ripples, teal reflections",
    "lava": "molten lava, glowing orange cracks between black crust",
    "floor": "worn flagstone dungeon floor, grey stone slabs",
    "gold": "gold ore veins running through dark rock",
    "gems": "cluster of glowing blue crystals in dark rock",
    "heart": "dark ritual flagstones with a faint red rune circle",
    "hero_gate": "ornate stone archway threshold with violet light",
    "wooden_bridge": "wooden plank bridge deck, iron nails, top-down",
    "stone_bridge": "stone block bridge deck, mortar joints, top-down",
    "door": "wooden dungeon doorway threshold, iron studs, top-down",
}

ROOMS = {
    "treasury": "stone floor strewn with gold coins and a strongbox",
    "lair": "stone floor with straw bedding and a rough blanket",
    "training_room": "sanded training pit with scuffed stone",
    "hatchery": "mossy stone floor with fungus and eggs",
    "library": "stone floor with scattered parchment and ink stains",
    "guard_room": "stone floor with a red banner and weapon rack",
    "workshop": "stone floor with an anvil, hammer and metal scraps",
    "casino": "stone floor with a gambling table, cards and dice",
    "temple": "stone floor with a low altar, candles and incense",
    "prison": "stone floor with iron cage bars and chains",
    "combat_pit": "bloodstained sand arena floor",
    "graveyard": "dark soil with gravestones and bone fragments",
    "torture_chamber": "stone floor with chains, a rack and iron tools",
    "wooden_bridge": "wooden plank bridge deck, iron nails, top-down",
    "stone_bridge": "stone block bridge deck, mortar joints, top-down",
}

CREATURES = {
    "imp": "a small horned goblin miner with a pickaxe and leather apron",
    "goblin": "a wiry green goblin warrior with a rusty cleaver",
    "skeleton": "a skeleton warrior in corroded mail with a notched sword",
    "warlock": "a hooded warlock in violet robes holding a gnarled staff",
    "dark_elf": "a pale dark elf archer in black leather with a longbow",
    "mistress": "a tall armoured mistress with a barbed whip",
    "troll": "a hulking grey troll with a club and tusks",
    "salamander": "a fire salamander, orange scales, ember breath",
    "vampire": "a gaunt vampire noble in a crimson cloak",
    "bile_demon": "a bloated green demon with horns and a cleaver",
    "black_knight": "a black-armoured knight with a greatsword and horned helm",
    "dark_angel": "a fallen angel with ragged black wings and a pale blade",
    "horny": "a towering red demon lord with horns, wings and a flaming sword",
}

HEROES = {
    "guard": "a human town guard in chainmail with a spear and shield",
    "thief": "a hooded thief in dark leathers with two daggers",
    "dwarf": "a stout dwarf warrior with a warhammer and braided beard",
    "elven_archer": "an elven archer in green and gold with a recurve bow",
    "knight": "a knight in polished plate with a sword and kite shield",
    "monk": "a bald monk in brown robes with a quarterstaff",
    "wizard": "an old wizard in blue robes with a tall hat and staff",
    "fairy": "a tiny winged fairy glowing with pale light",
    "giant": "a huge bare-chested giant with a boulder club",
    "black_knight_hero": "a grim knight in blackened plate with a longsword",
    "firefly": "a small glowing insect with trailing sparks",
    "rogue": "a masked rogue in a grey cloak with a short sword",
    "chicken": "a plump white chicken, comically surprised",
}

TRAPS = {
    "spike": "a floor spike trap, steel spikes thrusting up from a plate",
    "lightning": "a floor lightning trap, copper coils crackling with arcs",
    "gas": "a floor gas trap, a brass vent leaking green vapour",
    "fireburst": "a floor flame trap, a nozzle with a burst of fire",
    "boulder": "a rolling boulder trap, a carved stone sphere on a ramp",
    "alarm": "a floor alarm trap, a brass bell and a trip plate",
    "sentry": "a floor sentry trap, a mounted crossbow on a pivot",
    "freeze": "a floor frost trap, a blue crystal vent with ice shards",
    "fear": "a floor fear trap, a skull idol radiating purple mist",
    "trigger": "a floor trigger plate, a simple rune-marked pressure pad",
    "guard_post": "a guard post, a spear rack and a warning horn",
}

DOORS = {
    "wooden": "a heavy wooden door with iron bands",
    "steel": "a riveted steel door",
    "braced": "a reinforced wooden door with cross braces",
    "magic": "a stone door carved with glowing blue runes",
    "secret": "a stone door disguised as a plain wall section",
    "barricade": "a spiked wooden barricade",
    "hero_barricade": "a palisade barricade with white banners",
    "hero_portcullis": "an iron portcullis with a white banner",
}

PROPS = {
    "gold_pile": "a heap of gold coins and a few gems",
    "heart": "a huge pulsing red crystal heart on a stone base",
    "portal": "a stone portal arch with swirling violet energy",
    "torch": "a wall torch with a burning flame",
    "brazier": "a stone brazier with burning coals",
}


def inventory() -> list[dict]:
    """Every asset the pack must contain, in generation order."""
    items: list[dict] = []

    def add(key: str, group: str, kind: str, prompt: str, size: int) -> None:
        items.append(
            {
                "key": key,
                "set": group,
                "kind": kind,
                "prompt": prompt,
                "size": size,
            }
        )

    for name, subject in TILES.items():
        add(f"tile.{name}", "tiles", "tile", f"{subject}, {TILE_STYLE}", 256)
    for name, subject in ROOMS.items():
        add(f"room.{name}", "rooms", "tile", f"{subject}, {TILE_STYLE}", 256)
    for name, subject in CREATURES.items():
        add(f"creature.{name}", "creatures", "sprite", f"{subject}, {SPRITE_STYLE}", 512)
    for name, subject in HEROES.items():
        add(f"hero.{name}", "heroes", "sprite", f"{subject}, {SPRITE_STYLE}", 512)
    for name, subject in TRAPS.items():
        add(f"trap.{name}", "traps", "sprite", f"{subject}, {SPRITE_STYLE}", 384)
    for name, subject in DOORS.items():
        add(f"door.{name}", "doors", "sprite", f"{subject}, {SPRITE_STYLE}", 384)
    for name, subject in PROPS.items():
        add(f"prop.{name}", "props", "sprite", f"{subject}, {SPRITE_STYLE}", 512)
    return items


# ---------------------------------------------------------------------------
# Image work
# ---------------------------------------------------------------------------


def _border_pixels(rgb: np.ndarray) -> np.ndarray:
    top = rgb[0, :, :]
    bottom = rgb[-1, :, :]
    left = rgb[:, 0, :]
    right = rgb[:, -1, :]
    return np.concatenate([top, bottom, left, right], axis=0)


def key_background(image: Image.Image, tolerance: float = 70.0) -> Image.Image:
    """Make the flat backdrop transparent.

    Only backdrop-coloured pixels *connected to the border* are removed, so a
    magenta highlight inside the subject survives.  The rim is un-premultiplied
    against the sampled backdrop colour, which removes the magenta fringe a
    hard key would leave.
    """
    rgb = np.asarray(image.convert("RGB")).astype(np.float32)
    height, width, _ = rgb.shape
    border = _border_pixels(rgb)
    backdrop = np.median(border, axis=0)

    distance = np.sqrt(((rgb - backdrop) ** 2).sum(axis=2))
    candidate = distance <= tolerance

    # Flood fill the candidate mask from every border pixel.
    background = np.zeros((height, width), dtype=bool)
    queue: deque[tuple[int, int]] = deque()
    for x in range(width):
        for y in (0, height - 1):
            if candidate[y, x] and not background[y, x]:
                background[y, x] = True
                queue.append((y, x))
    for y in range(height):
        for x in (0, width - 1):
            if candidate[y, x] and not background[y, x]:
                background[y, x] = True
                queue.append((y, x))
    while queue:
        y, x = queue.popleft()
        for dy, dx in ((1, 0), (-1, 0), (0, 1), (0, -1)):
            ny, nx = y + dy, x + dx
            if 0 <= ny < height and 0 <= nx < width and candidate[ny, nx] and not background[ny, nx]:
                background[ny, nx] = True
                queue.append((ny, nx))

    # Soft rim: one pixel outside the solid subject gets partial alpha from how
    # far its colour sits from the backdrop.
    solid = ~background
    grown = np.zeros_like(solid)
    grown[1:, :] |= solid[:-1, :]
    grown[:-1, :] |= solid[1:, :]
    grown[:, 1:] |= solid[:, :-1]
    grown[:, :-1] |= solid[:, 1:]
    rim = grown & background

    alpha = np.where(solid, 255.0, 0.0)
    alpha[rim] = np.clip((distance[rim] - tolerance) / 40.0 * 255.0, 0.0, 255.0)

    # Un-premultiply the rim so the magenta does not bleed into the edge.
    safe = np.maximum(alpha, 1.0)[..., None] / 255.0
    straight = np.clip((rgb - (1.0 - safe) * backdrop) / safe, 0.0, 255.0)
    out = np.where(solid[..., None], rgb, straight)

    rgba = np.dstack([out, alpha]).astype(np.uint8)
    return Image.fromarray(rgba, "RGBA")


def trim(image: Image.Image, padding: float = 0.03) -> Image.Image:
    """Crop to the visible subject, keeping a small even margin."""
    alpha = np.asarray(image.getchannel("A"))
    rows = np.where(alpha.max(axis=1) > 8)[0]
    columns = np.where(alpha.max(axis=0) > 8)[0]
    if rows.size == 0 or columns.size == 0:
        return image
    top, bottom = int(rows[0]), int(rows[-1]) + 1
    left, right = int(columns[0]), int(columns[-1]) + 1
    cropped = image.crop((left, top, right, bottom))
    pad = int(round(max(cropped.width, cropped.height) * padding))
    canvas = Image.new("RGBA", (cropped.width + pad * 2, cropped.height + pad * 2), (0, 0, 0, 0))
    canvas.paste(cropped, (pad, pad))
    return canvas


def fit(image: Image.Image, size: int) -> Image.Image:
    """Scale so the longest side is ``size``, preserving aspect."""
    scale = size / max(image.width, image.height)
    if scale >= 1.0:
        return image
    target = (max(1, round(image.width * scale)), max(1, round(image.height * scale)))
    return image.resize(target, Image.LANCZOS)


def make_tileable(image: Image.Image) -> Image.Image:
    """Mirror the image into a 2x2 block and keep the centre.

    The result repeats without a visible seam in either axis.  It costs half
    the resolution, which is why tiles are generated at twice their final size.
    """
    image = image.convert("RGB")
    width, height = image.size
    block = Image.new("RGB", (width * 2, height * 2))
    block.paste(image, (0, 0))
    block.paste(image.transpose(Image.FLIP_LEFT_RIGHT), (width, 0))
    block.paste(image.transpose(Image.FLIP_TOP_BOTTOM), (0, height))
    block.paste(image.transpose(Image.ROTATE_180), (width, height))
    left = width // 2
    top = height // 2
    return block.crop((left, top, left + width, top + height))


def prepare(image: Image.Image, kind: str, size: int) -> Image.Image:
    if kind == "tile":
        return fit(make_tileable(image), size)
    return fit(trim(key_background(image)), size)


# ---------------------------------------------------------------------------
# fal.ai
# ---------------------------------------------------------------------------


def _request(url: str, payload: dict | None = None) -> dict:
    key = os.environ.get("FAL_KEY") or os.environ.get("FAL_API_KEY")
    if not key:
        raise SystemExit("FAL_KEY is not set; export it before generating art")
    data = None if payload is None else json.dumps(payload).encode()
    request = urllib.request.Request(
        url,
        data=data,
        headers={
            "Authorization": f"Key {key}",
            "Content-Type": "application/json",
        },
        method="GET" if payload is None else "POST",
    )
    try:
        with urllib.request.urlopen(request, timeout=120) as response:
            return json.loads(response.read().decode())
    except urllib.error.HTTPError as error:
        body = error.read().decode(errors="replace")
        raise SystemExit(f"fal.ai {error.code}: {body}") from error


def generate_one(model: str, prompt: str, seed: int, size: int) -> tuple[bytes, str]:
    """Submit one prompt, wait for the queue, return the PNG bytes and URL."""
    submitted = _request(
        f"{QUEUE}/{model}",
        {
            "prompt": prompt,
            "image_size": {"width": size, "height": size},
            "num_images": 1,
            "seed": seed,
            "enable_safety_checker": False,
        },
    )
    status_url = submitted.get("status_url")
    response_url = submitted.get("response_url")
    if not status_url or not response_url:
        raise SystemExit(f"unexpected fal.ai reply: {submitted}")

    deadline = time.time() + 300
    while time.time() < deadline:
        status = _request(status_url)
        if status.get("status") == "COMPLETED":
            break
        if status.get("status") in {"FAILED", "CANCELLED"}:
            raise SystemExit(f"fal.ai job {status.get('status')}: {status}")
        time.sleep(1.5)
    else:
        raise SystemExit("fal.ai job did not finish within five minutes")

    result = _request(response_url)
    images = result.get("images") or []
    if not images:
        raise SystemExit(f"fal.ai returned no image: {result}")
    url = images[0]["url"]
    with urllib.request.urlopen(url, timeout=120) as response:
        return response.read(), url


# ---------------------------------------------------------------------------
# Manifest
# ---------------------------------------------------------------------------


def load_manifest() -> dict:
    if MANIFEST.exists():
        return json.loads(MANIFEST.read_text())
    return {
        "version": MANIFEST_VERSION,
        "license": (
            "Original artwork generated for FreeDKII. No retail Dungeon Keeper II "
            "artwork is included; every file was produced from the prompt recorded "
            "beside it."
        ),
        "assets": {},
    }


def save_manifest(manifest: dict) -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    manifest["assets"] = dict(sorted(manifest["assets"].items()))
    temporary = MANIFEST.with_suffix(".json.tmp")
    temporary.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
    temporary.replace(MANIFEST)


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


# ---------------------------------------------------------------------------
# Commands
# ---------------------------------------------------------------------------


def command_plan(args: argparse.Namespace) -> int:
    items = inventory()
    groups: dict[str, list[dict]] = {}
    for item in items:
        groups.setdefault(item["set"], []).append(item)
    for group, entries in groups.items():
        print(f"{group}: {len(entries)}")
        for entry in entries:
            print(f"  {entry['key']:<28} {entry['kind']:<6} {entry['size']}px")
    print(f"\n{len(items)} assets -> {OUT.relative_to(ROOT)}")
    return 0


def command_generate(args: argparse.Namespace) -> int:
    items = inventory()
    if args.set:
        items = [item for item in items if item["set"] in args.set]
    if args.only:
        wanted = {name.strip() for name in args.only.split(",") if name.strip()}
        unknown = wanted - {item["key"] for item in inventory()}
        if unknown:
            raise SystemExit(f"unknown asset keys: {', '.join(sorted(unknown))}")
        items = [item for item in items if item["key"] in wanted]
    if not items:
        raise SystemExit("no assets selected")

    manifest = load_manifest()
    if args.dry_run:
        for item in items:
            print(f"would generate {item['key']} ({item['kind']}, {item['size']}px)")
        print(f"{len(items)} assets, model {args.model}")
        return 0

    failures: list[str] = []
    for index, item in enumerate(items, start=1):
        target = OUT / item["set"] / f"{item['key'].split('.', 1)[1]}.png"
        if target.exists() and not args.force:
            print(f"[{index}/{len(items)}] {item['key']}: present, skipped")
            continue
        seed = args.seed + index
        print(f"[{index}/{len(items)}] {item['key']}: generating (seed {seed})")
        try:
            raw, url = generate_one(args.model, item["prompt"], seed, item["size"] * 2)
            image = Image.open(__import__("io").BytesIO(raw))
            prepared = prepare(image, item["kind"], item["size"])
            target.parent.mkdir(parents=True, exist_ok=True)
            prepared.save(target, "PNG", optimize=True)
            manifest["assets"][item["key"]] = {
                "path": str(target.relative_to(ROOT)),
                "set": item["set"],
                "kind": item["kind"],
                "width": prepared.width,
                "height": prepared.height,
                "sha256": digest(target.read_bytes()),
                "model": args.model,
                "prompt": item["prompt"],
                "seed": seed,
                "source_url": url,
            }
            save_manifest(manifest)
        except SystemExit as error:
            print(f"  failed: {error}")
            failures.append(item["key"])
        except Exception as error:  # noqa: BLE001 - report and keep going
            print(f"  failed: {error}")
            failures.append(item["key"])

    if failures:
        print(f"\n{len(failures)} failed: {', '.join(failures)}")
        return 1
    print(f"\nwrote {len(items)} assets to {OUT.relative_to(ROOT)}")
    return 0


def command_selftest(args: argparse.Namespace) -> int:
    """Exercise the keyer and the tiler without touching the network."""
    canvas = Image.new("RGB", (128, 128), KEY_COLOUR)
    for y in range(40, 88):
        for x in range(40, 88):
            canvas.putpixel((x, y), (200, 60, 40))
    keyed = key_background(canvas)
    assert keyed.getpixel((0, 0))[3] == 0, "corner should be transparent"
    assert keyed.getpixel((64, 64))[3] == 255, "subject should be opaque"
    assert keyed.getpixel((64, 64))[:3] == (200, 60, 40), "subject colour must survive"

    # A magenta highlight inside the subject is not connected to the border.
    canvas.putpixel((64, 64), KEY_COLOUR)
    keyed = key_background(canvas)
    assert keyed.getpixel((64, 64))[3] == 255, "enclosed key colour must survive"

    trimmed = trim(keyed)
    assert trimmed.width < 128 and trimmed.height < 128, "trim should crop"

    tile = Image.new("RGB", (64, 64))
    for y in range(64):
        for x in range(64):
            tile.putpixel((x, y), (x * 4, y * 4, 90))
    tiled = make_tileable(tile)
    assert tiled.size == (64, 64)
    left = [tiled.getpixel((0, y)) for y in range(64)]
    right = [tiled.getpixel((63, y)) for y in range(64)]
    assert left == right, "mirrored tile must wrap horizontally"

    print("selftest: keying, trimming and tiling behave")
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)

    plan = sub.add_parser("plan", help="list the inventory without generating")
    plan.set_defaults(func=command_plan)

    generate = sub.add_parser("generate", help="generate missing assets")
    generate.add_argument("--set", action="append", help="limit to a set (repeatable)")
    generate.add_argument("--only", help="comma-separated asset keys")
    generate.add_argument("--force", action="store_true", help="redraw existing files")
    generate.add_argument("--dry-run", action="store_true")
    generate.add_argument("--model", default=DEFAULT_MODEL)
    generate.add_argument("--seed", type=int, default=1000)
    generate.set_defaults(func=command_generate)

    selftest = sub.add_parser("selftest", help="check keying and tiling offline")
    selftest.set_defaults(func=command_selftest)

    args = parser.parse_args(argv)
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
