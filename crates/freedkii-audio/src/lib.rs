//! FreeDKII's audio front end.
//!
//! The port's own cues and music are synthesised here, so the game sounds the
//! same on a machine with no install and needs no sample library. The install's
//! `.sdt` banks (see [`sdt`]) can still be read and decoded with FFmpeg, and
//! `FREEDKII_RETAIL_AUDIO` switches the cues and the music over to them when
//! that is wanted; the bank name and stored wave name for every cue are listed
//! in [`Cue::source`], and the music banks in [`Track::retail_banks`].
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

/// Bumped whenever the synthesised cues change, so a cached wave from an
/// earlier build is not played in place of the new one.
const BANK_REVISION: u32 = 2;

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
        self.length_ms()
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

    /// How long the synthesised cue lasts, in milliseconds.
    ///
    /// This is the length of the wave [`wav`] returns, so a caller that wants
    /// to know when a cue is over does not have to decode it.
    pub fn length_ms(self) -> u32 {
        match self {
            Cue::Dig => 220,
            Cue::Mined => 230,
            Cue::Build => 320,
            Cue::Summon => 900,
            Cue::Cast => 640,
            Cue::HeroFell => 950,
            Cue::Trap => 260,
            Cue::Victory => 1_500,
            Cue::Defeat => 1_800,
        }
    }
}

/// The shape of a tone's waveform.
#[derive(Clone, Copy)]
enum Shape {
    Sine,
    Triangle,
    Saw,
}

impl Shape {
    /// The waveform's value at one phase, in `-1..=1`.
    fn at(self, phase: f64) -> f64 {
        let p = phase.fract();
        match self {
            Shape::Sine => (p * std::f64::consts::TAU).sin(),
            Shape::Triangle => 4.0 * (p - 0.5).abs() - 1.0,
            Shape::Saw => 2.0 * p - 1.0,
        }
    }
}

/// A one-pole filter, used to give noise a body instead of a hiss.
struct OnePole {
    coefficient: f64,
    state: f64,
}

impl OnePole {
    fn low_pass(cutoff: f64) -> OnePole {
        let coefficient = 1.0 - (-std::f64::consts::TAU * cutoff / SAMPLE_RATE as f64).exp();
        OnePole {
            coefficient: coefficient.clamp(0.0, 1.0),
            state: 0.0,
        }
    }

    fn low(&mut self, input: f64) -> f64 {
        self.state += self.coefficient * (input - self.state);
        self.state
    }

    fn high(&mut self, input: f64) -> f64 {
        input - self.low(input)
    }
}

/// A mono mixdown that cues are built up in, layer by layer.
struct Mixer {
    samples: Vec<f64>,
    noise: u32,
}

impl Mixer {
    fn new(ms: u32) -> Mixer {
        let count = sample_count(ms);
        Mixer {
            samples: vec![0.0; count],
            noise: 0x2545_F491,
        }
    }

    /// A new deterministic white sample.
    fn noise(&mut self) -> f64 {
        self.noise ^= self.noise << 13;
        self.noise ^= self.noise >> 17;
        self.noise ^= self.noise << 5;
        (self.noise as f64 / u32::MAX as f64) * 2.0 - 1.0
    }

    /// Add a tone that glides from one frequency to another and decays.
    ///
    /// The attack is five milliseconds long, so a layer never starts with the
    /// click a hard-edged wave would.
    fn tone(&mut self, start_ms: u32, length_ms: u32, from: f64, to: f64, amp: f64, decay: f64, shape: Shape) {
        let start = sample_count(start_ms);
        let count = sample_count(length_ms);
        let attack = sample_count(5).max(1) as f64;
        let mut phase = 0.0;
        for index in 0..count {
            let Some(slot) = self.samples.get_mut(start + index) else {
                break;
            };
            let progress = index as f64 / count.max(1) as f64;
            let frequency = from * (to / from).powf(progress);
            phase += frequency / SAMPLE_RATE as f64;
            let envelope = (index as f64 / attack).min(1.0) * (-decay * progress).exp();
            *slot += shape.at(phase) * envelope * amp;
        }
    }

