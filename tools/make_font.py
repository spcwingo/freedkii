#!/usr/bin/env python3
"""Design FreeDKII's own bitmap typeface.

The port must not ship the retail `.bf4` typefaces for the same reason it must
not ship the retail artwork, so this tool draws a new pixel face and writes it
into the crate as data.  Nothing here reads the install.

The face is five pixels wide and eight tall: rows 0-6 carry capitals, digits
and the x-height, row 7 carries the descenders of `g j p q y`.  A pixel is ink
or it is not, so it stays crisp at every integer scale, and the renderer builds
the three UI sizes by scaling it 1x, 2x and 3x.

Usage::

    python3 tools/make_font.py            # rewrite the crate table
    python3 tools/make_font.py --preview  # also write a PNG specimen
"""

from __future__ import annotations

import argparse
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RUST = ROOT / "crates" / "freedkii-gui" / "src" / "font_face.rs"
PREVIEW = ROOT / "assets" / "art" / "font" / "face.png"

WIDTH = 5
HEIGHT = 8

# Each glyph is eight rows of five characters.  '#' is ink.
GLYPHS: dict[str, str] = {
    " ": ".....\n.....\n.....\n.....\n.....\n.....\n.....\n.....",
    "!": "..#..\n..#..\n..#..\n..#..\n..#..\n.....\n..#..\n.....",
    '"': ".#.#.\n.#.#.\n.....\n.....\n.....\n.....\n.....\n.....",
    "#": ".#.#.\n.#.#.\n#####\n.#.#.\n#####\n.#.#.\n.#.#.\n.....",
    "$": "..#..\n.####\n#.#..\n.###.\n..#.#\n####.\n..#..\n.....",
    "%": "##..#\n##.#.\n...#.\n..#..\n.#...\n#.##.\n#.##.\n.....",
    "&": ".##..\n#..#.\n#.#..\n.#...\n#.#.#\n#..#.\n.##.#\n.....",
    "'": "..#..\n..#..\n.....\n.....\n.....\n.....\n.....\n.....",
    "(": "...#.\n..#..\n.#...\n.#...\n.#...\n..#..\n...#.\n.....",
    ")": ".#...\n..#..\n...#.\n...#.\n...#.\n..#..\n.#...\n.....",
    "*": ".....\n#.#.#\n.###.\n#####\n.###.\n#.#.#\n.....\n.....",
    "+": ".....\n..#..\n..#..\n#####\n..#..\n..#..\n.....\n.....",
    ",": ".....\n.....\n.....\n.....\n.....\n..#..\n..#..\n.#...",
    "-": ".....\n.....\n.....\n#####\n.....\n.....\n.....\n.....",
    ".": ".....\n.....\n.....\n.....\n.....\n.....\n..#..\n.....",
    "/": "....#\n....#\n...#.\n..#..\n.#...\n#....\n#....\n.....",
    "0": ".###.\n#...#\n#..##\n#.#.#\n##..#\n#...#\n.###.\n.....",
    "1": "..#..\n.##..\n..#..\n..#..\n..#..\n..#..\n.###.\n.....",
    "2": ".###.\n#...#\n....#\n...#.\n..#..\n.#...\n#####\n.....",
    "3": "####.\n....#\n....#\n.###.\n....#\n....#\n####.\n.....",
    "4": "...#.\n..##.\n.#.#.\n#..#.\n#####\n...#.\n...#.\n.....",
    "5": "#####\n#....\n####.\n....#\n....#\n#...#\n.###.\n.....",
    "6": "..##.\n.#...\n#....\n####.\n#...#\n#...#\n.###.\n.....",
    "7": "#####\n....#\n...#.\n..#..\n.#...\n.#...\n.#...\n.....",
    "8": ".###.\n#...#\n#...#\n.###.\n#...#\n#...#\n.###.\n.....",
    "9": ".###.\n#...#\n#...#\n.####\n....#\n...#.\n.##..\n.....",
    ":": ".....\n..#..\n..#..\n.....\n.....\n..#..\n..#..\n.....",
    ";": ".....\n..#..\n..#..\n.....\n.....\n..#..\n..#..\n.#...",
    "<": "...#.\n..#..\n.#...\n#....\n.#...\n..#..\n...#.\n.....",
    "=": ".....\n.....\n#####\n.....\n#####\n.....\n.....\n.....",
    ">": ".#...\n..#..\n...#.\n....#\n...#.\n..#..\n.#...\n.....",
    "?": ".###.\n#...#\n....#\n...#.\n..#..\n.....\n..#..\n.....",
    "@": ".###.\n#...#\n#.###\n#.#.#\n#.###\n#....\n.###.\n.....",
    "A": ".###.\n#...#\n#...#\n#####\n#...#\n#...#\n#...#\n.....",
    "B": "####.\n#...#\n#...#\n####.\n#...#\n#...#\n####.\n.....",
    "C": ".####\n#....\n#....\n#....\n#....\n#....\n.####\n.....",
    "D": "####.\n#...#\n#...#\n#...#\n#...#\n#...#\n####.\n.....",
    "E": "#####\n#....\n#....\n####.\n#....\n#....\n#####\n.....",
    "F": "#####\n#....\n#....\n####.\n#....\n#....\n#....\n.....",
    "G": ".####\n#....\n#....\n#..##\n#...#\n#...#\n.####\n.....",
    "H": "#...#\n#...#\n#...#\n#####\n#...#\n#...#\n#...#\n.....",
    "I": "#####\n..#..\n..#..\n..#..\n..#..\n..#..\n#####\n.....",
    "J": "..###\n...#.\n...#.\n...#.\n...#.\n#..#.\n.##..\n.....",
    "K": "#...#\n#..#.\n#.#..\n##...\n#.#..\n#..#.\n#...#\n.....",
    "L": "#....\n#....\n#....\n#....\n#....\n#....\n#####\n.....",
    "M": "#...#\n##.##\n#.#.#\n#.#.#\n#...#\n#...#\n#...#\n.....",
    "N": "#...#\n##..#\n#.#.#\n#..##\n#...#\n#...#\n#...#\n.....",
    "O": ".###.\n#...#\n#...#\n#...#\n#...#\n#...#\n.###.\n.....",
    "P": "####.\n#...#\n#...#\n####.\n#....\n#....\n#....\n.....",
    "Q": ".###.\n#...#\n#...#\n#...#\n#.#.#\n#..#.\n.##.#\n.....",
    "R": "####.\n#...#\n#...#\n####.\n#.#..\n#..#.\n#...#\n.....",
    "S": ".####\n#....\n#....\n.###.\n....#\n....#\n####.\n.....",
    "T": "#####\n..#..\n..#..\n..#..\n..#..\n..#..\n..#..\n.....",
    "U": "#...#\n#...#\n#...#\n#...#\n#...#\n#...#\n.###.\n.....",
    "V": "#...#\n#...#\n#...#\n#...#\n#...#\n.#.#.\n..#..\n.....",
    "W": "#...#\n#...#\n#...#\n#.#.#\n#.#.#\n##.##\n#...#\n.....",
    "X": "#...#\n#...#\n.#.#.\n..#..\n.#.#.\n#...#\n#...#\n.....",
    "Y": "#...#\n#...#\n.#.#.\n..#..\n..#..\n..#..\n..#..\n.....",
    "Z": "#####\n....#\n...#.\n..#..\n.#...\n#....\n#####\n.....",
    "[": ".###.\n.#...\n.#...\n.#...\n.#...\n.#...\n.###.\n.....",
    "\\": "#....\n#....\n.#...\n..#..\n...#.\n....#\n....#\n.....",
    "]": ".###.\n...#.\n...#.\n...#.\n...#.\n...#.\n.###.\n.....",
    "^": "..#..\n.#.#.\n#...#\n.....\n.....\n.....\n.....\n.....",
    "_": ".....\n.....\n.....\n.....\n.....\n.....\n#####\n.....",
    "`": ".#...\n..#..\n.....\n.....\n.....\n.....\n.....\n.....",
    "a": ".....\n.....\n.###.\n....#\n.####\n#...#\n.####\n.....",
    "b": "#....\n#....\n####.\n#...#\n#...#\n#...#\n####.\n.....",
    "c": ".....\n.....\n.####\n#....\n#....\n#....\n.####\n.....",
    "d": "....#\n....#\n.####\n#...#\n#...#\n#...#\n.####\n.....",
    "e": ".....\n.....\n.###.\n#...#\n#####\n#....\n.###.\n.....",
    "f": "..##.\n.#...\n.#...\n####.\n.#...\n.#...\n.#...\n.....",
    "g": ".....\n.....\n.####\n#...#\n#...#\n.####\n....#\n.###.",
    "h": "#....\n#....\n####.\n#...#\n#...#\n#...#\n#...#\n.....",
    "i": "..#..\n.....\n.##..\n..#..\n..#..\n..#..\n.###.\n.....",
    "j": "...#.\n.....\n...#.\n...#.\n...#.\n...#.\n#..#.\n.##..",
    "k": "#....\n#....\n#..#.\n#.#..\n##...\n#.#..\n#..#.\n.....",
    "l": ".##..\n..#..\n..#..\n..#..\n..#..\n..#..\n.###.\n.....",
    "m": ".....\n.....\n##.#.\n#.#.#\n#.#.#\n#...#\n#...#\n.....",
    "n": ".....\n.....\n####.\n#...#\n#...#\n#...#\n#...#\n.....",
    "o": ".....\n.....\n.###.\n#...#\n#...#\n#...#\n.###.\n.....",
    "p": ".....\n.....\n####.\n#...#\n#...#\n####.\n#....\n#....",
    "q": ".....\n.....\n.####\n#...#\n#...#\n.####\n....#\n....#",
    "r": ".....\n.....\n#.##.\n##...\n#....\n#....\n#....\n.....",
    "s": ".....\n.....\n.####\n#....\n.###.\n....#\n####.\n.....",
    "t": ".#...\n.#...\n####.\n.#...\n.#...\n.#...\n..##.\n.....",
    "u": ".....\n.....\n#...#\n#...#\n#...#\n#...#\n.####\n.....",
    "v": ".....\n.....\n#...#\n#...#\n#...#\n.#.#.\n..#..\n.....",
    "w": ".....\n.....\n#...#\n#...#\n#.#.#\n#.#.#\n.#.#.\n.....",
    "x": ".....\n.....\n#...#\n.#.#.\n..#..\n.#.#.\n#...#\n.....",
    "y": ".....\n.....\n#...#\n#...#\n#...#\n.####\n....#\n.###.",
    "z": ".....\n.....\n#####\n...#.\n..#..\n.#...\n#####\n.....",
    "{": "...#.\n..#..\n..#..\n.#...\n..#..\n..#..\n...#.\n.....",
    "|": "..#..\n..#..\n..#..\n..#..\n..#..\n..#..\n..#..\n.....",
    "}": ".#...\n..#..\n..#..\n...#.\n..#..\n..#..\n.#...\n.....",
    "~": ".....\n.....\n.#..#\n#.#.#\n#..#.\n.....\n.....\n.....",
}


