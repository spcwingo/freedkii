//! Reader for Dungeon Keeper II's `.kwd` rule tables.
//!
//! The shipped game keeps its rules in eleven fixed-stride tables under
//! `Data/editor`: terrain, rooms, traps, doors, keeper spells, creature spells,
//! creatures, objects, effect elements, shots and effects. The layout below was
//! recovered from the shipped files and cross-checked on every table:
//!
//! ```text
//! 0x00  u32  table id / flags          (varies per table)
//! 0x04  u32  4                         (constant in every shipped table)
//! 0x08  u32  file size                 (equals the file's byte length)
//! 0x0C  u32  header word + 1
//! 0x10  u32  info block size, 28
//! 0x14  u32  record count
//! 0x18  u32  1
//! 0x1C  28   info block (timestamps and saved editor state)
//! 0x38       record 0
//!            record 1
//!            ...
//! ```
//!
//! `(len - 56) % count == 0` holds for every table, so the record stride is
//! `(len - 56) / count`. Each record starts with a NUL-terminated name.
//!
//! The object tables are memory images of the editor's C++ structures, so
//! pointer fields inside a record contain stale values. Those fields are
//! meaningless in the file and are never interpreted here.
//!
//! **Scope.** This reader exposes structure: table sizes, strides, record
//! boundaries and names. The field offsets *inside* a record are recovered only
//! where a table's own strings make them unambiguous; the two door mesh stems
//! below are read this way, and no creature or room statistic is claimed from
//! these tables.

#![forbid(unsafe_code)]

/// Bytes before the first record.
pub const HEADER_SIZE: usize = 56;
/// Length of the info block that follows the fixed header fields.
pub const INFO_SIZE: usize = 28;
/// Longest name accepted from a record, in bytes.
pub const MAX_NAME: usize = 64;
/// Offset of the opening mesh stem inside a `Doors.kwd` record.
///
/// Every shipped row names its model here and at [`DOOR_CLOSE_MESH`]: Wooden
/// `DoorA-Open`/`DoorA-Close`, Steel `DoorD-*`, Braced `DoorB-*`, Magic
/// `DoorC-*`, Secret `DoorF-*` and Hero Portcullis `heroport_open`/
/// `heroport_close`. Both barricade rows carry empty strings, because they are
/// fences with no swinging model.
pub const DOOR_OPEN_MESH: usize = 0x170;
/// Offset of the closing mesh stem inside a `Doors.kwd` record.
pub const DOOR_CLOSE_MESH: usize = 0x1C4;

/// A rule table backed by the file's bytes.
#[derive(Clone, Copy, Debug)]
pub struct Table<'a> {
    bytes: &'a [u8],
    count: u32,
    stride: u32,
    id: u32,
}

/// Why a `.kwd` file could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KwdError {
    /// The file is too small to hold a header.
    TooShort,
    /// The size stored at `0x08` does not match the file length.
    LengthMismatch {
        /// Value stored in the header.
        declared: u32,
        /// Actual byte length.
        actual: usize,
    },
    /// The record count is zero.
    NoRecords,
    /// `(len - 56)` is not a multiple of the record count.
    UnevenRecords {
        /// Byte length of the record area.
        payload: usize,
        /// Declared record count.
        count: u32,
    },
    /// Index outside the table.
    OutOfRange {
        /// Requested index.
        index: usize,
        /// Record count.
        count: u32,
    },
    /// A record does not begin with a NUL-terminated name.
    BadName {
        /// Record index.
        index: usize,
    },
}

