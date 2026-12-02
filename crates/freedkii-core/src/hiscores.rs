//! `Data/Settings/HiScores.dat`: the table of ten scores the original keeps
//! when a realm is won.
//!
//! The shipped file is exactly ten fixed records of 76 bytes, ordered from the
//! highest score to the lowest, and it pins the layout:
//!
//! ```text
//! +00  score    u32, little endian
//! +04  name     UTF-16LE, 31 characters, NUL terminated
//! +42  level    UTF-16LE, 5 characters, NUL terminated
//! +4c  the next record
//! ```
//!
//! The level field is the map's own name without its `level` prefix, in lower
//! case. The retail file holds `20`, `19`, `18`, `17`, `14`, `11c`, `8`, `6a`
//! and `2`, which name `Level20`, `level19`, `level18`, `Level17`, `Level14`,
//! `level11C`, `level8`, `Level6a` and `level2` in `Data/editor/maps` — so the
//! original records the lettered maps as `11c` and `6a`, not as `11` and `6`.
//!
//! Unused slots are zero, which is why the shipped table reads as ten rows
//! rather than a row count followed by rows.

/// Rows the original keeps.
pub const SLOTS: usize = 10;
/// Bytes one row occupies.
pub const RECORD: usize = 76;
const NAME_CHARS: usize = 31;
const LEVEL_CHARS: usize = 5;
const NAME_BYTES: usize = NAME_CHARS * 2;
const LEVEL_OFFSET: usize = 4 + NAME_BYTES;

/// One row of the high-score table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HighScore {
    /// Points the realm was worth.
    pub score: u32,
    /// The Keeper's name.
    pub name: String,
    /// Map code, as the original writes it: `20`, `11c`, `6a`.
    pub level: String,
}

/// Read the rows of a `HiScores.dat`.
///
/// A file shorter than one record yields no rows; a trailing partial record is
/// ignored rather than guessed at.
pub fn parse(bytes: &[u8]) -> Vec<HighScore> {
    bytes
        .chunks_exact(RECORD)
        .map(|record| HighScore {
            score: u32::from_le_bytes([record[0], record[1], record[2], record[3]]),
            name: utf16_at(record, 4, NAME_CHARS),
            level: utf16_at(record, LEVEL_OFFSET, LEVEL_CHARS),
        })
        .collect()
}

/// Write the table back.
///
/// Rows past the tenth are dropped and the remainder is padded with empty
/// records, so the result is always a full table of [`SLOTS`] records.
pub fn encode(rows: &[HighScore]) -> Vec<u8> {
    let mut out = vec![0u8; SLOTS * RECORD];
    for (index, row) in rows.iter().take(SLOTS).enumerate() {
        let base = index * RECORD;
        out[base..base + 4].copy_from_slice(&row.score.to_le_bytes());
        put_utf16(
            &mut out[base + 4..base + 4 + NAME_BYTES],
            &row.name,
            NAME_CHARS,
        );
        put_utf16(
            &mut out[base + LEVEL_OFFSET..base + RECORD],
            &row.level,
            LEVEL_CHARS,
        );
    }
    out
}

/// Offer a won realm's score to the table.
///
/// A row enters when it beats the lowest kept score, or when the table is not
/// full. Equal scores keep the older row first, which is the order the shipped
/// table is written in. Returns the row's place, counting from zero, or `None`
/// when the table was not beaten.
pub fn offer(rows: &mut Vec<HighScore>, row: HighScore) -> Option<usize> {
    // Before the first strictly lower score, so an equal score keeps the older
    // row ahead of the new one.
    let place = rows
        .iter()
        .position(|kept| kept.score < row.score)
        .unwrap_or(rows.len());
    if place >= SLOTS {
        return None;
    }
    rows.insert(place, row);
    rows.truncate(SLOTS);
    Some(place)
}

