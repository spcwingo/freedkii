//! FreeDKII's audio front end.
//!
//! The game's own waves are read from the install's `.sdt` banks (see
//! [`sdt`]) and decoded with FFmpeg when it is present. The bank name and the
//! stored wave name for every cue are listed in [`Cue::source`]. When the
//! install or FFmpeg is missing, a cue falls back to the deterministic
//! synthesised WAV it has always used, so the game never requires audio code
//! or game data to run.
//!
//! The project ships no third-party audio code. Playback is delegated to
//! whichever common command-line player is installed (`paplay`, `aplay`,
//! `afplay` or `play`); there is no in-process device access, because that
//! would need `unsafe` platform bindings.
#![forbid(unsafe_code)]

pub mod sdt;

pub use sdt::{SdtBank, SdtEntry, SdtError};

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;

/// Sample rate of every generated cue.
pub const SAMPLE_RATE: u32 = 22_050;

/// A game sound.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cue {
    /// Dirt being ordered dug.
    Dig,
    /// A seam being mined.
    Mined,
    /// A room, trap or door being built.
    Build,
    /// A creature joining the dungeon.
    Summon,
    /// A spell being cast.
    Cast,
    /// A hero falling.
    HeroFell,
    /// A trap springing.
    Trap,
    /// The level being won.
    Victory,
    /// The heart falling.
    Defeat,
}

impl Cue {
    /// Every cue, in bank order.
    pub const ALL: [Cue; 9] = [
        Cue::Dig,
        Cue::Mined,
        Cue::Build,
        Cue::Summon,
        Cue::Cast,
        Cue::HeroFell,
        Cue::Trap,
        Cue::Victory,
        Cue::Defeat,
    ];

    /// File stem and command-line name.
    pub fn name(self) -> &'static str {
        match self {
            Cue::Dig => "dig",
            Cue::Mined => "mined",
            Cue::Build => "build",
            Cue::Summon => "summon",
            Cue::Cast => "cast",
            Cue::HeroFell => "herofell",
            Cue::Trap => "trap",
            Cue::Victory => "victory",
            Cue::Defeat => "defeat",
        }
    }

    /// Cue length in milliseconds.
    pub fn duration_ms(self) -> u32 {
        self.notes().iter().map(|note| note.ms).sum()
    }

    /// The shipped bank and entry this cue plays, when the install is present.
    ///
    /// The names are the 16-byte names stored in the bank, so they are often
    /// truncated (`Killcreat_spec.`). Digging and mining use the earth-move
    /// loop segments from `TerrainHD`, building uses the original tile-laying
    /// sound, casting uses the generic spell "use" wave, a hero falling uses
    /// the game's own `Killcreat` cue, a trap uses the spike trap, a victory
    /// uses the temple choir and the heart exploding is a defeat. These are
    /// the closest shipped sounds for each engine event; the original trigger
    /// tables are not in the level files, so the exact per-event choice is a
    /// curation, not a table read.
    pub fn source(self) -> Option<(&'static str, &'static str)> {
        Some(match self {
            Cue::Dig => ("TerrainHD.sdt", "keep70"),
            Cue::Mined => ("TerrainHD.sdt", "keep72"),
            Cue::Build => ("GuiHD.sdt", "dk1laytile"),
            Cue::Summon => ("GuiHD.sdt", "creation4"),
            Cue::Cast => ("KeeperSpellsHD.sdt", "quse6"),
            Cue::HeroFell => ("SpecialsHD.sdt", "Killcreat"),
            Cue::Trap => ("TrapsHD.sdt", "spike_trap"),
            Cue::Victory => ("KeeperSpellsHD.sdt", "choirheal"),
            Cue::Defeat => ("HeartHD.sdt", "heartexplo"),
        })
    }

    fn notes(self) -> Vec<Note> {
        match self {
            Cue::Dig => vec![Note::square(150, 55), Note::square(120, 55)],
            Cue::Mined => vec![Note::square(880, 35), Note::square(1_180, 35)],
            Cue::Build => vec![
                Note::square(220, 60),
                Note::square(330, 60),
                Note::square(440, 80),
            ],
            Cue::Summon => vec![
                Note::triangle(300, 70),
                Note::triangle(450, 70),
                Note::triangle(600, 90),
            ],
            Cue::Cast => vec![
                Note::triangle(700, 45),
                Note::triangle(900, 45),
                Note::triangle(1_200, 70),
            ],
            Cue::HeroFell => vec![
                Note::square(300, 60),
                Note::square(200, 60),
                Note::square(120, 90),
            ],
            Cue::Trap => vec![Note::noise(140), Note::square(90, 70)],
            Cue::Victory => vec![
                Note::square(523, 130),
                Note::square(659, 130),
                Note::square(784, 130),
                Note::square(1_047, 220),
            ],
            Cue::Defeat => vec![
                Note::triangle(392, 180),
                Note::triangle(330, 180),
                Note::triangle(262, 180),
                Note::triangle(196, 260),
            ],
        }
    }
}

