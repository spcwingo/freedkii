//! Reader for the shipped `Data/Text/Default` string tables.
//!
//! Every line of level text, briefings and speech subtitles sits in a `BFST`
//! container with a sibling `MBToUni.dat` glyph table. The text is not ASCII:
//! each byte is a glyph code, and `MBToUni.dat` maps glyph `n` to the Unicode
//! character stored at entry `n - 1`. Decoding `0x3d 0x15 0x19 0x19 0x0c ...`
//! through that table gives `Well done`, which is the first string of
//! `LEVEL1.str` — proof that the byte is a glyph code and the table starts at
//! glyph 1, not 0.
//!
//! ```text
//! BFST
//! 0x00  u32  magic             "BFST"
//! 0x04  u32  total characters
//! 0x08  u32  string count
//! 0x0c       u32 offsets[count]   relative to 0x0c
//!            records: u32 word (low byte flags, upper 24 bits length),
//!                     then `length` glyph bytes
//! ```
//!
//! `MBToUni.dat` is `BFMU`, four zero bytes, then `u16` glyphs from code 1.

use std::fmt;
use std::path::{Path, PathBuf};

/// Signature of a string table.
pub const TABLE: &[u8; 4] = b"BFST";
/// Signature of the glyph map.
pub const GLYPHS: &[u8; 4] = b"BFMU";

/// Glyph code to Unicode, from `MBToUni.dat`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlyphMap {
    table: Vec<u16>,
}

impl GlyphMap {
    /// Parse `MBToUni.dat`.
    pub fn parse(bytes: &[u8]) -> Result<GlyphMap, TextError> {
        if bytes.len() < 8 {
            return Err(TextError::TooShort);
        }
        if &bytes[..4] != GLYPHS {
            return Err(TextError::WrongMagic {
                expected: "BFMU".to_string(),
                found: String::from_utf8_lossy(&bytes[..4]).into_owned(),
            });
        }
        let table: Vec<u16> = bytes[8..]
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        if table.is_empty() {
            return Err(TextError::Empty);
        }
        Ok(GlyphMap { table })
    }

    /// Number of glyphs in the map.
    pub fn len(&self) -> usize {
        self.table.len()
    }

    /// Whether the map holds no glyphs.
    pub fn is_empty(&self) -> bool {
        self.table.is_empty()
    }

    /// Decode one glyph code. Code 0 is the terminator; codes past the map
    /// become `?` rather than shifting the rest of the line.
    pub fn glyph(&self, code: u8) -> char {
        if code == 0 {
            return '\0';
        }
        self.table
            .get(code as usize - 1)
            .and_then(|unit| char::from_u32(*unit as u32))
            .unwrap_or('?')
    }

    /// Decode a glyph-coded byte string, stopping at the first terminator.
    pub fn decode(&self, bytes: &[u8]) -> String {
        let mut text = String::new();
        for byte in bytes {
            if *byte == 0 {
                break;
            }
            let ch = self.glyph(*byte);
            if ch != '\0' {
                text.push(ch);
            }
        }
        text
    }
}

/// One decoded `.str` file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StringsFile {
    /// Strings in table order. Ids the trigger file names index this list.
    pub strings: Vec<String>,
}

impl StringsFile {
    /// Parse a `BFST` string table.
    pub fn parse(bytes: &[u8], glyphs: &GlyphMap) -> Result<StringsFile, TextError> {
        if bytes.len() < 0x0c {
            return Err(TextError::TooShort);
        }
        if &bytes[..4] != TABLE {
            return Err(TextError::WrongMagic {
                expected: "BFST".to_string(),
                found: String::from_utf8_lossy(&bytes[..4]).into_owned(),
            });
        }
        let count = u32_at(bytes, 0x08) as usize;
        let table_end = 0x0cusize
            .checked_add(count.saturating_mul(4))
            .ok_or(TextError::BadTable)?;
        if table_end > bytes.len() {
            return Err(TextError::BadTable);
        }
        let mut strings = Vec::with_capacity(count);
        for index in 0..count {
            let offset = u32_at(bytes, 0x0c + index * 4) as usize;
            let record = match 0x0cusize.checked_add(offset) {
                Some(record) if record + 4 <= bytes.len() => record,
                _ => {
                    strings.push(String::new());
                    continue;
                }
            };
            let word = u32_at(bytes, record);
            let length = (word >> 8) as usize;
            let start = record + 4;
            let end = start.saturating_add(length).min(bytes.len());
            strings.push(glyphs.decode(&bytes[start..end]));
        }
        Ok(StringsFile { strings })
    }

    /// A string by trigger id.
    pub fn get(&self, id: u32) -> Option<&str> {
        self.strings.get(id as usize).map(String::as_str)
    }

    /// Number of strings.
    pub fn len(&self) -> usize {
        self.strings.len()
    }

    /// Whether the table is empty.
    pub fn is_empty(&self) -> bool {
        self.strings.is_empty()
    }
}