    /// Add a band of noise whose brightness falls or rises over its length.
    fn noise_band(&mut self, start_ms: u32, length_ms: u32, amp: f64, from: f64, to: f64, decay: f64) {
        let start = sample_count(start_ms);
        let count = sample_count(length_ms);
        let attack = sample_count(3).max(1) as f64;
        let mut filter = OnePole::low_pass(from);
        for index in 0..count {
            let white = self.noise();
            let Some(slot) = self.samples.get_mut(start + index) else {
                break;
            };
            let progress = index as f64 / count.max(1) as f64;
            filter.coefficient =
                (1.0 - (-std::f64::consts::TAU * (from + (to - from) * progress) / SAMPLE_RATE as f64).exp())
                    .clamp(0.0, 1.0);
            let sample = filter.low(white);
            let envelope = (index as f64 / attack).min(1.0) * (-decay * progress).exp();
            *slot += sample * envelope * amp;
        }
    }

    /// A single very short transient: the tick of stone on stone.
    fn tick(&mut self, at_ms: u32, amp: f64) {
        let start = sample_count(at_ms);
        let count = sample_count(4);
        let mut filter = OnePole::low_pass(6_000.0);
        for index in 0..count {
            let white = self.noise();
            let Some(slot) = self.samples.get_mut(start + index) else {
                break;
            };
            let progress = index as f64 / count.max(1) as f64;
            *slot += filter.high(white) * (1.0 - progress) * amp;
        }
    }

    /// Scale the mix into the 16-bit range without letting it clip.
    ///
    /// The first and last few milliseconds are faded, because a layer that is
    /// still sounding when the cue ends would be cut off mid-waveform and
    /// that discontinuity is heard as a click.
    fn finish(self) -> Vec<i16> {
        let gain = loudness_gain(&self.samples, CUE_RMS, CUE_PEAK);
        let length = self.samples.len();
        let fade_in = sample_count(3).max(1);
        let fade_out = sample_count(40).max(1);
        self.samples
            .iter()
            .enumerate()
            .map(|(index, sample)| {
                let rise = (index as f64 / fade_in as f64).min(1.0);
                let fall = ((length - index) as f64 / fade_out as f64).min(1.0);
                ((sample * gain * rise * fall).tanh() * i16::MAX as f64) as i16
            })
            .collect()
    }
}

fn sample_count(ms: u32) -> usize {
    (ms as u64 * SAMPLE_RATE as u64 / 1_000) as usize
}

/// Loudness every cue is mixed to, as a fraction of full scale RMS.
///
/// A peak-normalised set is uneven in practice: a dense chord and a single
/// knock can share a peak while one is heard as much louder. Mixing to RMS
/// instead keeps the effects at a similar level, and the peak ceiling stops a
/// transient from clipping.
const CUE_RMS: f64 = 0.12;
/// Peak ceiling for a cue after the loudness mix.
const CUE_PEAK: f64 = 0.95;
/// Loudness the music loops are mixed to: below the cues, so an effect is
/// heard over it rather than beside it.
const MUSIC_RMS: f64 = 0.06;
/// Peak ceiling for a loop after the loudness mix.
const MUSIC_PEAK: f64 = 0.6;

/// The gain that brings `samples` to `target_rms` without passing `ceiling`.
fn loudness_gain(samples: &[f64], target_rms: f64, ceiling: f64) -> f64 {
    if samples.is_empty() {
        return 1.0;
    }
    let sum: f64 = samples.iter().map(|sample| sample * sample).sum();
    let rms = (sum / samples.len() as f64).sqrt();
    let peak = samples
        .iter()
        .fold(0.0f64, |peak, sample| peak.max(sample.abs()));
    let by_loudness = if rms > 1e-9 { target_rms / rms } else { 1.0 };
    let by_peak = if peak > 1e-9 { ceiling / peak } else { 1.0 };
    by_loudness.min(by_peak)
}

/// Synthesise a cue as a complete WAV file.
pub fn wav(cue: Cue) -> Vec<u8> {
    wav_bytes(&synthesise(cue))
}

