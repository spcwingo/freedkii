//! Reader for the `DWFB` asset archives shipped with Dungeon Keeper II.
//!
//! # Provenance of the format
//!
//! Everything here was derived statically from the five archives in a retail
//! install (`Paths`, `Sprite`, `Frontend`, `Meshes`, `EngineTextures`). The
//! invariants below held for every entry in every archive:
//!
//! ```text
//! offset  size  field
//! 0x00    4     magic "DWFB"
//! 0x04    4     version, always 2 in retail data
//! 0x08    0x40  reserved, zero
//! 0x48    4     entry count
//! 0x4C    4     observed value, unknown meaning (not a size or offset)
//! 0x50    0x28  entry[0]
//! ...           entry[n-1]
//! 0x50+0x28*n   zero padding, then the first data blob
//! ```
//!
//! Entry layout (little-endian `u32`):
//!
//! ```text
//! +0x00  group    non-zero only on the first entry of a run, meaning unproven
//! +0x04  reserved always zero in retail data
//! +0x08  hash     per-entry value; not an offset (candidate checksum)
//! +0x0C  name_off absolute offset of the NUL-free name bytes
//! +0x10  name_len name length in bytes
//! +0x14  data_off absolute offset of the blob
//! +0x18  data_len blob length in bytes
//! +0x1C  reserved zero
//! +0x20  reserved zero
//! +0x24  reserved zero
//! ```
//!
//! Names live in a pool at the end of the file, so a name offset is normally
//! larger than the data offsets. Data extents of distinct entries never
//! overlap, and sorting by `data_off` yields a gapless run from the end of the
//! padding to the end of the file.
//!
//! # What is *not* established
//!
//! - The meaning of `group` and `hash`;
//! - the meaning of the `u32` at `0x4C`;
//! - the encoding of the blob payloads (see [`AssetKind`] for the signatures
//!   that are recognised, which is not the same as decoding them).
//!
//! Parsing is therefore deliberately strict: [`Wad::parse`] rejects a file
//! whose entry table cannot be framed, and [`Wad::validate`] reports extent
//! anomalies instead of silently returning garbage.

#![forbid(unsafe_code)]

pub mod kcs;
pub mod kmf;
pub mod sprite;

/// Archive magic, `DWFB`.
pub const MAGIC: &[u8; 4] = b"DWFB";
/// Version seen in retail data.
pub const RETAIL_VERSION: u32 = 2;
/// Offset of the entry count.
pub const COUNT_OFFSET: usize = 0x48;
/// Offset of the first entry record.
pub const TABLE_START: usize = 0x50;
/// Size of one entry record.
pub const ENTRY_SIZE: usize = 0x28;

/// Why an archive could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WadError {
    /// Fewer bytes than the fixed header needs.
    TooShort,
    /// The file does not begin with `DWFB`.
    BadMagic,
    /// A version this crate has not seen.
    UnsupportedVersion(u32),
    /// The entry count would place the table outside the file.
    TableOutOfBounds {
        count: u32,
        needed: usize,
        len: usize,
    },
    /// `index` names bytes outside the file.
    NameOutOfBounds { index: usize },
    /// `index`'s name is not valid UTF-8.
    NameNotUtf8 { index: usize },
    /// `index` names blob bytes outside the file.
    DataOutOfBounds { index: usize },
}

impl core::fmt::Display for WadError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            WadError::TooShort => write!(f, "file is shorter than the WAD header"),
            WadError::BadMagic => write!(f, "missing DWFB magic"),
            WadError::UnsupportedVersion(v) => write!(f, "unsupported WAD version {v}"),
            WadError::TableOutOfBounds { count, needed, len } => write!(
                f,
                "entry table of {count} entries needs {needed} bytes, file has {len}"
            ),
            WadError::NameOutOfBounds { index } => write!(f, "entry {index} name is out of bounds"),
            WadError::NameNotUtf8 { index } => write!(f, "entry {index} name is not UTF-8"),
            WadError::DataOutOfBounds { index } => write!(f, "entry {index} data is out of bounds"),
        }
    }
}

impl std::error::Error for WadError {}