def rows_for(character: str) -> list[int]:
    rows = GLYPHS[character].split("\n")
    if len(rows) != HEIGHT:
        raise SystemExit(f"{character!r}: expected {HEIGHT} rows, got {len(rows)}")
    out = []
    for row in rows:
        if len(row) != WIDTH:
            raise SystemExit(f"{character!r}: row {row!r} is not {WIDTH} wide")
        bits = 0
        for column, pixel in enumerate(row):
            if pixel not in ".#":
                raise SystemExit(f"{character!r}: bad pixel {pixel!r}")
            if pixel == "#":
                bits |= 1 << (WIDTH - 1 - column)
        out.append(bits)
    return out


def write_rust() -> None:
    lines = [
        "//! FreeDKII's own bitmap face. Generated by `tools/make_font.py`;",
        "//! edit the glyph table there, not here.",
        "//!",
        "//! Five pixels wide and eight tall, one bit a pixel. The retail `.bf4`",
        "//! typefaces are never required: the renderer builds 1x, 2x and 3x copies",
        "//! of this face for the small, label and heading sizes.",
        "",
        "use crate::font::Bf4;",
        "",
        "/// One glyph: its ASCII code and eight rows, the top row first. A row's",
        "/// bit 4 is its leftmost pixel.",
        "static GLYPHS: &[(u8, [u8; 8])] = &[",
    ]
    for character in sorted(GLYPHS):
        rows = rows_for(character)
        codes = ", ".join(f"0b{bits:05b}" for bits in rows)
        label = "space" if character == " " else character
        lines.append(f"    // {label!r}")
        lines.append(f"    ({ord(character)}, [{codes}]),")
    lines += [
        "];",
        "",
        "/// The face at an integer `scale`, which must be at least one.",
        "pub fn face(scale: u8) -> Bf4 {",
        "    Bf4::from_pixel_rows(5, 8, scale.max(1), GLYPHS)",
        "}",
        "",
    ]
    RUST.write_text("\n".join(lines))