/// Wrap mono 16-bit samples in a WAV header.
fn wav_bytes(samples: &[i16]) -> Vec<u8> {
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

/// Build a cue out of a few layers: a transient, a body and a tail.
///
/// Each cue is a short piece of sound design rather than a run of beeps, so
/// the game has an original bank that sounds like effects and needs no
/// installed sample library.
fn synthesise(cue: Cue) -> Vec<i16> {
    let mut mix = Mixer::new(cue.length_ms());
    match cue {
        // A shovel biting into earth: a damp noise burst over a falling thud.
        Cue::Dig => {
            mix.tick(0, 0.5);
            mix.noise_band(0, 150, 0.9, 1_800.0, 600.0, 5.0);
            mix.tone(0, 190, 95.0, 55.0, 0.55, 4.0, Shape::Sine);
        }
        // A pick ringing off a seam: two metallic partials over a small thud.
        Cue::Mined => {
            mix.tick(0, 0.45);
            mix.tone(0, 190, 1_320.0, 1_290.0, 0.3, 7.0, Shape::Sine);
            mix.tone(4, 150, 1_980.0, 1_940.0, 0.18, 9.0, Shape::Sine);
            mix.tone(0, 120, 120.0, 80.0, 0.3, 5.0, Shape::Sine);
        }
        // Three hammer blows setting a tile, each with its own knock.
        Cue::Build => {
            for (index, at) in [0u32, 120, 230].into_iter().enumerate() {
                let amp = 0.9 - index as f64 * 0.15;
                mix.tick(at, 0.5 * amp);
                mix.noise_band(at, 60, amp, 2_600.0, 900.0, 6.0);
                mix.tone(at, 90, 185.0, 120.0, 0.4 * amp, 6.0, Shape::Sine);
            }
        }
        // A creature answering: a chord rising out of a swell, ending on a ping.
        Cue::Summon => {
            mix.tone(0, 780, 220.0, 440.0, 0.3, 1.6, Shape::Sine);
            mix.tone(0, 780, 330.0, 660.0, 0.2, 1.8, Shape::Sine);
            mix.tone(40, 760, 440.0, 880.0, 0.1, 2.2, Shape::Triangle);
            mix.noise_band(0, 820, 0.12, 900.0, 5_000.0, 1.2);
            mix.tone(660, 220, 1_760.0, 1_720.0, 0.22, 8.0, Shape::Sine);
        }
        // A spell leaving the hand: a whoosh swept up, then a bright tick.
        Cue::Cast => {
            mix.noise_band(0, 520, 0.55, 400.0, 4_200.0, 2.4);
            mix.tone(0, 500, 300.0, 900.0, 0.22, 3.0, Shape::Sine);
            mix.tone(20, 480, 452.0, 1_350.0, 0.1, 3.4, Shape::Triangle);
            mix.tick(430, 0.4);
        }
        // A hero going down: a falling tone with a closing filter, then impact.
        Cue::HeroFell => {
            mix.tone(0, 800, 330.0, 72.0, 0.32, 1.8, Shape::Saw);
            mix.tone(0, 800, 165.0, 48.0, 0.16, 1.6, Shape::Sine);
            mix.noise_band(0, 800, 0.14, 1_200.0, 220.0, 2.6);
            mix.tone(740, 200, 74.0, 44.0, 0.5, 7.0, Shape::Sine);
        }
        // A trap springing: a hard click and a short metallic ring.
        Cue::Trap => {
            mix.tick(0, 0.8);
            mix.tone(0, 170, 2_350.0, 2_300.0, 0.28, 8.0, Shape::Sine);
            mix.tone(6, 130, 3_400.0, 3_320.0, 0.16, 10.0, Shape::Sine);
            mix.tone(0, 120, 96.0, 62.0, 0.35, 6.0, Shape::Sine);
        }
        // A realm won: a four-note fanfare over a held fifth, ringing out.
        Cue::Victory => {
            mix.tone(0, 800, 130.0, 130.0, 0.16, 1.0, Shape::Sine);
            mix.tone(0, 760, 196.0, 196.0, 0.12, 1.2, Shape::Sine);
            for (index, frequency) in [523.0, 659.0, 784.0, 1_046.0].into_iter().enumerate() {
                let at = index as u32 * 140;
                mix.tone(at, 300, frequency, frequency, 0.26, 3.2, Shape::Triangle);
                mix.tone(at, 240, frequency * 2.0, frequency * 2.0, 0.08, 5.0, Shape::Sine);
            }
            mix.tone(560, 880, 1_568.0, 1_560.0, 0.2, 2.0, Shape::Triangle);
            mix.noise_band(560, 900, 0.06, 2_000.0, 7_000.0, 1.4);
        }
        // The heart falling: a low, slow descent that will not resolve.
        Cue::Defeat => {
            mix.tone(0, 1_700, 98.0, 66.0, 0.36, 0.9, Shape::Sine);
            mix.tone(0, 1_700, 147.0, 104.0, 0.22, 1.0, Shape::Triangle);
            mix.tone(60, 1_640, 196.0, 139.0, 0.12, 1.3, Shape::Sine);
            mix.noise_band(0, 1_700, 0.12, 320.0, 140.0, 1.0);
            mix.tone(1_320, 460, 62.0, 40.0, 0.4, 3.0, Shape::Sine);
        }
    }
    mix.finish()
}

/// The two background tracks the port plays: one for the front end, one for a
/// dungeon.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Track {
    /// The slow, open chord cycle heard on the menus.
    Menu,
    /// The lower, slower cycle heard while a level is running.
    Dungeon,
}