#[derive(Clone, Copy)]
struct Note {
    frequency: u32,
    ms: u32,
    wave: Wave,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Wave {
    Square,
    Triangle,
    Noise,
}

impl Note {
    const fn square(frequency: u32, ms: u32) -> Note {
        Note {
            frequency,
            ms,
            wave: Wave::Square,
        }
    }

    const fn triangle(frequency: u32, ms: u32) -> Note {
        Note {
            frequency,
            ms,
            wave: Wave::Triangle,
        }
    }

    const fn noise(ms: u32) -> Note {
        Note {
            frequency: 0,
            ms,
            wave: Wave::Noise,
        }
    }
}

/// Synthesise a cue as a complete WAV file.
pub fn wav(cue: Cue) -> Vec<u8> {
    let samples = synthesise(cue);
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    let data_bytes = (samples.len() * 2) as u32;
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

fn synthesise(cue: Cue) -> Vec<i16> {
    let mut samples = Vec::new();
    let mut phase = 0.0f64;
    let mut noise_state = 0x2545_F491u32;
    for note in cue.notes() {
        let count = (note.ms as u64 * SAMPLE_RATE as u64 / 1000) as usize;
        for index in 0..count {
            let t = index as f64 / SAMPLE_RATE as f64;
            let progress = index as f64 / count.max(1) as f64;
            let envelope = (progress * 8.0).min(1.0) * (1.0 - progress).max(0.0);
            let value = match note.wave {
                Wave::Square => {
                    phase += note.frequency as f64 / SAMPLE_RATE as f64;
                    if phase.fract() < 0.5 {
                        1.0
                    } else {
                        -1.0
                    }
                }
                Wave::Triangle => {
                    phase += note.frequency as f64 / SAMPLE_RATE as f64;
                    let p = phase.fract();
                    (4.0 * (p - 0.5).abs() - 1.0) * -1.0
                }
                Wave::Noise => {
                    noise_state ^= noise_state << 13;
                    noise_state ^= noise_state >> 17;
                    noise_state ^= noise_state << 5;
                    (noise_state as f64 / u32::MAX as f64) * 2.0 - 1.0
                }
            };
            let vibrato = 1.0 + 0.004 * (t * 2.0 * std::f64::consts::PI * 6.0).sin();
            let sample = value * envelope * vibrato * 0.28;
            samples.push((sample * i16::MAX as f64) as i16);
        }
    }
    samples
}

/// Write every cue as a WAV into `directory` (created if needed).
pub fn write_bank(directory: &Path) -> std::io::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(directory)?;
    let mut written = Vec::new();
    for cue in Cue::ALL {
        let path = directory.join(format!("{}.wav", cue.name()));
        std::fs::write(&path, wav(cue))?;
        written.push(path);
    }
    Ok(written)
}

/// The shipped sound banks, loaded once from the install.
#[derive(Debug)]
pub struct Library {
    banks: Vec<SdtBank>,
}

impl Library {
    /// Load the banks next to a `Data` directory.
    ///
    /// `data` may be the game directory, its `Data` directory or its `Sound`
    /// directory. Returns `None` when none of the banks can be read.
    pub fn open(data: &Path) -> Option<Library> {
        let sound = if data.join("Sfx/Global").is_dir() {
            data.to_path_buf()
        } else if data.join("Sound/Sfx/Global").is_dir() {
            data.join("Sound")
        } else if data.join("Data/Sound/Sfx/Global").is_dir() {
            data.join("Data/Sound")
        } else {
            return None;
        };
        let global = sound.join("Sfx/Global");
        let files = [
            "TerrainHD.sdt",
            "TerrainHW.sdt",
            "GuiHD.sdt",
            "GuiHW.sdt",
            "KeeperSpellsHD.sdt",
            "KeeperSpellsHW.sdt",
            "SpecialsHD.sdt",
            "SpecialsHW.sdt",
            "TrapsHD.sdt",
            "TrapsHW.sdt",
            "HeartHD.sdt",
            "HeartHW.sdt",
        ];
        let banks: Vec<SdtBank> = files
            .iter()
            .filter_map(|name| SdtBank::open(&global.join(name)).ok())
            .collect();
        if banks.is_empty() {
            None
        } else {
            Some(Library { banks })
        }
    }

