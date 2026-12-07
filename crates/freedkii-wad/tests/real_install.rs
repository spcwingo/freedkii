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
fn meshes_decompress_and_parse() {
    let Some(dir) = data_dir() else {
        eprintln!("skipped: set DK2_DATA to the DK2 data directory to run this test");
        return;
    };
    let path = dir.join("Meshes.WAD");
    if !path.is_file() {
        eprintln!("Meshes.WAD: not present, skipping");
        return;
    }

    let bytes = fs::read(&path).unwrap();
    let wad = Wad::parse(&bytes).unwrap();

    let mut static_meshes = 0usize;
    let mut anims = 0usize;
    let mut groups = 0usize;
    let mut triangles = 0usize;
    let mut frames_checked = 0usize;

    for index in 0..wad.entries().len() {
        let name = wad.name(index).unwrap();
        if !name.to_ascii_lowercase().ends_with(".kmf") {
            continue;
        }
        let raw = wad.data(index).unwrap();
        assert!(
            freedkii_wad::kmf::is_compressed(raw),
            "{name} is not stored compressed"
        );
        let data = freedkii_wad::kmf::decompress(raw).unwrap_or_else(|e| panic!("{name}: {e}"));
        let kmf = freedkii_wad::kmf::parse(&data).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(kmf.version, 17, "{name} version");

        match kmf.kind {
            freedkii_wad::kmf::Kind::Mesh => {
                static_meshes += 1;
                let mesh = kmf.mesh.unwrap();
                assert!(!mesh.groups.is_empty(), "{name} has no groups");
                assert!(!mesh.geometry.is_empty(), "{name} has no geometry");
                for group in &mesh.groups {
                    triangles += group.triangles.len();
                }
            }
            freedkii_wad::kmf::Kind::Anim => {
                anims += 1;
                let anim = kmf.anim.unwrap();
                assert!(anim.frames > 0, "{name} has no frames");
                assert!(!anim.groups.is_empty(), "{name} has no groups");
                assert_eq!(
                    anim.vgeo.len(),
                    anim.indices as usize * anim.frames as usize,
                    "{name} vertex offset table"
                );
                for group in &anim.groups {
                    triangles += group.triangles.len();
                    for frame in [0, anim.frames - 1] {
                        for vertex in &group.vertices {
                            assert!(
                                anim.vertex_position(vertex.itab_index, frame).is_some(),
                                "{name}: index {} has no position on frame {frame}",
                                vertex.itab_index
                            );
                        }
                    }
                    frames_checked += 1;
                }
            }
            freedkii_wad::kmf::Kind::Group => {
                groups += 1;
                assert!(!kmf.grops.is_empty(), "{name} has no elements");
            }
        }
    }

    assert_eq!(static_meshes, 840, "static mesh count");
    assert_eq!(anims, 1102, "animated mesh count");
    assert_eq!(groups, 8, "group count");
    assert!(triangles > 100_000, "only {triangles} triangles");
    println!(
        "parsed {static_meshes} meshes, {anims} animations and {groups} groups ({triangles} triangles, {frames_checked} animated groups)"
    );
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

/// Every `.KCS` in `Paths.WAD` frames into 56-byte keyframes whose nine
/// basis floats form a rotation.
#[test]
fn camera_paths_parse_as_rotation_frames() {
    let Some(dir) = data_dir() else {
        eprintln!("skipped: set DK2_DATA to the DK2 data directory to run this test");
        return;
    };
    let path = dir.join("Paths.WAD");
    if !path.is_file() {
        eprintln!("Paths.WAD: not present, skipping");
        return;
    }

    let bytes = fs::read(&path).unwrap();
    let wad = Wad::parse(&bytes).unwrap();
    let mut paths = 0usize;
    let mut frames = 0usize;

    for index in 0..wad.entries().len() {
        let name = wad.name(index).unwrap();
        if !name.to_ascii_lowercase().ends_with(".kcs") {
            continue;
        }
        let path = freedkii_wad::kcs::CameraPath::parse(wad.data(index).unwrap())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            AssetKind::of_entry(name, wad.data(index).unwrap()),
            AssetKind::CameraPath
        );
        assert!(!path.is_empty(), "{name} has no keyframes");
        for frame in path.frames() {
            assert!(
                frame.basis_is_orthonormal(1e-4),
                "{name}: a basis row is not a rotation: {:?}",
                frame.basis
            );
            assert!(
                (0.3..2.6).contains(&frame.fov_radians),
                "{name}: field of view {} rad is outside the shipped range",
                frame.fov_radians
            );
            assert!(frame.distance > 0.0, "{name}: non-positive distance");
        }
        paths += 1;
        frames += path.len();
    }

    assert_eq!(paths, 79, "camera path count");
    assert!(frames > 30_000, "only {frames} keyframes");
    println!("parsed {frames} camera keyframes from {paths} paths");
}
