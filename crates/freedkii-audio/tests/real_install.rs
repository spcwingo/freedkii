//! Checks against the retail sound banks. Set `DK2_DATA` to the game's `Data`
//! directory; without it these tests skip, because FreeDKII ships no audio.

use freedkii_audio::sdt::decode_to_wav;
use freedkii_audio::{Cue, Library};
use std::path::{Path, PathBuf};

/// Resolve `DK2_DATA`, which is often relative to the workspace root rather
/// than to the test's working directory.
fn data_root() -> Option<PathBuf> {
    let given = PathBuf::from(std::env::var_os("DK2_DATA")?);
    let local =
        |path: &Path| path.join("Sound/Sfx/Global").is_dir() || path.join("Sfx/Global").is_dir();
    if local(&given) {
        return Some(given);
    }
    let cwd = std::env::current_dir().ok()?;
    for ancestor in cwd.ancestors() {
        let candidate = ancestor.join(&given);
        if local(&candidate) {
            return Some(candidate);
        }
    }
    None
}

#[test]
fn every_cue_finds_its_shipped_wave() {
    let Some(root) = data_root() else {
        eprintln!("skipping: set DK2_DATA to the game's Data directory");
        return;
    };
    let library = Library::open(&root).expect("sound banks");
    assert!(!library.is_empty());
    for cue in Cue::ALL {
        let (_, entry) = library
            .entry(cue)
            .unwrap_or_else(|| panic!("{} has no shipped wave", cue.name()));
        assert!(
            entry.has_audio(),
            "{} points at the empty slot {}",
            cue.name(),
            entry.name
        );
        assert!(
            matches!(entry.kind, 36 | 37),
            "{} is type {}, not MPEG audio",
            cue.name(),
            entry.kind
        );
        assert!(
            entry.data.starts_with(&[0xFF, 0xF7])
                || entry.data.starts_with(&[0xFF, 0xFB])
                || entry.data.starts_with(&[0xFF, 0xFD])
                || entry.data.starts_with(&[0xFF, 0xFF]),
            "{} does not begin with an MPEG frame header",
            cue.name()
        );
        assert!(
            (50..=30_000).contains(&entry.duration_ms()),
            "{} is {} ms",
            cue.name(),
            entry.duration_ms()
        );
    }
}

#[test]
fn ffmpeg_decodes_the_first_shipped_wave() {
    let Some(root) = data_root() else {
        eprintln!("skipping: set DK2_DATA to the game's Data directory");
        return;
    };
    let Some(library) = Library::open(&root) else {
        eprintln!("skipping: no sound banks");
        return;
    };
    let Some((_, entry)) = library.entry(Cue::Dig) else {
        panic!("dig has no wave");
    };
    if !have_ffmpeg() {
        eprintln!("skipping: ffmpeg is not installed");
        return;
    }
    let wav = decode_to_wav(entry).expect("decoded dig");
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(&wav[8..12], b"WAVE");
    // FFmpeg writes a LIST chunk before the samples, so walk the chunks
    // instead of assuming the canonical 44-byte header.
    let mut at = 12;
    let mut data = 0u32;
    while at + 8 <= wav.len() {
        let id = &wav[at..at + 4];
        let size =
            u32::from_le_bytes([wav[at + 4], wav[at + 5], wav[at + 6], wav[at + 7]]) as usize;
        if id == b"data" {
            data = size as u32;
            break;
        }
        at += 8 + size + (size & 1);
    }
    assert!(data > 4_000, "decoded only {data} bytes of samples");
}

fn have_ffmpeg() -> bool {
    std::process::Command::new("ffmpeg")
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// A music segment is larger than a pipe buffer, so this pins the threaded
/// feed that keeps `decode_to_wav` from deadlocking on the input pipe.
#[test]
fn ffmpeg_decodes_a_music_segment_larger_than_a_pipe() {
    let Some(root) = data_root() else {
        eprintln!("skipping: set DK2_DATA to the game's Data directory");
        return;
    };
    if !have_ffmpeg() {
        eprintln!("skipping: ffmpeg is not installed");
        return;
    }
    let bank = freedkii_audio::SdtBank::open(&root.join("Sound/Sfx/Global/Track_1_1HD.sdt"))
        .expect("track 1 music bank");
    let entry = bank
        .entries
        .iter()
        .find(|entry| entry.has_audio())
        .expect("a music segment");
    assert!(
        entry.data.len() > 64 * 1024,
        "the segment is only {} bytes, so it would not pin the pipe fix",
        entry.data.len()
    );
    let wav = decode_to_wav(entry).expect("decoded a music segment");
    assert_eq!(&wav[..4], b"RIFF");
    assert!(wav.len() > 100_000, "decoded only {} bytes", wav.len());
}

#[test]
fn a_level_speech_bank_holds_its_story_lines() {
    let Some(root) = data_root() else {
        eprintln!("skipping: set DK2_DATA to the game's Data directory");
        return;
    };
    let bank = root.join("Sound/Sfx/speech_level1/speech_level1HD.SDT");
    let bank = freedkii_audio::SdtBank::open(&bank).expect("level 1 speech bank");
    assert_eq!(bank.entries.len(), 60, "one recording per LEVEL1.str line");
    let first = bank.get(0).expect("first line");
    assert!(
        first.duration_ms() > 30_000,
        "the opening narration is a long line, got {} ms",
        first.duration_ms()
    );
    let observe = decode_to_wav(bank.get(2).expect("third line")).expect("ffmpeg decodes the line");
    assert_eq!(&observe[..4], b"RIFF");
    assert!(observe.len() > 44);
}
