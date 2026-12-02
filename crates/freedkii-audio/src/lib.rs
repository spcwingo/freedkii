//! FreeDKII's audio front end.
//!
//! Cues are synthesised from scratch into 16-bit PCM WAV files, so the project
//! ships no third-party audio code. Playback is delegated to whichever common
//! command-line player is installed (`paplay`, `aplay`, `afplay` or `play`);
//! there is no in-process device access, because that would need `unsafe`
//! platform bindings.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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

/// Play a cue with the first available system player. Returns false when no
/// player is installed; the game never fails because audio is unavailable.
pub fn play(cue: Cue) -> bool {
    let dir = std::env::temp_dir().join("freedkii-cues");
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let path = dir.join(format!("{}.wav", cue.name()));
    if !path.exists() && std::fs::write(&path, wav(cue)).is_err() {
        return false;
    }
    for player in ["paplay", "aplay", "afplay", "play"] {
        let spawned = Command::new(player)
            .arg(&path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if spawned.is_ok() {
            return true;
        }
    }
    false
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