/// Why a text table could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextError {
    /// Too short for the header.
    TooShort,
    /// Another signature.
    WrongMagic {
        /// Expected signature.
        expected: String,
        /// Found signature.
        found: String,
    },
    /// The glyph map holds no entries.
    Empty,
    /// The offset table runs past the file.
    BadTable,
}

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TextError::TooShort => write!(f, "too short for a text header"),
            TextError::WrongMagic { expected, found } => {
                write!(f, "expected {expected}, found {found}")
            }
            TextError::Empty => write!(f, "the glyph map is empty"),
            TextError::BadTable => write!(f, "the string offset table runs past the file"),
        }
    }
}

impl std::error::Error for TextError {}

/// Where the install keeps its text.
pub fn text_dir(maps: &Path) -> Option<PathBuf> {
    let editor = maps.parent()?;
    let data = editor.parent()?;
    let dir = data.join("Text").join("Default");
    dir.is_dir().then_some(dir)
}

/// Read `<dir>/<name>.str`, matching the name case-insensitively.
pub fn load(dir: &Path, name: &str, glyphs: &GlyphMap) -> Option<(PathBuf, StringsFile)> {
    let want = format!("{name}.str").to_ascii_lowercase();
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let file = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if file != want {
            continue;
        }
        let path = entry.path();
        let bytes = std::fs::read(&path).ok()?;
        let strings = StringsFile::parse(&bytes, glyphs).ok()?;
        return Some((path, strings));
    }
    None
}

/// Read `MBToUni.dat` and `<prefix>.str` from a text directory.
pub fn level_strings(maps: &Path, prefix: &str) -> Option<(StringsFile, StringsFile)> {
    let dir = text_dir(maps)?;
    let glyph_bytes = std::fs::read(dir.join("MBToUni.dat")).ok()?;
    let glyphs = GlyphMap::parse(&glyph_bytes).ok()?;
    let strings = load(&dir, prefix, &glyphs).map(|(_, file)| file);
    let speeches = load(&dir, "Speech", &glyphs).map(|(_, file)| file);
    match (strings, speeches) {
        (Some(strings), Some(speeches)) => Some((strings, speeches)),
        (Some(strings), None) => Some((strings, StringsFile::default())),
        _ => None,
    }
}

/// Read `<prefix>_BRIEFING.str`, the level's opening briefing, from a text
/// directory. The original shows this table on the screen that condition 72
/// waits for.
pub fn briefing_strings(maps: &Path, prefix: &str) -> Option<StringsFile> {
    let dir = text_dir(maps)?;
    let glyph_bytes = std::fs::read(dir.join("MBToUni.dat")).ok()?;
    let glyphs = GlyphMap::parse(&glyph_bytes).ok()?;
    load(&dir, &format!("{prefix}_BRIEFING"), &glyphs).map(|(_, file)| file)
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyphs() -> GlyphMap {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(GLYPHS);
        bytes.extend_from_slice(&[0, 0, 0, 0]);
        for ch in ['A', 'B', ' ', '!', 'e'] {
            bytes.extend_from_slice(&(ch as u16).to_le_bytes());
        }
        GlyphMap::parse(&bytes).unwrap()
    }

    fn table(strings: &[&[u8]]) -> Vec<u8> {
        let count = strings.len();
        let mut data = Vec::new();
        let mut offsets = Vec::new();
        for text in strings {
            // Offsets are relative to 0x0c, so the first record sits just
            // past the offset table.
            offsets.push((4 * count + data.len()) as u32);
            let word = ((text.len() as u32) << 8) | 1;
            data.extend_from_slice(&word.to_le_bytes());
            data.extend_from_slice(text);
        }
        let mut bytes = Vec::new();
        bytes.extend_from_slice(TABLE);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&(count as u32).to_le_bytes());
        for offset in offsets {
            bytes.extend_from_slice(&offset.to_le_bytes());
        }
        bytes.extend_from_slice(&data);
        bytes
    }

    #[test]
    fn glyphs_are_one_based() {
        let glyphs = glyphs();
        assert_eq!(glyphs.glyph(1), 'A');
        assert_eq!(glyphs.glyph(2), 'B');
        assert_eq!(glyphs.glyph(3), ' ');
        assert_eq!(glyphs.glyph(0), '\0');
    }

    #[test]
    fn reads_strings_and_stops_at_the_terminator() {
        let file = StringsFile::parse(&table(&[&[1, 2], &[2, 3, 1]]), &glyphs()).unwrap();
        assert_eq!(file.get(0), Some("AB"));
        assert_eq!(file.get(1), Some("B A"));
        assert_eq!(file.get(2), None);
    }

    #[test]
    fn rejects_foreign_tables() {
        assert!(matches!(
            StringsFile::parse(b"nope", &glyphs()).unwrap_err(),
            TextError::TooShort
        ));
        let mut bytes = table(&[&[1]]);
        bytes[0] = b'X';
        assert!(matches!(
            StringsFile::parse(&bytes, &glyphs()).unwrap_err(),
            TextError::WrongMagic { .. }
        ));
    }
}