impl Track {
    /// File stem and command-line name.
    pub fn name(self) -> &'static str {
        match self {
            Track::Menu => "menu",
            Track::Dungeon => "dungeon",
        }
    }

    /// The loop's length, in milliseconds.
    pub fn length_ms(self) -> u32 {
        match self {
            Track::Menu => 19_200,
            Track::Dungeon => 12_000,
        }
    }

    /// The loop as a complete WAV file, ready to hand to a player.
    pub fn wav(self) -> Vec<u8> {
        wav_bytes(&synthesise_music(self))
    }

    /// The shipped banks that hold this track, in the order their segments
    /// play, when `FREEDKII_RETAIL_AUDIO` asks for the install's music.
    ///
    /// Each bank is a run of numbered MPEG segments (`1pt1-001.mp2`, ...) that
    /// the game streams in order; one loop is one pass over the bank. Which
    /// shipped bank the original picks for a menu or a realm is not recovered
    /// (the executable's chooser builds the names at run time and this install
    /// ships no `Sound/Music` folder), so the choice here is the port's: the
    /// `Zero` bank for the front end and the first part of track 1 for a
    /// dungeon. The other shipped banks (`Track_1_2`..`1_4`, `Track_1SG`,
    /// `Track_3_1`..`3_4`) are left unplayed.
    pub fn retail_banks(self) -> &'static [&'static str] {
        match self {
            Track::Menu => &["Track_ZeroHD.sdt"],
            Track::Dungeon => &["Track_1_1HD.sdt"],
        }
    }
}

/// The chord each bar is built on, in A minor, as a root frequency.
const PROGRESSION: [f64; 4] = [110.0, 87.31, 130.81, 98.0];

