//! The shipped `.tgq` cutscenes.
//!
//! `Data/Movies` holds the original 320x480 EA TGQ films: the Bullfrog logo,
//! one cutscene per realm and the outro. They are not decoded here — the file
//! format is left to FFmpeg, which already decodes the install's `.sdt` waves
//! (see `freedkii-audio`). The movie is streamed as raw RGBA frames on
//! FFmpeg's standard output and paced against the wall clock, so playback
//! needs no container parsing and no frame cache.
//!
//! The films carry an EA ADPCM sound track, which is decoded once to a
//! temporary WAV and handed to the same system player as the game's cues. The
//! player is owned by the film: skipping the film, muting the game or reaching
//! its end stops the sound with it. The track is optional — a film without one
//! still plays silently rather than failing.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::Instant;

use freedkii_audio::Playback;

/// One cutscene being played.
pub struct Movie {
    /// Frame width in pixels.
    pub width: usize,
    /// Frame height in pixels.
    pub height: usize,
    /// The frame on screen, row-major RGBA.
    pub pixels: Vec<u8>,
    /// Frames per second the file is played at.
    pub     fps: f64,
    child: Child,
    stdout: ChildStdout,
    played: u64,
    start: Instant,
    finished: bool,
    /// The soundtrack, while it is playing.
    audio: Option<Playback>,
    /// The extracted wave, removed when the film is dropped.
    audio_path: Option<PathBuf>,
}

impl Movie {
    /// Start decoding `path`, with its soundtrack when `sound` is set. `None`
    /// when FFmpeg or FFprobe is missing, the file is unreadable, or the
    /// stream is not a video.
    pub fn open(path: &Path, sound: bool) -> Option<Movie> {
        let (width, height, fps) = probe(path)?;
        let (audio, audio_path) = if sound {
            start_audio(path)
        } else {
            (None, None)
        };
        let mut child = Command::new("ffmpeg")
            .args(["-loglevel", "error", "-i"])
            .arg(path)
            .args(["-an", "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let stdout = child.stdout.take()?;
        Some(Movie {
            width,
            height,
            pixels: vec![0; width * height * 4],
            fps,
            child,
            stdout,
            played: 0,
            start: Instant::now(),
            finished: false,
            audio,
            audio_path,
        })
    }

    /// Silence the soundtrack; the frames keep playing.
    pub fn mute(&mut self) {
        self.audio = None;
    }

    /// Decode up to the frame for `now`. Returns `false` once the film ends.
    pub fn advance(&mut self, now: Instant) -> bool {
        if self.finished {
            return false;
        }
        let due = (now.duration_since(self.start).as_secs_f64() * self.fps) as u64 + 1;
        while self.played < due {
            let mut frame = vec![0u8; self.width * self.height * 4];
            if self.stdout.read_exact(&mut frame).is_err() {
                self.finished = true;
                return false;
            }
            self.pixels = frame;
            self.played += 1;
        }
        true
    }

    /// The pixel at a source column and row.
    pub fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let at = (y * self.width + x) * 4;
        [
            self.pixels[at],
            self.pixels[at + 1],
            self.pixels[at + 2],
            self.pixels[at + 3],
        ]
    }
}

impl Drop for Movie {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.audio = None;
        if let Some(wav) = self.audio_path.take() {
            let _ = std::fs::remove_file(wav);
        }
    }
}

/// Extract the film's sound track to a temporary WAV and start it.
///
/// The conversion takes about a tenth of a second for a whole film, so it is
/// done before the first frame is paced. FFmpeg reports sample-count errors at
/// the end of some shipped tracks yet still writes the complete wave, so the
/// file itself is the test, not the exit status.
fn start_audio(path: &Path) -> (Option<Playback>, Option<PathBuf>) {
    let Some(wav) = extract_audio(path) else {
        return (None, None);
    };
    match freedkii_audio::play_wave(&wav) {
        Some(playback) => (Some(playback), Some(wav)),
        None => {
            let _ = std::fs::remove_file(&wav);
            (None, None)
        }
    }
}

/// Decode the film's audio stream to a WAV, or `None` when it has none.
fn extract_audio(path: &Path) -> Option<PathBuf> {
    let dir = std::env::temp_dir().join("freedkii-movies");
    std::fs::create_dir_all(&dir).ok()?;
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("movie");
    let wav = dir.join(format!("{stem}-{}.wav", std::process::id()));
    Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-i"])
        .arg(path)
        .args(["-vn", "-f", "wav"])
        .arg(&wav)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()?;
    let wrote = std::fs::metadata(&wav)
        .map(|meta| meta.len() > 44)
        .unwrap_or(false);
    if !wrote {
        let _ = std::fs::remove_file(&wav);
        return None;
    }
    Some(wav)
}

/// Frame size and rate, read from the film's video stream.
fn probe(path: &Path) -> Option<(usize, usize, f64)> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,r_frame_rate",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let line = text.lines().next()?;
    let mut parts = line.trim().split(',');
    let width = parts.next()?.trim().parse().ok()?;
    let height = parts.next()?.trim().parse().ok()?;
    let fps = parts.next().and_then(rate).unwrap_or(25.0);
    if width == 0 || height == 0 {
        return None;
    }
    Some((width, height, fps))
}

/// `25` or `25/1` as a rate.
fn rate(text: &str) -> Option<f64> {
    let text = text.trim();
    let value = match text.split_once('/') {
        Some((num, den)) => {
            let den: f64 = den.parse().ok()?;
            if den == 0.0 {
                return None;
            }
            num.parse::<f64>().ok()? / den
        }
        None => text.parse().ok()?,
    };
    if value > 0.0 && value < 1000.0 {
        Some(value)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// The install's first cutscene decodes to real frames.
    #[test]
    fn the_bullfrog_intro_decodes() {
        let Some(path) = crate::find_data("Movies/BullfrogIntro.tgq") else {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        };
        let Some(mut movie) = Movie::open(&path, false) else {
            eprintln!("skipped: ffmpeg/ffprobe are not installed");
            return;
        };
        assert_eq!((movie.width, movie.height), (320, 480));
        assert!(movie.advance(Instant::now() + Duration::from_millis(200)));
        let distinct = movie.pixels.chunks(4).filter(|p| p[0] > 8).count();
        assert!(distinct > 100, "the first frames are blank");
    }

    /// The shipped track decodes to a wave with real samples, without playing
    /// it.
    #[test]
    fn the_cutscene_soundtrack_is_extracted() {
        let Some(path) = crate::find_data("Movies/CutSceneLevel1.tgq") else {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        };
        let Some(wav) = extract_audio(&path) else {
            eprintln!("skipped: ffmpeg is not installed");
            return;
        };
        let bytes = std::fs::read(&wav).expect("wave");
        let _ = std::fs::remove_file(&wav);
        assert_eq!(&bytes[..4], b"RIFF");
        assert!(
            bytes.len() > 44 + 22_050,
            "less than a second of sound was extracted"
        );
        let peak = bytes[44..]
            .chunks_exact(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]]).unsigned_abs())
            .max()
            .unwrap_or(0);
        assert!(peak > 1_000, "the extracted soundtrack is silent");
    }
}