impl<'a> Table<'a> {
    /// Parse the header and compute the record stride.
    pub fn parse(bytes: &'a [u8]) -> Result<Table<'a>, KwdError> {
        if bytes.len() < HEADER_SIZE {
            return Err(KwdError::TooShort);
        }
        let declared = u32_at(bytes, 0x08);
        if declared as usize != bytes.len() {
            return Err(KwdError::LengthMismatch {
                declared,
                actual: bytes.len(),
            });
        }
        let count = u32_at(bytes, 0x14);
        if count == 0 || count > 1_000_000 {
            return Err(KwdError::NoRecords);
        }
        let payload = bytes.len() - HEADER_SIZE;
        if payload % count as usize != 0 {
            return Err(KwdError::UnevenRecords { payload, count });
        }
        let stride = (payload / count as usize) as u32;
        Ok(Table {
            bytes,
            count,
            stride,
            id: u32_at(bytes, 0x00),
        })
    }

    /// Table id / flags word stored at `0x00`.
    pub fn id(&self) -> u32 {
        self.id
    }

    /// Number of records.
    pub fn count(&self) -> u32 {
        self.count
    }

    /// Bytes per record.
    pub fn stride(&self) -> u32 {
        self.stride
    }

    /// The 28-byte info block.
    pub fn info(&self) -> &'a [u8] {
        &self.bytes[HEADER_SIZE - INFO_SIZE..HEADER_SIZE]
    }

    /// One record, unparsed.
    pub fn record(&self, index: usize) -> Result<&'a [u8], KwdError> {
        if index >= self.count as usize {
            return Err(KwdError::OutOfRange {
                index,
                count: self.count,
            });
        }
        let start = HEADER_SIZE + index * self.stride as usize;
        Ok(&self.bytes[start..start + self.stride as usize])
    }

    /// The name at the start of a record.
    pub fn name(&self, index: usize) -> Result<&'a str, KwdError> {
        let record = self.record(index)?;
        let end = record
            .iter()
            .take(MAX_NAME)
            .position(|byte| *byte == 0)
            .ok_or(KwdError::BadName { index })?;
        core::str::from_utf8(&record[..end]).map_err(|_| KwdError::BadName { index })
    }

    /// A NUL-terminated string at `offset` inside a record.
    pub fn string_field(&self, index: usize, offset: usize) -> Option<&'a str> {
        let record = self.record(index).ok()?;
        if offset >= record.len() {
            return None;
        }
        let tail = &record[offset..];
        let end = tail.iter().position(|byte| *byte == 0)?;
        core::str::from_utf8(&tail[..end]).ok()
    }

    /// The opening and closing mesh stems a `Doors.kwd` row names.
    ///
    /// `None` for the two barricade rows, whose model fields are empty: the
    /// game draws those as fences rather than as a swinging gate.
    pub fn door_meshes(&self, index: usize) -> Option<(&'a str, &'a str)> {
        let open = self.string_field(index, DOOR_OPEN_MESH)?;
        let close = self.string_field(index, DOOR_CLOSE_MESH)?;
        (!open.is_empty() && !close.is_empty()).then_some((open, close))
    }

    /// A byte at `offset` inside a record, if it fits.
    pub fn u8_field(&self, index: usize, offset: usize) -> Option<u8> {
        self.record(index).ok()?.get(offset).copied()
    }

    /// A little-endian `u16` at `offset` inside a record, if it fits.
    pub fn u16_field(&self, index: usize, offset: usize) -> Option<u16> {
        let record = self.record(index).ok()?;
        let bytes = record.get(offset..offset + 2)?;
        Some(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    /// A little-endian `u32` at `offset` inside a record, if it fits.
    pub fn u32_field(&self, index: usize, offset: usize) -> Option<u32> {
        let record = self.record(index).ok()?;
        if offset + 4 > record.len() {
            return None;
        }
        Some(u32_at(record, offset))
    }

    /// Every name in table order, stopping at the first malformed record.
    pub fn names(&self) -> Vec<&'a str> {
        (0..self.count as usize)
            .map_while(|index| self.name(index).ok())
            .collect()
    }

    /// Validate every record's name.
    pub fn validate(&self) -> Vec<KwdError> {
        (0..self.count as usize)
            .filter_map(|index| self.name(index).err())
            .collect()
    }
}

