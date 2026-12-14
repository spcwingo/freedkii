//! The game's own sound banks.
//!
//! Dungeon Keeper II stores every wave in `.sdt` banks under
//! `Data/Sound/Sfx/Global`. A bank is a flat container:
//!
//! ```text
//! 0x00  u32  entry count
//! 0x04  u32  entry count offsets, absolute from the start of the file
//! ...        entry headers, 40 bytes each
//!            u32 header size (40)
//!            u32 data size
//!            u8  file name[16], NUL padded and often truncated
//!            u16 sample rate
//!            u8  resolution
//!            u8  type: 0 blank, 36 mono MPEG-1 layer II, 37 stereo
//!            u32 unused
//!            u32 sample count
//!            u32 unused
//! ...        the data, at header + header size
//! ```
//!
//! The payloads are plain MPEG audio (every one begins `FF F7` or `FF FF`),
//! so the game plays them through FFmpeg when it is installed. Entries are
//! addressed by their truncated 16-byte name, which is why lookup is by
//! prefix: `Killcreat_spec.` and `choirheal2tc2.m` are the complete stored
//! names of longer file names.

use std::path::{Path, PathBuf};

/// Bytes of one entry header.
pub const ENTRY_HEADER: usize = 40;
/// Entry type of an empty slot.
pub const TYPE_BLANK: u8 = 0;
/// Entry type of a mono MPEG-1 layer II stream.
pub const TYPE_MONO: u8 = 36;
/// Entry type of a stereo MPEG-1 layer II stream.
pub const TYPE_STEREO: u8 = 37;
/// Longest name a bank stores.
pub const NAME_BYTES: usize = 16;

/// Why a bank could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SdtError {
    /// Too short for the count and the first offset.
    TooShort,
    /// The entry count is absurd.
    BadCount(u32),
    /// An offset points outside the file.
    BadOffset {
        /// Index of the entry.
        index: usize,
        /// Offset that was read.
        offset: usize,
        /// Length of the file.
        length: usize,
    },
    /// A header or payload does not fit the file.
    BadEntry {
        /// Index of the entry.
        index: usize,
        /// Offset of the entry.
        offset: usize,
    },
}

impl std::fmt::Display for SdtError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SdtError::TooShort => write!(f, "too short for an .sdt header"),
            SdtError::BadCount(count) => write!(f, "implausible entry count {count}"),
            SdtError::BadOffset {
                index,
                offset,
                length,
            } => write!(
                f,
                "entry {index} at {offset:#x} is outside a {length}-byte bank"
            ),
            SdtError::BadEntry { index, offset } => {
                write!(f, "entry {index} at {offset:#x} does not fit the bank")
            }
        }
    }
}

/// One wave in a bank.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SdtEntry {
    /// Stored name, at most 16 bytes and often truncated.
    pub name: String,
    /// Sample rate in hertz.
    pub sample_rate: u16,
    /// Bits per sample, as declared.
    pub resolution: u8,
    /// [`TYPE_BLANK`], [`TYPE_MONO`] or [`TYPE_STEREO`].
    pub kind: u8,
    /// Declared sample count.
    pub samples: u32,
    /// The MPEG audio payload.
    pub data: Vec<u8>,
}

impl SdtEntry {
    /// Whether this slot holds audio.
    pub fn has_audio(&self) -> bool {
        !self.data.is_empty() && matches!(self.kind, TYPE_MONO | TYPE_STEREO)
    }

    /// Duration in milliseconds from the declared sample count.
    pub fn duration_ms(&self) -> u32 {
        if self.sample_rate == 0 {
            return 0;
        }
        (self.samples as u64 * 1000 / self.sample_rate as u64) as u32
    }
}

/// A parsed `.sdt` bank.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SdtBank {
    /// Where it was read from, if it came from disk.
    pub path: PathBuf,
    /// Entries in file order.
    pub entries: Vec<SdtEntry>,
}

impl SdtBank {
    /// Parse a bank from memory.
    pub fn parse(bytes: &[u8], path: PathBuf) -> Result<SdtBank, SdtError> {
        if bytes.len() < 8 {
            return Err(SdtError::TooShort);
        }
        let count = u32_at(bytes, 0);
        if count == 0 || count > 100_000 {
            return Err(SdtError::BadCount(count));
        }
        if 4 + count as usize * 4 > bytes.len() {
            return Err(SdtError::TooShort);
        }
        let mut entries = Vec::with_capacity(count as usize);
        for index in 0..count as usize {
            let offset = u32_at(bytes, 4 + index * 4) as usize;
            if offset < 8 || offset + ENTRY_HEADER > bytes.len() {
                return Err(SdtError::BadOffset {
                    index,
                    offset,
                    length: bytes.len(),
                });
            }
            let header_size = u32_at(bytes, offset) as usize;
            let data_size = u32_at(bytes, offset + 4) as usize;
            if header_size < ENTRY_HEADER || offset + header_size + data_size > bytes.len() {
                return Err(SdtError::BadEntry { index, offset });
            }
            let name = bytes[offset + 8..offset + 8 + NAME_BYTES]
                .split(|byte| *byte == 0)
                .next()
                .unwrap_or(&[]);
            let data_start = offset + header_size;
            entries.push(SdtEntry {
                name: String::from_utf8_lossy(name).into_owned(),
                sample_rate: u16_at(bytes, offset + 24),
                resolution: bytes[offset + 26],
                kind: bytes[offset + 27],
                samples: u32_at(bytes, offset + 32),
                data: bytes[data_start..data_start + data_size].to_vec(),
            });
        }
        Ok(SdtBank { path, entries })
    }