/// Build a track as a repeating chord cycle: a pad, a bass note and, on the
/// menu, a bell. Every layer is damped before the bar is over, so the loop
/// point falls in near silence and repeats without a seam.
fn synthesise_music(track: Track) -> Vec<i16> {
    let mut mix = Mixer::new(track.length_ms());
    let (bars, bar_ms) = match track {
        Track::Menu => (8u32, 2_400u32),
        Track::Dungeon => (6, 2_000),
    };
    for bar in 0..bars {
        let root = PROGRESSION[bar as usize % PROGRESSION.len()];
        let at = bar * bar_ms;
        let swell = bar_ms - 200;
        // The pad: root, fifth and octave, each slightly detuned so the
        // chord breathes instead of beating like one organ stop.
        for (index, (ratio, amp)) in [(1.0, 0.16), (1.5, 0.11), (2.0, 0.07)].into_iter().enumerate() {
            let detune = 1.0 + (index as f64 - 1.0) * 0.0015;
            mix.tone(at, swell, root * ratio * detune, root * ratio * detune, amp, 1.4, Shape::Sine);
            mix.tone(at, swell, root * ratio * detune * 2.0, root * ratio * detune * 2.0, amp * 0.25, 2.2, Shape::Triangle);
        }
        // A quiet layer two octaves up. The pad alone has almost all of its
        // energy below 250 Hz, which is felt on a good speaker and lost on a
        // small one; this puts the chord's own notes in the band a laptop
        // reproduces, without adding a melody the cycle did not have.
        mix.tone(
            at,
            swell,
            root * 4.0,
            root * 4.0,
            0.10,
            2.0,
            Shape::Sine,
        );
        mix.tone(
            at,
            swell,
            root * 6.0,
            root * 6.0,
            0.05,
            2.6,
            Shape::Triangle,
        );
        // The bass follows the chord an octave down, on every other bar, so
        // the cycle has a pulse without a drum kit.
        if bar % 2 == 0 {
            mix.tone(at, bar_ms - 150, root / 2.0, root / 2.0 * 1.01, 0.22, 1.1, Shape::Sine);
        }
        match track {
            Track::Menu => {
                // A bell on the offbeat of the second half of the bar.
                let bell = root * 4.0;
                mix.tone(at + bar_ms / 2, 900, bell, bell, 0.12, 5.0, Shape::Sine);
                mix.tone(at + bar_ms / 2, 700, bell * 1.5, bell * 1.5, 0.05, 7.0, Shape::Sine);
            }
            Track::Dungeon => {
                // A distant tap, and a slow noise swell so the dungeon is not
                // a bare chord.
                mix.tick(at + bar_ms / 2, 0.12);
                mix.noise_band(at, bar_ms - 300, 0.05, 240.0, 900.0, 1.0);
            }
        }
    }
    finish_loop(mix)
}

/// Normalise a loop without fading its ends, which would be heard on every
/// repeat.
fn finish_loop(mix: Mixer) -> Vec<i16> {
    let gain = loudness_gain(&mix.samples, MUSIC_RMS, MUSIC_PEAK);
    mix.samples
        .iter()
        .map(|sample| ((sample * gain).tanh() * i16::MAX as f64) as i16)
        .collect()
}

/// One pass of a music program: the WAV to play and, for a shipped segment,
/// the MPEG payload that is decoded into it on first use.
#[derive(Debug)]
struct Segment {
    /// Where the WAV lives in the temporary cache.
    wav: PathBuf,
    /// The stored payload, when this is a shipped `.sdt` entry.
    source: Option<SdtEntry>,
}

impl Segment {
    /// Make sure the WAV is on disk. A synthesised pass is already written, so
    /// only a shipped segment does any work here.
    fn ensure(&self) -> bool {
        if self.wav.exists() {
            return true;
        }
        let Some(source) = &self.source else {
            return false;
        };
        let Some(bytes) = sdt::decode_to_wav(source) else {
            return false;
        };
        std::fs::write(&self.wav, bytes).is_ok()
    }
}

/// What a music thread walks, one pass at a time.
#[derive(Debug)]
struct Program {
    /// The passes, in play order.
    segments: Vec<Segment>,
    /// How long a pass should last, when the program knows it; a shipped
    /// segment's length is left to the player and the file.
    pass: Option<std::time::Duration>,
}