def write_preview() -> None:
    from PIL import Image, ImageDraw

    scale = 3
    advance = (WIDTH + 1) * scale
    line = (HEIGHT + 2) * scale
    text = "FreeDKII 0123456789\nABCDEFGHIJKLMNOPQRSTUVWXYZ\nabcdefghijklmnopqrstuvwxyz\n!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~"
    columns = max(len(row) for row in text.split("\n"))
    sheet = Image.new("RGB", (columns * advance + 16, line * 4 + 16), (24, 22, 20))
    draw = ImageDraw.Draw(sheet)
    for row_index, row in enumerate(text.split("\n")):
        for column_index, character in enumerate(row):
            bits = rows_for(character)
            for y, value in enumerate(bits):
                for x in range(WIDTH):
                    if value & (1 << (WIDTH - 1 - x)):
                        draw.rectangle(
                            [
                                (8 + column_index * advance + x * scale,
                                 8 + row_index * line + y * scale),
                                (8 + column_index * advance + (x + 1) * scale - 1,
                                 8 + row_index * line + (y + 1) * scale - 1),
                            ],
                            fill=(226, 208, 168),
                        )
    PREVIEW.parent.mkdir(parents=True, exist_ok=True)
    sheet.save(PREVIEW)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--preview", action="store_true", help="also write a PNG specimen")
    args = parser.parse_args()
    for character in GLYPHS:
        rows_for(character)
    write_rust()
    print(f"wrote {RUST.relative_to(ROOT)} ({len(GLYPHS)} glyphs)")
    if args.preview:
        write_preview()
        print(f"wrote {PREVIEW.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
