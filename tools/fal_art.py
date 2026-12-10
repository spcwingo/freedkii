#!/usr/bin/env python3
"""Generate FreeDKII's original art pack with fal.ai.

The port must never ship artwork copied from a retail Dungeon Keeper II
install.  This tool draws every visual asset from scratch: it asks a text to
image model for a generic dark-fantasy subject, cuts the backdrop out of
creature and prop sprites with a segmentation model, and records the model,
prompt, seed and digest of every file in ``assets/art/manifest.json`` so the
provenance of the pack is auditable.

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
import io
import json
import os
import sys
import time
import urllib.error
import urllib.request
from collections import deque
from pathlib import Path

import numpy as np
from PIL import Image, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "assets" / "art"
MANIFEST = OUT / "manifest.json"

QUEUE = "https://queue.fal.run"
DEFAULT_MODEL = "fal-ai/flux/dev"
CUTOUT_MODEL = "fal-ai/birefnet/v2"
MANIFEST_VERSION = 1

# Every image is drawn at this size and scaled down, so the final asset keeps
# detail that a native 256 px render would lose.
SOURCE_SIZE = 1024

# A flat, saturated backdrop is the one colour a hand-painted fantasy subject
# is unlikely to contain, so it keys cleanly.  The keyer samples the actual
# border colour instead of assuming this exact value survived the model.
KEY_COLOUR = (255, 0, 255)

SPRITE_STYLE = (
    "hand-painted late-1990s dark fantasy strategy game sprite, single subject, "
    "full body, three-quarter view, centred, strong readable silhouette, "
    "warm rim light, rich saturated palette, crisp edges, "
    "isolated on a plain flat neutral background, no shadow, no ground plane, "
    "no text, no border, no interface"
)

# Props are objects, not characters.  Reusing the sprite style made the model
# add a figure holding the object, so props get their own wording.
PROP_STYLE = (
    "hand-painted late-1990s dark fantasy strategy game prop, single object, "
    "centred, strong readable silhouette, warm rim light, rich saturated "
    "palette, crisp edges, isolated on a plain flat neutral background, "
    "no character, no person, no creature, no shadow, no ground plane, "
    "no text, no border, no interface"
)

# "Top-down" and "seamless texture" alone make the model paint a wall.  Framing
# the subject as ground seen from directly above is what produces a floor.
TILE_STYLE = (
    "flat ground filling the entire frame, no walls, no horizon, no perspective, "
    "even diffuse lighting, seamless repeating texture, "
    "no text, no border, no interface"
)

# A room tile has to show its furniture after the bordered 72% of the frame is
# cropped away, so the feature is asked for in the middle.
ROOM_STYLE = (
    TILE_STYLE + ", the room's main feature centred in the middle of the frame, "
    "evenly spaced around it"
)

# ---------------------------------------------------------------------------
# The inventory.  Keys are stable: the renderer looks art up by these names.
# ---------------------------------------------------------------------------

TILES = {
    "rock": "bare dark slate bedrock with chisel marks, cold blue-grey stone",
    "dirt": "packed cave earth with small pebbles and thin roots, warm brown, evenly lit",
    "water": "deep dark underground water with faint ripples, teal reflections",
    "lava": "molten lava with glowing orange cracks between black crust",
    "floor": "worn grey cobblestone paving",
    "gold": "gold ore veins running through dark rock",
    "gems": "a cluster of glowing blue crystals embedded in dark rock",
    "heart": "dark grey ritual flagstones with a faint engraved red rune circle, "
    "subtle, low contrast",
    "hero_gate": "an ornate stone threshold with violet light",
    "wooden_bridge": "a wooden plank bridge deck with iron nails",
    "stone_bridge": "a stone block bridge deck with mortar joints",
    "door": "a wooden doorway threshold with iron studs",
}

ROOMS = {
    "treasury": "a stone floor strewn with gold coins and a strongbox",
    "lair": "a stone floor with straw bedding and a rough blanket",
    "training_room": "a sanded training pit with scuffed sand and a wooden practice dummy",
    "hatchery": "a mossy stone floor with fungus and eggs",
    "library": "a stone floor with scattered parchment sheets, open books and ink stains",
    "guard_room": "a stone floor with a red banner and a weapon rack",
    "workshop": "a stone floor with an anvil, a hammer and metal scraps",
    "casino": "a stone floor with a gambling table, cards and dice",
    "temple": "a stone floor with a low altar, candles and incense",
    "prison": "a stone floor ringed with iron cage bars and hanging chains",
    "combat_pit": "bloodstained sand arena floor",
    "graveyard": "dark soil with gravestones and bone fragments",
    "torture_chamber": "a stone floor with an iron rack in the middle, chains and iron tools around it",
    "wooden_bridge": "a wooden plank bridge deck with iron nails",
    "stone_bridge": "a stone block bridge deck with mortar joints",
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
    "trigger": "a floor trigger plate, a worn carved stone pressure pad with a circular groove",
    "guard_post": "a guard post, a spear rack and a warning horn",
}

DOORS = {
    "wooden": "a heavy wooden door with iron bands",
    "steel": "a riveted steel door",
    "braced": "a reinforced wooden door with cross braces",
    "magic": "a stone door set with a glowing blue circular sigil and embedded crystals",
    "secret": "a stone door disguised as a plain wall section",
    "barricade": "a barricade of sharpened wooden stakes lashed together",
    "hero_barricade": "a barricade of sharpened wooden stakes lashed together with white banners",
    "hero_portcullis": "a heavy iron portcullis gate of thick vertical and horizontal bars with a white banner",
}

PROPS = {
    "gold_pile": "a heap of gold coins and a few gems",
    "heart": "a huge pulsing red crystal heart on a stone base",
    "portal": "a stone portal arch with swirling violet energy",
    "torch": "a wall torch with a burning flame",
    "brazier": "a stone brazier with burning coals",
}

# The front end: the logo, the first screen, the menu hall, the campaign map and
# one framed picture per realm.  None of these name the original game.
FRONT = {
    "logo": (
        "an ornate heraldic emblem of a glowing red crystal heart cradled by two "
        "curved stone horns, dark fantasy game logo crest, centred"
    ),
    "title": (
        "a torch-lit underground stone hall opening onto a great red crystal heart "
        "on a stepped dais, wide cinematic dark fantasy key art"
    ),
    "backdrop": (
        "the shadowed interior of an underground stone hall, tall archways and "
        "distant braziers, moody torchlight, dark vignette"
    ),
    "menu_floor": (
        "aerial view looking straight down at a worn flagstone hall floor, "
        "flat ground filling the entire frame, even diffuse lighting"
    ),
    "button": (
        "an ornate dark bronze and stone blank nameplate plaque, rectangular "
        "with a deep carved border, completely empty flat centre, no lettering, "
        "no inscription, no emblem, front view, straight on"
    ),
    "button_selected": (
        "an ornate dark bronze and stone blank nameplate plaque lit with gold, "
        "rectangular with a deep carved border, completely empty flat centre, "
        "no lettering, no inscription, no emblem, front view, straight on"
    ),
    "campaign_map": (
        "a hand-painted fantasy campaign map on aged parchment seen from above, "
        "coastlines, forests, mountain ranges, rivers and a few small castle "
        "markers, no text, no labels, no letters"
    ),
}

# Twenty realms, one picture each.  The menu draws `front.vignette_<n>`.
VIGNETTES = [
    "a grim castle gatehouse on a windswept cliff at dusk",
    "a flooded crypt with green water and broken pillars",
    "a lava-lit forge hall inside a volcano",
    "a frozen cavern of blue ice and hanging icicles",
    "a ruined temple overgrown with pale mushrooms",
    "a bone-strewn battlefield under a red moon",
    "a sunken cathedral with drifting motes of light",
    "a dwarven mine shaft with glittering ore veins",
    "a dark forest of twisted black trees and mist",
    "a volcano caldera with rivers of fire",
    "a haunted graveyard with leaning headstones",
    "a great library of towering dusty shelves",
    "a desert fortress of sandstone under a burning sky",
    "a glacial fjord with the wrecks of longships",
    "a serpent-infested swamp with rotten walkways",
    "a crystal palace of violet glass spires",
    "a siege camp of tents and banners at night",
    "a mountain pass guarded by colossal statues",
    "a subterranean city of carved stone domes",
    "a throne room of black marble and crimson banners",
]

ICON_STYLE = (
    "hand-painted late-1990s dark fantasy strategy game interface icon, single "
    "subject, centred, bold simple silhouette, thick dark outline, rich "
    "saturated palette, isolated on a plain flat neutral background, "
    "no text, no letters, no border, no frame, no interface"
)

ICON_ROOMS = {
    "treasury": "a stack of gold coins beside a locked strongbox",
    "lair": "a straw pallet with a rough blanket",
    "training_room": "a wooden practice dummy on a sanded floor",
    "hatchery": "a clutch of speckled eggs in a mossy nest",
    "library": "an open book with a quill and inkpot",
    "guard_room": "a rack of spears behind a red banner",
    "workshop": "an anvil with a hammer across it",
    "casino": "a pair of dice and scattered playing cards",
    "temple": "a stone altar with a burning candle",
    "prison": "a hanging iron cage with a skull inside",
    "combat_pit": "two crossed swords over a bloodstain",
    "graveyard": "a leaning headstone over a fresh grave",
    "torture_chamber": "an iron rack with chains",
    "wooden_bridge": "a section of wooden plank bridge",
    "stone_bridge": "a section of stone block bridge",
}

ICON_CREATURES = {
    "imp": "the horned head of a small goblin miner",
    "goblin": "the snarling head of a green goblin warrior",
    "skeleton": "the skull of a skeleton warrior in a rusted helm",
    "warlock": "a hooded warlock's face under a glowing violet hood",
    "dark_elf": "the pale face of a dark elf archer",
    "mistress": "a barbed whip coiled around a spiked gauntlet",
    "troll": "the tusked head of a hulking grey troll",
    "salamander": "a fire salamander curled with embers",
    "vampire": "a gaunt vampire's face inside a high collar",
    "bile_demon": "the horned head of a bloated green demon",
    "black_knight": "a horned black knight's helm",
    "dark_angel": "a ragged black wing over a pale blade",
    "horny": "the horned head of a towering red demon lord",
}

ICON_SPELLS = {
    "sight_of_evil": "a single unblinking eye ringed in gold",
    "call_to_arms": "a raised war horn with a banner",
    "thunderbolt": "a jagged blue lightning bolt",
    "one_shot_reaper": "a hooded skull with a scythe",
    "heal": "a green cross of glowing light",
    "tremor": "a cracked stone ground splitting apart",
    "chicken": "a startled white chicken",
    "create_gold": "a pile of gold coins with a glint",
    "inferno": "a column of roaring flame",
    "turncoat": "a mask split between two colours",
    "summon_horny": "a flaming pentacle with a horned silhouette",
    "possession": "an eye inside an open hand",
    "create_imp": "a small horned goblin silhouette",
}

ICON_TABS = {
    "creatures": "a horned dragon head",
    "rooms": "a crenellated castle turret",
    "spells": "a glowing arcane orb wrapped in runes",
    "workshop": "a hammer crossed over an anvil",
}

FRONT_STYLE = (
    "hand-painted late-1990s dark fantasy game key art, rich saturated palette, "
    "dramatic torchlight, no text, no letters, no watermark, no interface"
)


def inventory() -> list[dict]:
    """Every asset the pack must contain, in generation order."""
    items: list[dict] = []

    def add(
        key: str,
        group: str,
        kind: str,
        prompt: str,
        size: int,
        source: tuple[int, int] = (SOURCE_SIZE, SOURCE_SIZE),
    ) -> None:
        items.append(
            {
                "key": key,
                "set": group,
                "kind": kind,
                "prompt": prompt,
                "size": size,
                "source": source,
            }
        )

    for name, subject in TILES.items():
        add(
            f"tile.{name}",
            "tiles",
            "tile",
            f"aerial view looking straight down at {subject}, {TILE_STYLE}",
            256,
        )
    for name, subject in ROOMS.items():
        add(
            f"room.{name}",
            "rooms",
            "tile",
            f"aerial view looking straight down at {subject}, {ROOM_STYLE}",
            256,
        )
    for name, subject in CREATURES.items():
        add(f"creature.{name}", "creatures", "sprite", f"{subject}, {SPRITE_STYLE}", 512)
    for name, subject in HEROES.items():
        add(f"hero.{name}", "heroes", "sprite", f"{subject}, {SPRITE_STYLE}", 512)
    # Traps and doors are floor hardware, not characters.  The sprite style's
    # "full body, three-quarter view" made the model put a robed figure on the
    # trigger plate, so both sets use the prop wording.
    for name, subject in TRAPS.items():
        add(f"trap.{name}", "traps", "sprite", f"{subject}, {PROP_STYLE}", 384)
    for name, subject in DOORS.items():
        add(f"door.{name}", "doors", "sprite", f"{subject}, {PROP_STYLE}", 384)
    for name, subject in PROPS.items():
        add(f"prop.{name}", "props", "sprite", f"{subject}, {PROP_STYLE}", 512)

    # The front end.  Pictures are wide, the logo and the menu floor are not.
    wide = (1024, 576)
    for name, subject in FRONT.items():
        if name in ("button", "button_selected"):
            # Written below at the button's own shape, not the screen's.
            continue
        if name == "menu_floor":
            # Drawn full screen, so it has to share the screen's shape; a
            # square picture would be letterboxed with black bars.
            add(
                f"front.{name}",
                "front",
                "image",
                f"{subject}, {FRONT_STYLE}",
                1024,
                wide,
            )
        elif name == "logo":
            add(f"front.{name}", "front", "sprite", f"{subject}, {PROP_STYLE}", 512)
        else:
            add(
                f"front.{name}",
                "front",
                "image",
                f"{subject}, {FRONT_STYLE}",
                1024,
                wide,
            )
    for name in ("button", "button_selected"):
        add(
            f"front.{name}",
            "front",
            "image",
            f"{FRONT[name]}, {FRONT_STYLE}",
            512,
            # The menu draws a button at 332x56, so the picture has to share
            # that shape or the renderer pads it with bars.
            (768, 128),
        )
    for index, subject in enumerate(VIGNETTES, start=1):
        add(
            f"front.vignette_{index}",
            "front",
            "image",
            f"{subject}, {FRONT_STYLE}",
            512,
            wide,
        )

    # Panel icons: the build menu's rooms, the creature list, the spell book
    # and the four tabs.  Traps and doors reuse their dungeon sprites.
    for name, subject in ICON_ROOMS.items():
        add(
            f"icon_room.{name}",
            "icon_room",
            "sprite",
            f"an icon of {subject}, {ICON_STYLE}",
            128,
        )
    for name, subject in ICON_CREATURES.items():
        add(
            f"icon_creature.{name}",
            "icon_creature",
            "sprite",
            f"an icon of {subject}, {ICON_STYLE}",
            128,
        )
    for name, subject in ICON_SPELLS.items():
        add(
            f"icon_spell.{name}",
            "icon_spell",
            "sprite",
            f"an icon of {subject}, {ICON_STYLE}",
            128,
        )
    for name, subject in ICON_TABS.items():
        add(
            f"icon_tab.{name}",
            "icon_tab",
            "sprite",
            f"an icon of {subject}, {ICON_STYLE}",
            96,
        )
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


def centre_crop(image: Image.Image, fraction: float) -> Image.Image:
    """Keep the middle ``fraction`` of the image.

    Generated textures are darkened towards their edges.  Mirroring the whole
    frame folds those corners into the middle of the tile, which reads as a
    dark cross, so the vignetted border is dropped before tiling.
    """
    image = image.convert("RGB")
    side = int(min(image.size) * fraction)
    left = (image.width - side) // 2
    top = (image.height - side) // 2
    return image.crop((left, top, left + side, top + side))


def flatten_lighting(image: Image.Image, radius_fraction: float = 0.3) -> Image.Image:
    """Even out the low-frequency lighting of a texture.

    Dividing by a heavily blurred copy of the luminance removes the soft
    gradient a text to image model paints over a texture, leaving the surface
    detail.  Without this the gradient repeats with the tile.
    """
    rgb = np.asarray(image.convert("RGB")).astype(np.float32)
    luminance = rgb.mean(axis=2)
    blurred = np.asarray(
        Image.fromarray(luminance.astype(np.uint8)).filter(
            ImageFilter.GaussianBlur(image.width * radius_fraction)
        )
    ).astype(np.float32)
    blurred = np.maximum(blurred, 8.0)
    gain = luminance.mean() / blurred
    return Image.fromarray(np.clip(rgb * gain[..., None], 0.0, 255.0).astype(np.uint8))


def cutout(image: Image.Image, url: str) -> Image.Image:
    """Remove the backdrop with a segmentation model.

    The keyer below only works on a genuinely flat backdrop, and the model
    often paints a soft gradient instead.  A matting model handles that, so it
    is tried first and the keyer is kept as the offline fallback.
    """
    try:
        result = _request(f"https://fal.run/{CUTOUT_MODEL}", {"image_url": url})
        cut_url = (result.get("image") or {}).get("url")
        if cut_url:
            with urllib.request.urlopen(cut_url, timeout=120) as response:
                return Image.open(io.BytesIO(response.read())).convert("RGBA")
    except (Exception, SystemExit):  # noqa: BLE001 - fall back to keying
        pass
    return key_background(image)


def wrap_edges(image: Image.Image, band_fraction: float = 0.12) -> Image.Image:
    """Make opposite edges agree so a repeated tile has no seam.

    The renderer samples a tile with wrapping texture coordinates, so a texel
    on the left edge is averaged with the right edge.  A generated picture
    darkens towards its border, which turns that average into a dark line
    between every pair of tiles; fading each edge into the opposite one
    removes the line and keeps the detail in the middle.
    """
    rgb = np.asarray(image.convert("RGB")).astype(np.float32)
    height, width, _ = rgb.shape
    band = max(2, int(min(width, height) * band_fraction))
    out = rgb.copy()
    for index in range(band):
        weight = (band - index) / band
        for axis, size in ((0, width), (1, height)):
            near = out[:, index, :] if axis == 0 else out[index, :, :]
            far = out[:, size - 1 - index, :] if axis == 0 else out[size - 1 - index, :, :]
            average = (near + far) * 0.5
            blended_near = near * (1.0 - weight) + average * weight
            blended_far = far * (1.0 - weight) + average * weight
            if axis == 0:
                out[:, index, :] = blended_near
                out[:, size - 1 - index, :] = blended_far
            else:
                out[index, :, :] = blended_near
                out[size - 1 - index, :, :] = blended_far
    return Image.fromarray(np.clip(out, 0.0, 255.0).astype(np.uint8))


def prepare(image: Image.Image, kind: str, size: int, url: str) -> Image.Image:
    """Turn a generated image into one pack asset.

    The renderer maps a single texture across one isometric tile cell, so a
    tile never has to wrap against its neighbour.  Mirroring the source to make
    it seamless only halved its resolution and folded scattered room props into
    a symmetric pattern, so tiles keep their own layout.
    """
    if kind == "tile":
        surface = flatten_lighting(centre_crop(image, 0.72))
        return fit(wrap_edges(surface), size)
    if kind == "image":
        return fit(image.convert("RGB"), size)
    return fit(trim(cutout(image, url)), size)


# ---------------------------------------------------------------------------
# fal.ai
# ---------------------------------------------------------------------------


# fal.ai occasionally answers a submission with a spurious "user is locked"
# 403 while the account is in credit, so those are retried like a 5xx.
RETRY_STATUS = {403, 429, 500, 502, 503, 504}
REQUEST_ATTEMPTS = 5


def _request(url: str, payload: dict | None = None) -> dict:
    key = os.environ.get("FAL_KEY") or os.environ.get("FAL_API_KEY")
    if not key:
        raise SystemExit("FAL_KEY is not set; export it before generating art")
    data = None if payload is None else json.dumps(payload).encode()
    for attempt in range(REQUEST_ATTEMPTS):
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
            if error.code in RETRY_STATUS and attempt + 1 < REQUEST_ATTEMPTS:
                time.sleep(2**attempt)
                continue
            raise SystemExit(f"fal.ai {error.code}: {body}") from error
        except (urllib.error.URLError, TimeoutError) as error:
            if attempt + 1 < REQUEST_ATTEMPTS:
                time.sleep(2**attempt)
                continue
            raise SystemExit(f"fal.ai request failed: {error}") from error
    raise SystemExit("fal.ai request retries exhausted")


def generate_one(
    model: str, prompt: str, seed: int, width: int, height: int
) -> tuple[bytes, str]:
    """Submit one prompt, wait for the queue, return the PNG bytes and URL."""
    submitted = _request(
        f"{QUEUE}/{model}",
        {
            "prompt": prompt,
            "image_size": {"width": width, "height": height},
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
    if not (os.environ.get("FAL_KEY") or os.environ.get("FAL_API_KEY")):
        raise SystemExit("FAL_KEY is not set; export it before generating art")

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
            width, height = item["source"]
            raw, url = generate_one(args.model, item["prompt"], seed, width, height)
            image = Image.open(io.BytesIO(raw))
            prepared = prepare(image, item["kind"], item["size"], url)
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
                "cutout_model": None if item["kind"] != "sprite" else CUTOUT_MODEL,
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

    cropped = centre_crop(Image.new("RGB", (100, 100), (10, 20, 30)), 0.5)
    assert cropped.size == (50, 50), "centre crop should keep the middle half"

    # A dark border must be lifted towards the centre brightness.
    vignette = Image.new("RGB", (128, 128), (200, 200, 200))
    for y in range(128):
        for x in range(128):
            if x < 8 or y < 8 or x > 119 or y > 119:
                vignette.putpixel((x, y), (60, 60, 60))
    evened = np.asarray(flatten_lighting(vignette)).astype(np.float32).mean(axis=2)
    assert evened[0, 0] > 60, "flattening should brighten the dark border"

    print("selftest: keying, trimming, cropping and flattening behave")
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