/// A track playing on a loop.
///
/// The loop is a separate thread because each pass is a fresh player process:
/// the thread waits for one to finish and starts the next. Dropping the handle
/// stops it.
#[derive(Debug)]
pub struct Music {
    track: Track,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Music {
    /// Which track this is.
    pub fn track(&self) -> Track {
        self.track
    }

    /// Stop the loop and wait for the player to be gone.
    pub fn stop(&mut self) {
        self.stop
            .store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Music {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Start a track looping. Returns `None` when no player is installed, because
/// then there is nothing to loop.
pub fn play_music(track: Track) -> Option<Music> {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let program = retail_program(track).unwrap_or_else(|| synth_program(track));
    let first_segment = program.segments.first()?;
    if !first_segment.ensure() {
        return None;
    }
    // Spawn once here so a machine with no player does not get a thread that
    // does nothing.
    let mut first = spawn_player(&first_segment.wav)?;
    let stop = Arc::new(AtomicBool::new(false));
    let thread = {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            let mut index = 0usize;
            loop {
                let started = std::time::Instant::now();
                // Wait for this pass to end, checking for a stop as we go so
                // the music stops promptly rather than at the loop point.
                loop {
                    match first.try_wait() {
                        Ok(Some(_)) => break,
                        Ok(None) => {}
                        Err(_) => return,
                    }
                    if stop.load(Ordering::Relaxed) {
                        let _ = first.kill();
                        let _ = first.wait();
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(80));
                }
                // A player that gives up long before the file ends (no sound
                // server, for instance) would otherwise be restarted as fast
                // as it exits, so stop instead of spinning. A shipped segment
                // has no known length, so it only has to outlast a start-up.
                let gave_up = match program.pass {
                    Some(pass) => started.elapsed() < pass / 2,
                    None => started.elapsed() < std::time::Duration::from_millis(200),
                };
                if gave_up || stop.load(Ordering::Relaxed) {
                    return;
                }
                index = (index + 1) % program.segments.len();
                let segment = &program.segments[index];
                if !segment.ensure() {
                    return;
                }
                match spawn_player(&segment.wav) {
                    Some(child) => first = child,
                    None => return,
                }
            }
        })
    };
    Some(Music {
        track,
        stop,
        thread: Some(thread),
    })
}

/// The synthesised loop, written on first use.
fn synth_program(track: Track) -> Program {
    let mut segments = Vec::new();
    let dir = std::env::temp_dir().join("freedkii-music");
    if std::fs::create_dir_all(&dir).is_ok() {
        let path = dir.join(format!("{}-{BANK_REVISION}.wav", track.name()));
        if !path.exists() {
            let _ = std::fs::write(&path, track.wav());
        }
        segments.push(Segment {
            wav: path,
            source: None,
        });
    }
    Program {
        segments,
        pass: Some(std::time::Duration::from_millis(track.length_ms() as u64)),
    }
}

/// The install's own music segments, when `FREEDKII_RETAIL_AUDIO` asks for
/// them and the banks can be read.
fn retail_program(track: Track) -> Option<Program> {
    if std::env::var_os("FREEDKII_RETAIL_AUDIO").is_none() {
        return None;
    }
    let global = shipped_sounds()?;
    let mut segments = Vec::new();
    for name in track.retail_banks() {
        let bank = SdtBank::open(&global.join(name)).ok()?;
        let stem = bank_stem(&bank).to_string();
        for entry in &bank.entries {
            if !entry.has_audio() {
                continue;
            }
            let wav = cached_wav(&stem, &entry.name)?;
            segments.push(Segment {
                wav,
                source: Some(entry.clone()),
            });
        }
    }
    if segments.is_empty() {
        None
    } else {
        Some(Program {
            segments,
            pass: None,
        })
    }
}

/// The `Sfx/Global` folder of the install, when one is found.
fn shipped_sounds() -> Option<PathBuf> {
    let root = detect_data()?;
    for candidate in [root.clone(), root.join("Sound"), root.join("Data/Sound")] {
        let global = candidate.join("Sfx/Global");
        if global.is_dir() {
            return Some(global);
        }
    }
    None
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

/// Play a cue. The port's own cue is the default, so the game sounds the same
/// with or without an install; set `FREEDKII_RETAIL_AUDIO` to hear the shipped
/// bank instead. Returns false when no player is installed; the game never
/// fails because audio is unavailable.
pub fn play(cue: Cue) -> bool {
    if std::env::var_os("FREEDKII_RETAIL_AUDIO").is_some() && play_shipped(cue) {
        return true;
    }
    play_synth(cue) || play_shipped(cue)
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
    let Some(path) = cached_wav(bank_stem(bank), &entry.name) else {
        return false;
    };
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

/// The bank's file stem, which keys its entries in the WAV cache.
fn bank_stem(bank: &SdtBank) -> &str {
    bank.path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("bank")
}

/// Where a decoded entry's WAV is cached, whether or not it exists yet.
fn cached_wav(bank: &str, name: &str) -> Option<PathBuf> {
    let dir = std::env::temp_dir().join("freedkii-sdt");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir.join(format!("{bank}-{}.wav", safe_name(name))))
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
    // The revision keeps a wave written by an older build from being played
    // after the synthesis changes.
    let path = dir.join(format!("{}-{BANK_REVISION}.wav", cue.name()));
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
    /// Wait for the player to finish on its own.
    ///
    /// The hear check walks a directory one file at a time, so it needs the
    /// player to be done before the next one starts.
    pub fn wait(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.wait();
        }
    }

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

/// The players we know how to drive, with the flags that make each one quiet
/// and non-interactive, in order of preference.
const PLAYERS: [(&str, &[&str]); 6] = [
    ("paplay", &[]),
    ("pw-play", &[]),
    ("aplay", &["-q"]),
    ("ffplay", &["-nodisp", "-autoexit", "-loglevel", "quiet"]),
    ("afplay", &[]),
    ("play", &["-q"]),
];

fn spawn_player(path: &Path) -> Option<Child> {
    for (player, flags) in PLAYERS {
        let spawned = Command::new(player)
            .args(flags)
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
            let expected = cue.length_ms() as u64 * SAMPLE_RATE as u64 / 1_000;
            assert_eq!(samples.len() as u64, expected);
            assert_eq!(cue.duration_ms(), cue.length_ms());
        }
    }

    #[test]
    fn music_loops_are_the_length_they_claim() {
        for track in [Track::Menu, Track::Dungeon] {
            let bytes = track.wav();
            let data = u32::from_le_bytes([bytes[40], bytes[41], bytes[42], bytes[43]]);
            assert_eq!(data as usize, bytes.len() - 44);
            let samples: Vec<i16> = bytes[44..]
                .chunks_exact(2)
                .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            assert_eq!(samples.len() as u64, track.length_ms() as u64 * SAMPLE_RATE as u64 / 1_000);
            assert!(samples.iter().any(|sample| sample.abs() > 2_000), "{} is silent", track.name());
            // The loop point is only inaudible if the ends have decayed, so
            // neither end may be sounding.
            for edge in [samples[0], samples[samples.len() - 1]] {
                assert!(edge.abs() < 400, "{} clicks at the loop point", track.name());
            }
        }
    }

    #[test]
    fn every_track_names_a_retail_bank() {
        for track in [Track::Menu, Track::Dungeon] {
            let banks = track.retail_banks();
            assert!(!banks.is_empty(), "{} names no retail bank", track.name());
            assert!(banks.iter().all(|bank| bank.ends_with(".sdt")));
        }
        assert_ne!(Track::Menu.retail_banks(), Track::Dungeon.retail_banks());
    }

    #[test]
    fn retail_music_banks_are_shipped_segment_banks() {
        let Some(data) = std::env::var_os("DK2_DATA") else {
            eprintln!(
                "skipping the retail music check: set DK2_DATA to the install's Data directory"
            );
            return;
        };
        let global = Path::new(&data).join("Sound/Sfx/Global");
        let mut checked = 0;
        for track in [Track::Menu, Track::Dungeon] {
            for name in track.retail_banks() {
                let bank = SdtBank::open(&global.join(name))
                    .unwrap_or_else(|error| panic!("{name}: {error}"));
                let audio = bank.entries.iter().filter(|entry| entry.has_audio()).count();
                assert!(audio > 0, "{name} holds no audio segments");
                for entry in bank.entries.iter().filter(|entry| entry.has_audio()) {
                    assert_eq!(
                        entry.data.first().copied(),
                        Some(0xff),
                        "{name}: {} is not MPEG audio",
                        entry.name
                    );
                }
                checked += 1;
            }
        }
        assert!(checked >= 2, "only {checked} retail music bank(s) checked");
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
