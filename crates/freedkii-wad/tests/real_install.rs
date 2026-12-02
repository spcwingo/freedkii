//! Tests against a real Dungeon Keeper II install.
//!
//! FreeDKII ships no game data. Point `DK2_DATA` at the directory that holds
//! `Paths.WAD` (usually `<install>/Data`) to run these; without it they skip
//! loudly rather than passing silently.

use std::fs;
use std::path::PathBuf;

use freedkii_wad::sprite::SpriteSheet;
use freedkii_wad::{AssetKind, Wad};

const ARCHIVES: [&str; 5] = [
    "Paths.WAD",
    "Sprite.WAD",
    "Frontend.WAD",
    "Meshes.WAD",
    "EngineTextures.WAD",
];

fn data_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("DK2_DATA")?);
    if dir.is_dir() {
        Some(dir)
    } else {
        eprintln!("DK2_DATA is set but {} is not a directory", dir.display());
        None
    }
}

#[test]
fn retail_archives_parse_and_validate() {
    let Some(dir) = data_dir() else {
        eprintln!("skipped: set DK2_DATA to the DK2 data directory to run this test");
        return;
    };

    let mut archives = 0usize;
    let mut entries = 0usize;

    for name in ARCHIVES {
        let path = dir.join(name);
        if !path.is_file() {
            eprintln!("{name}: not present, skipping");
            continue;
        }

        let bytes = fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let wad = Wad::parse(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));

        assert!(wad.entry_count() > 0, "{name} has no entries");
        assert_eq!(
            wad.entries().len(),
            wad.entry_count() as usize,
            "{name} entry count mismatch"
        );

        let violations = wad.validate();
        assert!(violations.is_empty(), "{name}: {violations:?}");

        for index in 0..wad.entries().len() {
            let name_at = wad
                .name(index)
                .unwrap_or_else(|e| panic!("{name}[{index}]: {e}"));
            assert!(!name_at.is_empty(), "{name}[{index}] has an empty name");
            let data = wad.data(index).unwrap();
            assert_eq!(
                data.len(),
                wad.entries()[index].data_length as usize,
                "{name}[{index}] data length"
            );
        }

        archives += 1;
        entries += wad.entries().len();
    }

    assert!(archives > 0, "no archives found in {}", dir.display());
    println!("validated {entries} entries across {archives} archives");
}

#[test]
fn psfb_sheets_decode() {
    let Some(dir) = data_dir() else {
        eprintln!("skipped: set DK2_DATA to the DK2 data directory to run this test");
        return;
    };
    let path = dir.join("Sprite.WAD");
    if !path.is_file() {
        eprintln!("Sprite.WAD: not present, skipping");
        return;
    }

    let bytes = fs::read(&path).unwrap();
    let wad = Wad::parse(&bytes).unwrap();
    let mut sheets = 0usize;
    let mut frames = 0usize;
    let mut visible = 0usize;
    for index in 0..wad.entries().len() {
        let data = wad.data(index).unwrap();
        if AssetKind::of(data) != AssetKind::SpriteSheet {
            continue;
        }
        let sheet = SpriteSheet::parse(data)
            .unwrap_or_else(|e| panic!("{}: {e}", wad.name(index).unwrap()));
        sheets += 1;
        frames += sheet.len();
        for frame in sheet.frames() {
            assert!(frame.width() > 0 && frame.height() > 0);
            if (0..frame.height()).any(|y| (0..frame.width()).any(|x| frame.pixel(x, y).is_some()))
            {
                visible += 1;
            }
        }
    }
    assert_eq!(sheets, 9, "Sprite.WAD sheet count");
    assert_eq!(frames, 238, "Sprite.WAD frame count");
    assert!(visible > 0, "no PSFB frame had a visible pixel");
}

#[test]
fn engine_textures_are_png_payloads() {
    let Some(dir) = data_dir() else {
        eprintln!("skipped: set DK2_DATA to the DK2 data directory to run this test");
        return;
    };
    let path = dir.join("EngineTextures.WAD");
    if !path.is_file() {
        eprintln!("EngineTextures.WAD: not present, skipping");
        return;
    }

    let bytes = fs::read(&path).unwrap();
    let wad = Wad::parse(&bytes).unwrap();

    let pngs = (0..wad.entries().len())
        .filter(|&i| wad.data(i).map(AssetKind::of) == Ok(AssetKind::Png))
        .count();

    assert!(
        pngs > 50,
        "expected EngineTextures to be mostly PNG, found {pngs} of {}",
        wad.entries().len()
    );
}
