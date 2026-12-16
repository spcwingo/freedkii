//! The 80-entry creature action table at `0x6cf088`.
//!
//! The installer `0x48ce30` writes 29-byte rows for action ids 0..79
//! (`0x00..0x4f`), ending at `0x6cf998`. Each row holds a handler code
//! address at `+0x00` (zero when empty, with sentinel `-1` at `+0x0c`),
//! `ThisOffset` 0 at `+0x04`, the action id copy at `+0x10`, flag at
//! `+0x14`, type dword at `+0x15`, sound word at `+0x19`, duration byte at
//! `+0x1b`, and byte 1 at `+0x1c`. All ten fields were audited for every row
//! in the installer: `+0x04` is 0, `+0x08` is 0, `+0x0c` is `-1` exactly when
//! the handler is zero, and `+0x1c` is 1. Only the fields that vary are
//! stored in [`ActionDescriptor`].
//!
//! Thirty rows name a handler slot: twenty-nine substantive handlers and
//! id 3's `0x6172d0`, which is a bare `xor eax,eax; ret` in `.text`.
//! The table is metadata only in the port; see
//! `docs/reversing-dkii-exe.md`, "Recovered: the 80-entry creature action
//! table", for the callers and handler behaviour.

/// Number of rows in the original table.
pub const COUNT: usize = 80;
/// Address of row 0 in the shipped executable.
pub const BASE_ADDRESS: u32 = 0x6cf088;
/// Bytes per row.
pub const STRIDE: usize = 0x1d;

/// One row of the creature action table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionDescriptor {
    /// Action id, matching the row index.
    pub id: u8,
    /// Handler code address, or `None` when the row has no handler.
    pub handler: Option<u32>,
    /// Flag byte at `+0x14`.
    pub flag: u8,
    /// Type dword at `+0x15`; shipped rows carry 0 or 3.
    pub action_type: u32,
    /// Sound word at `+0x19`.
    pub sound: u16,
    /// Duration byte at `+0x1b`.
    pub duration: u8,
}

/// Resolve an action descriptor by id.
///
/// Returns `None` for ids outside `0..80`.
pub const fn descriptor(id: u8) -> Option<&'static ActionDescriptor> {
    if id as usize >= COUNT {
        return None;
    }
    let row = &ACTIONS[id as usize];
    if row.id == id {
        Some(row)
    } else {
        None
    }
}