/// One entry record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// Field at `+0x00`. Non-zero only on the first entry of a run.
    pub group: u32,
    /// Field at `+0x08`. Per-entry value of unknown derivation.
    pub hash: u32,
    /// Absolute file offset of the name bytes.
    pub name_offset: u32,
    /// Name length in bytes.
    pub name_length: u32,
    /// Absolute file offset of the blob.
    pub data_offset: u32,
    /// Blob length in bytes.
    pub data_length: u32,
}

/// A structural problem found by [`Wad::validate`]. These are reported, not
/// repaired: a violation means the layout assumption may not hold for that
/// file, so callers should not trust extracted payloads blindly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Violation {
    /// Two blobs claim overlapping bytes.
    OverlappingData { first: usize, second: usize },
    /// A blob extends past the end of the file.
    DataPastEnd { index: usize },
    /// A name extends past the end of the file.
    NamePastEnd { index: usize },
    /// Entries sorted by offset are not gapless.
    DataGap { after: usize },
}

/// A parsed archive borrowing the file bytes.
#[derive(Debug, Clone)]
pub struct Wad<'a> {
    bytes: &'a [u8],
    version: u32,
    entry_count: u32,
    entries: Vec<Entry>,
}

impl<'a> Wad<'a> {
    /// True when `bytes` starts with the archive magic.
    pub fn is_wad(bytes: &[u8]) -> bool {
        bytes.len() >= 4 && &bytes[..4] == MAGIC
    }

    /// Frame and parse the entry table.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, WadError> {
        if bytes.len() < TABLE_START {
            return Err(WadError::TooShort);
        }
        if &bytes[..4] != MAGIC {
            return Err(WadError::BadMagic);
        }
        let version = read_u32(bytes, 4);
        if version != RETAIL_VERSION {
            return Err(WadError::UnsupportedVersion(version));
        }
        let entry_count = read_u32(bytes, COUNT_OFFSET);
        let count = entry_count as usize;
        let needed = TABLE_START
            .checked_add(count.saturating_mul(ENTRY_SIZE))
            .ok_or(WadError::TableOutOfBounds {
                count: entry_count,
                needed: usize::MAX,
                len: bytes.len(),
            })?;
        if needed > bytes.len() {
            return Err(WadError::TableOutOfBounds {
                count: entry_count,
                needed,
                len: bytes.len(),
            });
        }

        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let record = TABLE_START + i * ENTRY_SIZE;
            entries.push(Entry {
                group: read_u32(bytes, record),
                hash: read_u32(bytes, record + 0x08),
                name_offset: read_u32(bytes, record + 0x0C),
                name_length: read_u32(bytes, record + 0x10),
                data_offset: read_u32(bytes, record + 0x14),
                data_length: read_u32(bytes, record + 0x18),
            });
        }

        Ok(Wad {
            bytes,
            version,
            entry_count,
            entries,
        })
    }

    /// Archive version word.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// Entry count as declared by the header. Always equals `entries().len()`
    /// for a successfully parsed archive.
    pub fn entry_count(&self) -> u32 {
        self.entry_count
    }

    /// Entry records in table order (which is the game's own order, not
    /// alphabetical or offset order).
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The raw name bytes of `entry`, without a trailing NUL.
    pub fn name_bytes(&self, index: usize) -> Result<&'a [u8], WadError> {
        let e = self
            .entries
            .get(index)
            .ok_or(WadError::NameOutOfBounds { index })?;
        let start = e.name_offset as usize;
        let end = start
            .checked_add(e.name_length as usize)
            .ok_or(WadError::NameOutOfBounds { index })?;
        let slice = self
            .bytes
            .get(start..end)
            .ok_or(WadError::NameOutOfBounds { index })?;
        Ok(trim_nul(slice))
    }

    /// The name of entry `index` as text.
    pub fn name(&self, index: usize) -> Result<&'a str, WadError> {
        let raw = self.name_bytes(index)?;
        core::str::from_utf8(raw).map_err(|_| WadError::NameNotUtf8 { index })
    }

    /// The blob of entry `index`.
    pub fn data(&self, index: usize) -> Result<&'a [u8], WadError> {
        let e = self
            .entries
            .get(index)
            .ok_or(WadError::DataOutOfBounds { index })?;
        let start = e.data_offset as usize;
        let end = start
            .checked_add(e.data_length as usize)
            .ok_or(WadError::DataOutOfBounds { index })?;
        self.bytes
            .get(start..end)
            .ok_or(WadError::DataOutOfBounds { index })
    }

    /// Look an entry up by exact name.
    pub fn find(&self, name: &str) -> Option<usize> {
        (0..self.entries.len()).find(|&i| self.name(i).map(|n| n == name).unwrap_or(false))
    }

    /// Check the extent invariants that were observed in retail data.
    pub fn validate(&self) -> Vec<Violation> {
        let mut violations = Vec::new();
        let len = self.bytes.len() as u64;

        for (i, e) in self.entries.iter().enumerate() {
            let data_end = e.data_offset as u64 + e.data_length as u64;
            let name_end = e.name_offset as u64 + e.name_length as u64;
            if data_end > len {
                violations.push(Violation::DataPastEnd { index: i });
            }
            if name_end > len {
                violations.push(Violation::NamePastEnd { index: i });
            }
        }

        let mut order: Vec<usize> = (0..self.entries.len()).collect();
        order.sort_by_key(|&i| self.entries[i].data_offset);

        for (a, b) in order.iter().zip(order.iter().skip(1)) {
            let first = &self.entries[*a];
            let second = &self.entries[*b];
            let first_end = first.data_offset as u64 + first.data_length as u64;
            if first_end > second.data_offset as u64 {
                violations.push(Violation::OverlappingData {
                    first: *a,
                    second: *b,
                });
            } else if first_end != second.data_offset as u64 {
                violations.push(Violation::DataGap { after: *a });
            }
        }

        violations
    }
}