    /// Read and parse a bank.
    pub fn open(path: &Path) -> Result<SdtBank, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        SdtBank::parse(&bytes, path.to_path_buf()).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The first entry whose name starts with `prefix`, ignoring case.
    ///
    /// Names are truncated to 16 bytes, so `"heartexplo"` finds
    /// `heartexplo_3.mp`.
    pub fn find(&self, prefix: &str) -> Option<&SdtEntry> {
        let prefix = prefix.to_ascii_lowercase();
        self.entries
            .iter()
            .find(|entry| entry.has_audio() && entry.name.to_ascii_lowercase().starts_with(&prefix))
    }

    /// The entry exactly at `index`.
    pub fn get(&self, index: usize) -> Option<&SdtEntry> {
        self.entries.get(index)
    }
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    match bytes.get(offset..offset + 4) {
        Some(slice) => u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]),
        None => 0,
    }
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    match bytes.get(offset..offset + 2) {
        Some(slice) => u16::from_le_bytes([slice[0], slice[1]]),
        None => 0,
    }
}

/// Decode one MPEG audio payload to a WAV file with FFmpeg.
///
/// The payload is fed on standard input and the WAV comes back on standard
/// output, so nothing is written unless the caller asks for it. Returns
/// `None` when FFmpeg is absent or the stream cannot be decoded.
pub fn decode_to_wav(entry: &SdtEntry) -> Option<Vec<u8>> {
    if !entry.has_audio() {
        return None;
    }
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            // FFmpeg's MPEG-audio demuxer is named `mp3`; it reads layers I,
            // II and III, and `mp2` exists only as an encoder.
            "-f",
            "mp3",
            "-i",
            "pipe:0",
            "-f",
            "wav",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // The payload can be larger than a pipe buffer while FFmpeg is already
    // writing its own output, so feed the input from its own thread. Writing
    // it here first would deadlock: FFmpeg fills the output pipe, stops
    // reading, and this process blocks on the input pipe.
    let mut stdin = child.stdin.take()?;
    let payload = entry.data.clone();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&payload);
    });
    let output = child.wait_with_output().ok()?;
    let _ = writer.join();
    if !output.status.success() {
        return None;
    }
    let wav = output.stdout;
    if wav.len() > 44 && &wav[..4] == b"RIFF" && &wav[8..12] == b"WAVE" {
        Some(wav)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bank() -> Vec<u8> {
        // Two entries: a mono tone and an empty slot.
        let names = [
            b"tone_a.mp2\0\0\0\0\0\0".as_slice(),
            b"Blank\0\0\0\0\0\0\0\0\0\0\0".as_slice(),
        ];
        let mut bytes = vec![0u8; 4 + 2 * 4];
        let mut offsets = Vec::new();
        for (index, name) in names.iter().enumerate() {
            let offset = bytes.len() as u32;
            offsets.push(offset);
            let data: &[u8] = if index == 0 {
                &[0xFF, 0xF7, 0x42, 0xC0]
            } else {
                &[]
            };
            let mut header = vec![0u8; ENTRY_HEADER];
            header[0..4].copy_from_slice(&(ENTRY_HEADER as u32).to_le_bytes());
            header[4..8].copy_from_slice(&(data.len() as u32).to_le_bytes());
            header[8..8 + NAME_BYTES].copy_from_slice(name);
            header[24..26].copy_from_slice(&22_050u16.to_le_bytes());
            header[26] = 16;
            header[27] = if index == 0 { TYPE_MONO } else { TYPE_BLANK };
            header[32..36].copy_from_slice(&(data.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&header);
            bytes.extend_from_slice(data);
        }
        bytes[0..4].copy_from_slice(&2u32.to_le_bytes());
        for (index, offset) in offsets.iter().enumerate() {
            bytes[4 + index * 4..8 + index * 4].copy_from_slice(&offset.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn parses_entries_and_skips_blank_slots() {
        let bank = SdtBank::parse(&bank(), PathBuf::from("test.sdt")).unwrap();
        assert_eq!(bank.entries.len(), 2);
        assert_eq!(bank.entries[0].name, "tone_a.mp2");
        assert_eq!(bank.entries[0].kind, TYPE_MONO);
        assert_eq!(bank.entries[0].sample_rate, 22_050);
        assert_eq!(bank.entries[0].data, [0xFF, 0xF7, 0x42, 0xC0]);
        assert!(bank.find("TONE").is_some());
        assert!(bank.find("blank").is_none());
        assert!(bank.entries[1].data.is_empty());
    }

    #[test]
    fn rejects_truncated_banks() {
        let bytes = bank();
        assert!(SdtBank::parse(&bytes[..6], PathBuf::new()).is_err());
        assert!(SdtBank::parse(&bytes[..12], PathBuf::new()).is_err());
        let mut wrong = bytes.clone();
        wrong[4..8].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        assert!(SdtBank::parse(&wrong, PathBuf::new()).is_err());
    }

    #[test]
    fn an_empty_slot_has_no_duration_or_audio() {
        let bank = SdtBank::parse(&bank(), PathBuf::new()).unwrap();
        assert!(!bank.entries[1].has_audio());
        assert_eq!(bank.entries[1].duration_ms(), 0);
        assert!(decode_to_wav(&bank.entries[1]).is_none());
    }
}