/// The level code a map file name is written as. Callers pass a file name such
/// as `level11C`; the `level` prefix and any `Map` suffix are removed and the
/// rest is lower-cased.
pub fn level_code(map_name: &str) -> String {
    let name = map_name.to_ascii_lowercase();
    let name = name.strip_suffix("map").unwrap_or(&name);
    let name = name.strip_prefix("level").unwrap_or(name);
    name.to_string()
}

fn utf16_at(record: &[u8], offset: usize, chars: usize) -> String {
    let end = offset + chars * 2;
    let units: Vec<u16> = record[offset..end.min(record.len())]
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .take_while(|unit| *unit != 0)
        .collect();
    String::from_utf16(&units).unwrap_or_default()
}

fn put_utf16(field: &mut [u8], text: &str, chars: usize) {
    field.fill(0);
    for (slot, unit) in field
        .chunks_exact_mut(2)
        .zip(text.encode_utf16().take(chars))
    {
        slot.copy_from_slice(&unit.to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(score: u32, name: &str, level: &str) -> HighScore {
        HighScore {
            score,
            name: name.to_string(),
            level: level.to_string(),
        }
    }

    #[test]
    fn a_row_is_a_score_a_name_and_a_map_code() {
        let rows = vec![row(1_000_000, "Alex Peters", "20")];
        let bytes = encode(&rows);
        assert_eq!(bytes.len(), SLOTS * RECORD);
        assert_eq!(&bytes[0..4], &1_000_000u32.to_le_bytes());
        // The name is UTF-16 from +04 and the code from +42.
        assert_eq!(&bytes[4..10], &[b'A', 0, b'l', 0, b'e', 0]);
        assert_eq!(&bytes[0x42..0x46], &[b'2', 0, b'0', 0]);
        assert_eq!(parse(&bytes)[0], rows[0]);
    }

    #[test]
    fn a_short_name_leaves_the_rest_zeroed() {
        let bytes = encode(&[row(1, "Player", "11c")]);
        assert_eq!(&bytes[0x42..0x48], &[b'1', 0, b'1', 0, b'c', 0]);
        assert!(bytes[0x48..RECORD].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn long_fields_are_truncated_to_their_slot() {
        let long_name = "A".repeat(40);
        let bytes = encode(&[row(7, &long_name, "11223344")]);
        let table = parse(&bytes);
        assert_eq!(table[0].name.chars().count(), NAME_CHARS);
        assert_eq!(table[0].level, "11223");
    }

    #[test]
    fn unused_slots_read_back_as_empty_rows() {
        let bytes = encode(&[row(5, "Player", "1")]);
        let table = parse(&bytes);
        assert_eq!(table.len(), SLOTS);
        assert_eq!(table[1], row(0, "", ""));
        assert_eq!(table[SLOTS - 1], row(0, "", ""));
    }

    #[test]
    fn a_score_enters_the_table_and_pushes_the_lowest_out() {
        let mut rows: Vec<HighScore> = (0..SLOTS as u32)
            .map(|index| row((SLOTS as u32 - index) * 10, "Dev", "1"))
            .collect();
        assert_eq!(offer(&mut rows, row(45, "Player", "3")), Some(6));
        assert_eq!(rows.len(), SLOTS);
        assert_eq!(rows[6], row(45, "Player", "3"));
        assert_eq!(rows.last().unwrap().score, 20);
        assert_eq!(offer(&mut rows, row(15, "Player", "4")), None);
        assert_eq!(rows.len(), SLOTS);
    }

    #[test]
    fn a_tie_keeps_the_older_row_first() {
        let mut rows = vec![row(50, "Dev", "1")];
        assert_eq!(offer(&mut rows, row(50, "Player", "2")), Some(1));
        assert_eq!(rows[0].name, "Dev");
        assert_eq!(rows[1].name, "Player");
    }

    #[test]
    fn a_map_name_becomes_the_code_the_original_writes() {
        assert_eq!(level_code("Level20"), "20");
        assert_eq!(level_code("level11C"), "11c");
        assert_eq!(level_code("Level6a"), "6a");
        assert_eq!(level_code("Level2Map"), "2");
        assert_eq!(level_code("Secret1"), "secret1");
    }
}