fn read_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn trim_nul(mut bytes: &[u8]) -> &[u8] {
    while let Some((&0, rest)) = bytes.split_last() {
        bytes = rest;
    }
    bytes
}

/// Signatures recognised in blob payloads.
///
/// This is classification only. No payload format is decoded yet, so a
/// `Mesh` blob is not thereby understood.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetKind {
    /// `\x89PNG\r\n\x1a\n`, a complete PNG file.
    Png,
    /// `PSFB`, the Bullfrog sprite-sheet container.
    SpriteSheet,
    /// A `.kmf` mesh. Identified by name: the 1,950 mesh payloads in
    /// `Meshes.WAD` do **not** share a common header, so magic alone cannot
    /// classify them.
    Mesh,
    /// A `.KCS` camera path, identified by name; see [`kcs`].
    CameraPath,
    /// Text, such as the camera-path notes in `Paths.WAD`.
    Text,
    /// Not recognised.
    Unknown,
}

impl AssetKind {
    /// Classify an entry from its name and payload. The name decides meshes;
    /// everything else is recognised by signature.
    pub fn of_entry(name: &str, data: &[u8]) -> AssetKind {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".kmf") {
            AssetKind::Mesh
        } else if lower.ends_with(".kcs") {
            AssetKind::CameraPath
        } else {
            AssetKind::of(data)
        }
    }

    /// Classify a blob by its leading bytes only. Mesh payloads have no
    /// reliable signature; use [`AssetKind::of_entry`] when a name is known.
    pub fn of(data: &[u8]) -> AssetKind {
        const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
        if data.starts_with(PNG) {
            AssetKind::Png
        } else if data.starts_with(b"PSFB") {
            AssetKind::SpriteSheet
        } else if !data.is_empty()
            && data.iter().take(512).all(|&b| {
                b == 0 || (0x20..0x7F).contains(&b) || b == b'\r' || b == b'\n' || b == b'\t'
            })
        {
            AssetKind::Text
        } else {
            AssetKind::Unknown
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let table_end = TABLE_START + entries.len() * ENTRY_SIZE + 8;
        let mut names = Vec::new();
        let mut name_offsets = Vec::new();
        let mut data_offsets = Vec::new();
        let mut cursor = table_end;

        for (_, blob) in entries {
            data_offsets.push(cursor);
            cursor += blob.len();
        }
        // Name pool after the data, as in retail files.
        let name_pool_start = cursor;
        for (name, _) in entries {
            name_offsets.push(name_pool_start + names.len());
            names.extend_from_slice(name.as_bytes());
        }
        cursor += names.len();

        let mut out = vec![0u8; cursor];
        out[..4].copy_from_slice(MAGIC);
        out[4..8].copy_from_slice(&RETAIL_VERSION.to_le_bytes());
        out[COUNT_OFFSET..COUNT_OFFSET + 4].copy_from_slice(&(entries.len() as u32).to_le_bytes());

        for (i, (name, blob)) in entries.iter().enumerate() {
            let record = TABLE_START + i * ENTRY_SIZE;
            out[record..record + 4].copy_from_slice(&(if i == 0 { 7u32 } else { 0 }).to_le_bytes());
            out[record + 0x08..record + 0x0C].copy_from_slice(&(i as u32 * 3).to_le_bytes());
            out[record + 0x0C..record + 0x10]
                .copy_from_slice(&(name_offsets[i] as u32).to_le_bytes());
            out[record + 0x10..record + 0x14].copy_from_slice(&(name.len() as u32).to_le_bytes());
            out[record + 0x14..record + 0x18]
                .copy_from_slice(&(data_offsets[i] as u32).to_le_bytes());
            out[record + 0x18..record + 0x1C].copy_from_slice(&(blob.len() as u32).to_le_bytes());
            out[data_offsets[i]..data_offsets[i] + blob.len()].copy_from_slice(blob);
        }
        out[name_pool_start..name_pool_start + names.len()].copy_from_slice(&names);
        out
    }

    #[test]
    fn parses_synthetic_archive() {
        let bytes = synthetic(&[
            ("MapRock.png", b"\x89PNG\r\n\x1a\nhello"),
            ("b.spr", b"PSFBxx"),
        ]);
        let wad = Wad::parse(&bytes).expect("parses");
        assert_eq!(wad.version(), 2);
        assert_eq!(wad.entry_count(), 2);
        assert_eq!(wad.name(0).unwrap(), "MapRock.png");
        assert_eq!(wad.name(1).unwrap(), "b.spr");
        assert_eq!(wad.data(1).unwrap(), b"PSFBxx");
        assert_eq!(wad.find("b.spr"), Some(1));
        assert!(wad.validate().is_empty());
    }

    #[test]
    fn rejects_foreign_files() {
        assert_eq!(Wad::parse(b"not a wad").unwrap_err(), WadError::TooShort);
        let mut bytes = vec![0u8; 0x100];
        bytes[..4].copy_from_slice(b"NOPE");
        assert_eq!(Wad::parse(&bytes).unwrap_err(), WadError::BadMagic);
    }

    #[test]
    fn rejects_table_past_end() {
        let mut bytes = vec![0u8; 0x100];
        bytes[..4].copy_from_slice(MAGIC);
        bytes[4..8].copy_from_slice(&RETAIL_VERSION.to_le_bytes());
        bytes[COUNT_OFFSET..COUNT_OFFSET + 4].copy_from_slice(&999u32.to_le_bytes());
        assert!(matches!(
            Wad::parse(&bytes),
            Err(WadError::TableOutOfBounds { .. })
        ));
    }

    #[test]
    fn classifies_payloads() {
        assert_eq!(AssetKind::of(b"\x89PNG\r\n\x1a\nrest"), AssetKind::Png);
        assert_eq!(AssetKind::of(b"PSFB\x14\x00"), AssetKind::SpriteSheet);
        assert_eq!(
            AssetKind::of(b"Camera Path Assignments\r\n"),
            AssetKind::Text
        );
        assert_eq!(AssetKind::of(&[0, 255, 13, 200]), AssetKind::Unknown);
        // Meshes are recognised by name because their headers differ.
        assert_eq!(
            AssetKind::of_entry("G_Mon-Torture.kmf", &[0x10, 0xFB, 0, 0]),
            AssetKind::Mesh
        );
        assert_eq!(
            AssetKind::of_entry("MapRock.png", b"\x89PNG\r\n\x1a\n"),
            AssetKind::Png
        );
    }
}