/// The tables shipped in `Data/editor`.
///
/// The game does not open them by name: the loader class around `0x5370a0`
/// scans the directory for `*.kwd` (string `0x6aa81c`), so every fixed-stride
/// table in the folder is a rule table. Eleven ship, including
/// `EffectElements.kwd`, whose 572 records of 182 bytes carry the spawned
/// effect kinds (`Cloud`, `Player Alpha 1`, ...) that `Effects.kwd` composes.
pub const TABLES: [(&str, &str); 11] = [
    ("Creatures.kwd", "creatures"),
    ("CreatureSpells.kwd", "creature spells"),
    ("Doors.kwd", "doors"),
    ("KeeperSpells.kwd", "keeper spells"),
    ("Rooms.kwd", "rooms"),
    ("Shots.kwd", "shots"),
    ("Traps.kwd", "traps"),
    ("Objects.kwd", "objects"),
    ("Terrain.kwd", "terrain"),
    ("EffectElements.kwd", "effect elements"),
    ("Effects.kwd", "effects"),
];

/// `GlobalVariables.kwd` is not a fixed-stride table; it is excluded from
/// [`TABLES`] and must be rejected rather than mis-parsed.
pub const NON_TABLE: &str = "GlobalVariables.kwd";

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

    fn synthetic(count: u32, stride: usize) -> Vec<u8> {
        let size = HEADER_SIZE + count as usize * stride;
        let mut bytes = vec![0u8; size];
        bytes[0..4].copy_from_slice(&7u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&4u32.to_le_bytes());
        bytes[8..12].copy_from_slice(&(size as u32).to_le_bytes());
        bytes[0x10..0x14].copy_from_slice(&(INFO_SIZE as u32).to_le_bytes());
        bytes[0x14..0x18].copy_from_slice(&count.to_le_bytes());
        bytes[0x18..0x1C].copy_from_slice(&1u32.to_le_bytes());
        for index in 0..count as usize {
            let start = HEADER_SIZE + index * stride;
            let name = format!("row{index}");
            bytes[start..start + name.len()].copy_from_slice(name.as_bytes());
        }
        bytes
    }

    #[test]
    fn parses_a_table() {
        let bytes = synthetic(4, 32);
        let table = Table::parse(&bytes).unwrap();
        assert_eq!(table.count(), 4);
        assert_eq!(table.stride(), 32);
        assert_eq!(table.id(), 7);
        assert_eq!(table.name(0).unwrap(), "row0");
        assert_eq!(table.name(3).unwrap(), "row3");
        assert_eq!(table.names(), vec!["row0", "row1", "row2", "row3"]);
        assert!(table.validate().is_empty());
    }

    #[test]
    fn rejects_truncated_files() {
        assert_eq!(Table::parse(&[0u8; 8]).unwrap_err(), KwdError::TooShort);
    }

    #[test]
    fn rejects_a_wrong_length_field() {
        let mut bytes = synthetic(2, 32);
        bytes[8] = 0xFF;
        assert!(matches!(
            Table::parse(&bytes).unwrap_err(),
            KwdError::LengthMismatch { .. }
        ));
    }

    #[test]
    fn rejects_uneven_record_areas() {
        let mut bytes = synthetic(2, 32);
        bytes.push(0);
        let length = bytes.len() as u32;
        bytes[8..12].copy_from_slice(&length.to_le_bytes());
        assert!(matches!(
            Table::parse(&bytes).unwrap_err(),
            KwdError::UnevenRecords { .. }
        ));
    }

    #[test]
    fn rejects_zero_records() {
        let mut bytes = synthetic(1, 32);
        bytes[0x14..0x18].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(Table::parse(&bytes).unwrap_err(), KwdError::NoRecords);
    }

    #[test]
    fn reports_out_of_range_records() {
        let bytes = synthetic(2, 16);
        let table = Table::parse(&bytes).unwrap();
        assert!(matches!(
            table.record(2).unwrap_err(),
            KwdError::OutOfRange { index: 2, count: 2 }
        ));
    }
}