/// The 80 rows installed by `0x48ce30`, in id order.
pub const ACTIONS: [ActionDescriptor; COUNT] = [
    ActionDescriptor { id:  0, handler: None,            flag:  0, action_type: 3, sound:   0, duration: 1 },
    ActionDescriptor { id:  1, handler: Some(0x0048eb10), flag:  5, action_type: 3, sound: 820, duration: 0 },
    ActionDescriptor { id:  2, handler: Some(0x0048eec0), flag:  5, action_type: 3, sound: 265, duration: 0 },
    ActionDescriptor { id:  3, handler: Some(0x006172d0), flag:  5, action_type: 3, sound:   0, duration: 0 },
    ActionDescriptor { id:  4, handler: Some(0x0048f1b0), flag: 13, action_type: 3, sound:   0, duration: 0 },
    ActionDescriptor { id:  5, handler: Some(0x0048f360), flag: 13, action_type: 3, sound: 229, duration: 0 },
    ActionDescriptor { id:  6, handler: Some(0x0048f4e0), flag: 13, action_type: 0, sound: 229, duration: 0 },
    ActionDescriptor { id:  7, handler: Some(0x0048f650), flag: 12, action_type: 3, sound:   0, duration: 0 },
    ActionDescriptor { id:  8, handler: Some(0x0048f7b0), flag: 12, action_type: 3, sound: 268, duration: 0 },
    ActionDescriptor { id:  9, handler: Some(0x00490890), flag:  5, action_type: 3, sound: 265, duration: 0 },
    ActionDescriptor { id: 10, handler: Some(0x0048f8e0), flag: 13, action_type: 3, sound:   0, duration: 0 },
    ActionDescriptor { id: 11, handler: Some(0x0048fae0), flag:  5, action_type: 3, sound: 215, duration: 0 },
    ActionDescriptor { id: 12, handler: Some(0x0048fe10), flag: 13, action_type: 3, sound:   0, duration: 0 },
    ActionDescriptor { id: 13, handler: Some(0x0048ff30), flag:  5, action_type: 0, sound:   0, duration: 0 },
    ActionDescriptor { id: 14, handler: Some(0x0048ffa0), flag:  6, action_type: 0, sound: 216, duration: 0 },
    ActionDescriptor { id: 15, handler: Some(0x004901c0), flag:  6, action_type: 0, sound: 216, duration: 0 },
    ActionDescriptor { id: 16, handler: Some(0x00490550), flag:  6, action_type: 3, sound: 216, duration: 0 },
    ActionDescriptor { id: 17, handler: Some(0x00490b10), flag:  5, action_type: 3, sound: 215, duration: 0 },
    ActionDescriptor { id: 18, handler: Some(0x004915b0), flag: 11, action_type: 0, sound:   0, duration: 0 },
    ActionDescriptor { id: 19, handler: None,            flag:  4, action_type: 3, sound: 197, duration: 0 },
    ActionDescriptor { id: 20, handler: None,            flag: 21, action_type: 0, sound: 219, duration: 8 },
    ActionDescriptor { id: 21, handler: None,            flag:  4, action_type: 0, sound: 219, duration: 0 },
    ActionDescriptor { id: 22, handler: None,            flag: 24, action_type: 0, sound:   0, duration: 0 },
    ActionDescriptor { id: 23, handler: None,            flag: 24, action_type: 0, sound: 230, duration: 0 },
    ActionDescriptor { id: 24, handler: None,            flag: 12, action_type: 0, sound: 206, duration: 0 },
    ActionDescriptor { id: 25, handler: None,            flag:  9, action_type: 0, sound: 222, duration: 4 },
    ActionDescriptor { id: 26, handler: None,            flag: 13, action_type: 0, sound: 205, duration: 0 },
    ActionDescriptor { id: 27, handler: None,            flag: 23, action_type: 0, sound: 212, duration: 0 },
    ActionDescriptor { id: 28, handler: None,            flag: 23, action_type: 0, sound: 224, duration: 0 },
    ActionDescriptor { id: 29, handler: None,            flag: 14, action_type: 0, sound: 209, duration: 0 },
    ActionDescriptor { id: 30, handler: Some(0x00490980), flag:  5, action_type: 3, sound: 211, duration: 0 },
    ActionDescriptor { id: 31, handler: Some(0x00490550), flag:  6, action_type: 3, sound: 211, duration: 0 },
    ActionDescriptor { id: 32, handler: Some(0x00490a00), flag: 22, action_type: 3, sound: 210, duration: 0 },
    ActionDescriptor { id: 33, handler: None,            flag:  8, action_type: 0, sound: 202, duration: 8 },
    ActionDescriptor { id: 34, handler: None,            flag:  9, action_type: 0, sound: 204, duration: 8 },
    ActionDescriptor { id: 35, handler: None,            flag:  8, action_type: 0, sound: 202, duration: 0 },
    ActionDescriptor { id: 36, handler: Some(0x00490e80), flag: 17, action_type: 0, sound:   0, duration: 0 },
    ActionDescriptor { id: 37, handler: Some(0x00490e80), flag: 25, action_type: 0, sound:   0, duration: 0 },
    ActionDescriptor { id: 38, handler: Some(0x00490e80), flag: 26, action_type: 0, sound:   0, duration: 0 },
    ActionDescriptor { id: 39, handler: None,            flag: 19, action_type: 0, sound: 225, duration: 0 },
    ActionDescriptor { id: 40, handler: Some(0x00491370), flag:  5, action_type: 0, sound: 215, duration: 0 },
    ActionDescriptor { id: 41, handler: None,            flag:  9, action_type: 0, sound: 208, duration: 0 },
    ActionDescriptor { id: 42, handler: None,            flag: 16, action_type: 0, sound: 208, duration: 48 },
    ActionDescriptor { id: 43, handler: None,            flag: 20, action_type: 3, sound:   0, duration: 0 },
    ActionDescriptor { id: 44, handler: None,            flag: 31, action_type: 3, sound:   0, duration: 0 },
    ActionDescriptor { id: 45, handler: Some(0x0048ff50), flag: 25, action_type: 3, sound: 230, duration: 0 },
    ActionDescriptor { id: 46, handler: None,            flag: 35, action_type: 0, sound: 230, duration: 0 },
    ActionDescriptor { id: 47, handler: None,            flag: 23, action_type: 0, sound: 230, duration: 0 },
    ActionDescriptor { id: 48, handler: None,            flag: 26, action_type: 0, sound: 230, duration: 0 },
    ActionDescriptor { id: 49, handler: None,            flag: 30, action_type: 0, sound:   0, duration: 0 },
    ActionDescriptor { id: 50, handler: Some(0x004913b0), flag: 23, action_type: 0, sound: 212, duration: 0 },
    ActionDescriptor { id: 51, handler: None,            flag: 14, action_type: 0, sound: 209, duration: 0 },
    ActionDescriptor { id: 52, handler: Some(0x004913f0), flag: 24, action_type: 0, sound:   0, duration: 0 },
    ActionDescriptor { id: 53, handler: None,            flag: 27, action_type: 3, sound:   0, duration: 0 },
    ActionDescriptor { id: 54, handler: None,            flag: 32, action_type: 0, sound:   0, duration: 0 },
    ActionDescriptor { id: 55, handler: None,            flag: 35, action_type: 0, sound:   0, duration: 0 },
    ActionDescriptor { id: 56, handler: None,            flag: 37, action_type: 0, sound:   0, duration: 0 },
    ActionDescriptor { id: 57, handler: None,            flag: 28, action_type: 0, sound:   0, duration: 0 },
    ActionDescriptor { id: 58, handler: None,            flag:  9, action_type: 0, sound: 301, duration: 0 },
    ActionDescriptor { id: 59, handler: None,            flag:  3, action_type: 0, sound:   0, duration: 0 },
    ActionDescriptor { id: 60, handler: Some(0x004916f0), flag: 32, action_type: 3, sound:   0, duration: 0 },
    ActionDescriptor { id: 61, handler: Some(0x00491750), flag: 32, action_type: 3, sound:   0, duration: 0 },
    ActionDescriptor { id: 62, handler: None,            flag:  7, action_type: 3, sound:   0, duration: 0 },
    ActionDescriptor { id: 63, handler: None,            flag: 32, action_type: 3, sound: 207, duration: 0 },
    ActionDescriptor { id: 64, handler: None,            flag: 24, action_type: 3, sound:   0, duration: 0 },
    ActionDescriptor { id: 65, handler: None,            flag: 14, action_type: 0, sound: 209, duration: 0 },
    ActionDescriptor { id: 66, handler: None,            flag:  8, action_type: 0, sound: 202, duration: 0 },
    ActionDescriptor { id: 67, handler: None,            flag:  9, action_type: 0, sound: 222, duration: 0 },
    ActionDescriptor { id: 68, handler: None,            flag: 20, action_type: 0, sound:   0, duration: 0 },
    ActionDescriptor { id: 69, handler: None,            flag:  8, action_type: 0, sound: 202, duration: 0 },
    ActionDescriptor { id: 70, handler: None,            flag: 20, action_type: 0, sound:   0, duration: 0 },
    ActionDescriptor { id: 71, handler: None,            flag: 20, action_type: 3, sound:   0, duration: 0 },
    ActionDescriptor { id: 72, handler: None,            flag: 31, action_type: 3, sound:   0, duration: 0 },
    ActionDescriptor { id: 73, handler: None,            flag:  5, action_type: 3, sound:   0, duration: 0 },
    ActionDescriptor { id: 74, handler: None,            flag:  9, action_type: 3, sound:   0, duration: 0 },
    ActionDescriptor { id: 75, handler: None,            flag:  8, action_type: 3, sound:   0, duration: 0 },
    ActionDescriptor { id: 76, handler: None,            flag: 28, action_type: 3, sound:   0, duration: 0 },
    ActionDescriptor { id: 77, handler: None,            flag: 37, action_type: 3, sound:   0, duration: 0 },
    ActionDescriptor { id: 78, handler: None,            flag: 19, action_type: 3, sound:   0, duration: 0 },
    ActionDescriptor { id: 79, handler: None,            flag: 29, action_type: 3, sound:   0, duration: 0 },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_cover_every_id_in_order() {
        assert_eq!(ACTIONS.len(), COUNT);
        assert_eq!(BASE_ADDRESS + COUNT as u32 * STRIDE as u32, 0x6cf998);
        for (index, row) in ACTIONS.iter().enumerate() {
            assert_eq!(usize::from(row.id), index);
            assert_eq!(descriptor(row.id), Some(row));
        }
        assert_eq!(descriptor(COUNT as u8), None);
    }

    #[test]
    fn handler_slots_match_the_installer() {
        let handlers: Vec<u8> = ACTIONS
            .iter()
            .filter(|row| row.handler.is_some())
            .map(|row| row.id)
            .collect();
        assert_eq!(
            handlers,
            vec![
                1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 30, 31,
                32, 36, 37, 38, 40, 45, 50, 52, 60, 61,
            ]
        );
        assert_eq!(handlers.len(), 30);
        for row in &ACTIONS {
            if let Some(handler) = row.handler {
                assert!(
                    (0x401000..0x644400).contains(&handler),
                    "id {} handler {handler:#x} is outside .text",
                    row.id
                );
            }
        }
    }

    #[test]
    fn types_durations_and_sounds_match_the_shipped_fields() {
        assert_eq!(ACTIONS.iter().filter(|row| row.action_type == 3).count(), 36);
        assert_eq!(ACTIONS.iter().filter(|row| row.action_type == 0).count(), 44);
        let timed: Vec<(u8, u8)> = ACTIONS
            .iter()
            .filter(|row| row.duration != 0)
            .map(|row| (row.id, row.duration))
            .collect();
        assert_eq!(timed, vec![(0, 1), (20, 8), (25, 4), (33, 8), (34, 8), (42, 48)]);
        for (id, duration) in &timed {
            assert!(ACTIONS[usize::from(*id)].handler.is_none());
            assert_eq!(ACTIONS[usize::from(*id)].duration, *duration);
        }
        assert_eq!(ACTIONS[14].sound, 216);
        assert_eq!(ACTIONS[15].sound, 216);
        assert_eq!(ACTIONS[31].handler, Some(0x00490550));
        assert_eq!(ACTIONS[9].handler, Some(0x00490890));
        assert_eq!(ACTIONS[3].handler, Some(0x006172d0));
    }
}