    /// Find the bank and entry a cue uses.
    pub fn entry(&self, cue: Cue) -> Option<(&SdtBank, &SdtEntry)> {
        let (bank, prefix) = cue.source()?;
        let bank = self.banks.iter().find(|candidate| {
            candidate
                .path
                .file_name()
                .and_then(|name| name.to_str())
                .map(|name| name.eq_ignore_ascii_case(bank))
                .unwrap_or(false)
        })?;
        bank.find(prefix).map(|entry| (bank, entry))
    }

    /// Every wave the library can play.
    pub fn len(&self) -> usize {
        self.banks.iter().map(|bank| bank.entries.len()).sum()
    }

    /// Whether no bank was loaded.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Locate the install without being told where it is.
fn detect_data() -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok();
    let mut roots = Vec::new();
    if let Ok(dir) = std::env::var("FREEDKII_DATA") {
        let dir = PathBuf::from(dir);
        // A relative value such as `../Data` is usually written from the game
        // directory, while the binary may run from a workspace subdirectory.
        if let Some(cwd) = &cwd {
            for ancestor in cwd.ancestors().take(5) {
                roots.push(ancestor.join(&dir));
            }
        }
        roots.push(dir);
    }
    if let Some(cwd) = &cwd {
        roots.push(cwd.clone());
        if let Some(parent) = cwd.parent() {
            roots.push(parent.to_path_buf());
            if let Some(grandparent) = parent.parent() {
                roots.push(grandparent.to_path_buf());
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(Path::to_path_buf);
        for _ in 0..4 {
            let Some(current) = dir else { break };
            roots.push(current.clone());
            dir = current.parent().map(Path::to_path_buf);
        }
    }
    roots.into_iter().find(|root| {
        root.join("Sfx/Global").is_dir()
            || root.join("Sound/Sfx/Global").is_dir()
            || root.join("Data/Sound/Sfx/Global").is_dir()
    })
}

fn library() -> Option<&'static Library> {
    static LIBRARY: OnceLock<Option<Library>> = OnceLock::new();
    LIBRARY
        .get_or_init(|| detect_data().as_deref().and_then(Library::open))
        .as_ref()
}

/// Play a cue. The install's own wave is used when the data and FFmpeg are
/// available; otherwise the synthesised cue stands in. Returns false when no
/// player is installed; the game never fails because audio is unavailable.
pub fn play(cue: Cue) -> bool {
    if play_shipped(cue) {
        return true;
    }
    play_synth(cue)
}

/// Play one recording from a level's speech bank, addressed exactly as the
/// level's story text is (entry 0 is `LEVEL1.str` line 0). Returns the line's
/// length when it started, or `None` when the bank, the entry, the decoder or
/// the player is unavailable.
pub fn play_speech(bank: &Path, index: usize) -> Option<u32> {
    let bank = SdtBank::open(bank).ok()?;
    let entry = bank.get(index)?;
    if !entry.has_audio() {
        return None;
    }
    let duration = entry.duration_ms();
    play_entry(&bank, entry).then_some(duration)
}

fn play_shipped(cue: Cue) -> bool {
    let Some(library) = library() else {
        return false;
    };
    let Some((bank, entry)) = library.entry(cue) else {
        return false;
    };
    play_entry(bank, entry)
}

fn play_entry(bank: &SdtBank, entry: &SdtEntry) -> bool {
    let dir = std::env::temp_dir().join("freedkii-sdt");
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let key = format!(
        "{}-{}",
        bank.path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("bank"),
        safe_name(&entry.name)
    );
    let path = dir.join(format!("{key}.wav"));
    if !path.exists() {
        let Some(bytes) = sdt::decode_to_wav(entry) else {
            return false;
        };
        if std::fs::write(&path, bytes).is_err() {
            return false;
        }
    }
    play_file(&path)
}

fn safe_name(name: &str) -> String {
    name.chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
        .collect()
}

fn play_synth(cue: Cue) -> bool {
    let dir = std::env::temp_dir().join("freedkii-cues");
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let path = dir.join(format!("{}.wav", cue.name()));
    if !path.exists() && std::fs::write(&path, wav(cue)).is_err() {
        return false;
    }
    play_file(&path)
}

fn play_file(path: &Path) -> bool {
    spawn_player(path).is_some()
}

/// Start playing a WAV file in the first installed system player.
///
/// The returned handle stops the player when it is dropped, which is how a
/// skipped cutscene is silenced. Cues and speech are left to play out, since
/// they are short and have nobody to stop them.
///
/// Returns `None` when no player is installed; audio is never required.
pub fn play_wave(path: &Path) -> Option<Playback> {
    spawn_player(path).map(|child| Playback { child: Some(child) })
}

/// A wave playing in an external player, stopped when dropped.
#[derive(Debug)]
pub struct Playback {
    child: Option<Child>,
}

impl Playback {
    /// Stop the player now.
    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.stop();
    }
}

fn spawn_player(path: &Path) -> Option<Child> {
    for player in ["paplay", "aplay", "afplay", "play"] {
        let spawned = Command::new(player)
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(child) = spawned {
            return Some(child);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_has_a_valid_header() {
        for cue in Cue::ALL {
            let bytes = wav(cue);
            assert_eq!(&bytes[..4], b"RIFF");
            assert_eq!(&bytes[8..12], b"WAVE");
            assert_eq!(&bytes[12..16], b"fmt ");
            assert_eq!(&bytes[36..40], b"data");
            let data = u32::from_le_bytes([bytes[40], bytes[41], bytes[42], bytes[43]]);
            assert_eq!(data as usize, bytes.len() - 44);
            assert!(data > 2_000, "{} is too short", cue.name());
        }
    }

    #[test]
    fn cues_are_not_silent_and_durations_add_up() {
        for cue in Cue::ALL {
            let bytes = wav(cue);
            let samples: Vec<i16> = bytes[44..]
                .chunks_exact(2)
                .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            assert!(samples.iter().any(|sample| sample.abs() > 1_000));
            let expected: u64 = cue
                .notes()
                .iter()
                .map(|note| note.ms as u64 * SAMPLE_RATE as u64 / 1000)
                .sum();
            assert_eq!(samples.len() as u64, expected);
        }
    }

    #[test]
    fn bank_writes_every_cue() {
        let dir = std::env::temp_dir().join(format!("freedkii-audio-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let files = write_bank(&dir).expect("bank");
        assert_eq!(files.len(), Cue::ALL.len());
        for file in files {
            assert!(file.exists());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
