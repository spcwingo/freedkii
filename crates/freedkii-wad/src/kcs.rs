//! Reader for the `.KCS` camera paths in `Paths.WAD`.
//!
//! # Provenance of the format
//!
//! `Paths.WAD` ships 79 `.KCS` entries next to its own `Engine Path Info.txt`,
//! which names them: level entrance cameras (`EnginePath201` is level 1),
//! creature intros (`EnginePath50`..`66`), the heart explosion (`150`),
//! end-of-level cuts (`100`, `101`), generic rotations (`230`..`232`) and the
//! 3D front-end table (`250`..`274`). Every entry in a retail install has the
//! same layout:
//!
//! ```text
//! offset  size  field
//! 0x00    4     keyframe count, little-endian u32
//! 0x04    12    reserved, zero in every retail entry
//! 0x10    56 * count  keyframes
//! ```
//!
//! A keyframe is fourteen little-endian `f32`:
//!
//! ```text
//! +0x00  3  position (x, y, z)
//! +0x0C  3  first basis row
//! +0x18  3  second basis row
//! +0x24  3  third basis row
//! +0x30  1  field of view in radians
//! +0x34  1  distance-like scalar
//! ```
//!
//! The nine basis floats are a rotation: over all 34,176 keyframes in the
//! retail archive every row is unit length and every pair is perpendicular,
//! with a worst deviation of 2.4e-7. `DKII.exe`'s loader (`0x445ce0`) copies
//! that basis transposed and with the y/z signs flipped, so the file stores it
//! in a different frame from the engine's camera matrix.
//!
//! # Playback
//!
//! `0x444efd` advances the camera's keyframe counter by `elapsed_ms * 0.03`
//! and keeps the remainder in `+0xeca`; the path therefore runs at
//! [`KEYFRAMES_PER_SECOND`]. `0x58e401` samples the frame at the counter and
//! the one after it: positions are mixed linearly (`0x41ad40`), rotations are
//! slerped, and the field of view is mixed linearly. `0x446620` snaps the
//! camera to the last keyframe when the path ends and resets the counter to
//! zero (`0x446827`); what happens next depends on the controller's state.
//!
//! Path start (`0x4432f0`) initialises the fraction to [`START_FRACTION`] and
//! puts the counter on [`start_frame`]: keyframe zero for most paths, but
//! seven for the creature-intro paths 50..99. Switching the controller to the
//! path state records the previous state at `+0xed2` (`0x4436d5`), and the end
//! routine restores it, so a path returns to what was playing before rather
//! than restarting. The `once` argument's bit 5 is only read by the busy query
//! `0x443ae0`, not by the end routine.
//!
//! The position is in tiles but relative to the script action point: the path
//! start (`0x4432f0`) stores that point's two coordinates as `+0xeb2` and
//! `+0xeb6`, adds them to each sampled position, and `0x446620` converts the
//! result to 12.12 fixed point with `4096` units per tile. It also mirrors z
//! around 1 (`1 - z`) and swaps y into the engine's z slot, so the file's
//! y is the ground plane and its (negative) z is height.
//!
//! The field of view feeds `viewport_width / (2 * tan(fov / 2))`. The second
//! scalar is multiplied by 500, truncated and clamped to 8 in the front end
//! (`0x44670f`), where it is stored as a 12.12 distance; the in-game player
//! interpolates it too, but no shipped value changes what that distance does,
//! so [`CameraFrame::distance`] keeps the raw number.
//!
//! # What is *not* established
//!
//! Why the second scalar never rises above its clamp. Looping is *not* a
//! missing piece: the `once` flag only reaches the busy query, and the end
//! routine restores the state that was playing before the path started. The
//! reader therefore exposes sampling only.

/// Offset of the first keyframe.
pub const HEADER_SIZE: usize = 16;
/// Size of one keyframe in bytes.
pub const FRAME_SIZE: usize = 56;
/// Keyframes the retail player consumes per second (`0.03` per millisecond).
pub const KEYFRAMES_PER_SECOND: f32 = 30.0;
/// Playback starts this far into the first keyframe: `+0xeca` is initialised
/// to `0.5` at path start (`0x4433f2`).
pub const START_FRACTION: f32 = 0.5;
/// Keyframe paths with ids 50..99 begin on; the shipped creature intros are
/// `EnginePath50`..`66`. The start routine (`0x4433d6`) compares the path id
/// with `0x32` and `0x64` and stores `7` in the counter inside that range.
pub const CREATURE_INTRO_START: usize = 7;

/// Keyframe a path begins on: `7` for ids `50..99` (the creature intros among
/// them), zero for every other path, exactly as the start routine chooses.
pub fn start_frame(path_id: u8) -> usize {
    if (50..100).contains(&path_id) {
        CREATURE_INTRO_START
    } else {
        0
    }
}

/// Why a camera path could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KcsError {
    /// Fewer bytes than the fixed header needs.
    TooShort,
    /// The declared keyframe count does not match the payload length.
    LengthMismatch {
        /// Keyframes declared in the header.
        frames: u32,
        /// Payload length the count requires.
        expected: usize,
        /// Payload length actually present.
        actual: usize,
    },
}

impl std::fmt::Display for KcsError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KcsError::TooShort => write!(out, "camera path is shorter than its 16-byte header"),
            KcsError::LengthMismatch {
                frames,
                expected,
                actual,
            } => write!(
                out,
                "{frames} keyframes need {expected} bytes, but the entry has {actual}"
            ),
        }
    }
}

impl std::error::Error for KcsError {}

/// One camera keyframe.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraFrame {
    /// Camera position in the path's own units.
    pub position: [f32; 3],
    /// The three rows of the camera's rotation matrix.
    pub basis: [[f32; 3]; 3],
    /// Horizontal field of view in radians.
    pub fov_radians: f32,
    /// Distance-like scalar after the field of view. The front end clamps it
    /// to 8 tiles; its in-game effect is not established.
    pub distance: f32,
}

impl CameraFrame {
    /// Whether the basis rows are unit length and mutually perpendicular
    /// within `tolerance`. Handedness is not checked.
    pub fn basis_is_orthonormal(&self, tolerance: f32) -> bool {
        let unit = |row: &[f32; 3]| {
            let length = (row[0] * row[0] + row[1] * row[1] + row[2] * row[2]).sqrt();
            (length - 1.0).abs() <= tolerance
        };
        let perpendicular = |a: &[f32; 3], b: &[f32; 3]| {
            (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]).abs() <= tolerance
        };
        self.basis.iter().all(unit)
            && perpendicular(&self.basis[0], &self.basis[1])
            && perpendicular(&self.basis[0], &self.basis[2])
            && perpendicular(&self.basis[1], &self.basis[2])
    }
}

/// A decoded `.KCS` camera path.
#[derive(Debug, Clone, PartialEq)]
pub struct CameraPath {
    frames: Vec<CameraFrame>,
}

impl CameraPath {
    /// Parse one `.KCS` payload.
    pub fn parse(bytes: &[u8]) -> Result<CameraPath, KcsError> {
        if bytes.len() < HEADER_SIZE {
            return Err(KcsError::TooShort);
        }
        let count = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        let expected = HEADER_SIZE
            .checked_add((count as usize).saturating_mul(FRAME_SIZE))
            .ok_or(KcsError::LengthMismatch {
                frames: count,
                expected: usize::MAX,
                actual: bytes.len(),
            })?;
        if bytes.len() != expected {
            return Err(KcsError::LengthMismatch {
                frames: count,
                expected,
                actual: bytes.len(),
            });
        }
        let mut frames = Vec::with_capacity(count as usize);
        for chunk in bytes[HEADER_SIZE..].chunks_exact(FRAME_SIZE) {
            let mut values = [0.0f32; 14];
            for (slot, word) in values.iter_mut().zip(chunk.chunks_exact(4)) {
                *slot = f32::from_le_bytes([word[0], word[1], word[2], word[3]]);
            }
            frames.push(CameraFrame {
                position: [values[0], values[1], values[2]],
                basis: [
                    [values[3], values[4], values[5]],
                    [values[6], values[7], values[8]],
                    [values[9], values[10], values[11]],
                ],
                fov_radians: values[12],
                distance: values[13],
            });
        }
        Ok(CameraPath { frames })
    }

    /// The keyframes in file order.
    pub fn frames(&self) -> &[CameraFrame] {
        &self.frames
    }

    /// The number of keyframes.
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    /// Playback length in seconds at the retail [`KEYFRAMES_PER_SECOND`].
    pub fn duration_seconds(&self) -> f32 {
        self.duration_seconds_from(0)
    }

    /// Playback length in seconds when starting at keyframe `start`, which
    /// is what an intro path that skips its first frames actually runs for.
    pub fn duration_seconds_from(&self, start: usize) -> f32 {
        self.frames.len().saturating_sub(start) as f32 / KEYFRAMES_PER_SECOND
    }

    /// Linearly mix the positions of keyframes `frame` and `frame + 1`, as the
    /// retail player does. `fraction` is clamped to `0.0..1.0`; at or past the
    /// last keyframe the last position is returned unchanged.
    pub fn sample_position(&self, frame: usize, fraction: f32) -> Option<[f32; 3]> {
        let first = self.frames.get(frame)?;
        let fraction = fraction.clamp(0.0, 1.0);
        let Some(next) = self.frames.get(frame + 1) else {
            return Some(first.position);
        };
        let mut out = [0.0f32; 3];
        for axis in 0..3 {
            out[axis] = first.position[axis]
                + (next.position[axis] - first.position[axis]) * fraction;
        }
        Some(out)
    }

    /// Whether the path holds no keyframes.
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic(frames: &[([f32; 3], [[f32; 3]; 3], [f32; 2])]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(frames.len() as u32).to_le_bytes());
        out.extend_from_slice(&[0u8; 12]);
        for (position, basis, trailing) in frames {
            for value in position
                .iter()
                .chain(basis.iter().flatten())
                .chain(trailing.iter())
            {
                out.extend_from_slice(&value.to_le_bytes());
            }
        }
        out
    }

    const IDENTITY: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

    #[test]
    fn a_path_round_trips_its_frames() {
        let bytes = synthetic(&[
            ([1.5, -2.0, 3.25], IDENTITY, [0.5, 3600.0]),
            ([-1.0, 0.0, 0.0], IDENTITY, [0.25, 1200.0]),
        ]);
        let path = CameraPath::parse(&bytes).unwrap();
        assert_eq!(path.len(), 2);
        assert_eq!(path.frames()[0].position, [1.5, -2.0, 3.25]);
        assert_eq!(path.frames()[0].fov_radians, 0.5);
        assert_eq!(path.frames()[0].distance, 3600.0);
        assert_eq!(path.frames()[1].position, [-1.0, 0.0, 0.0]);
        assert!(path.frames()[0].basis_is_orthonormal(1e-6));
    }

    #[test]
    fn positions_mix_between_neighbouring_keyframes() {
        let bytes = synthetic(&[
            ([0.0, 10.0, -4.0], IDENTITY, [0.0, 0.0]),
            ([30.0, -10.0, 0.0], IDENTITY, [0.0, 0.0]),
        ]);
        let path = CameraPath::parse(&bytes).unwrap();
        assert_eq!(path.duration_seconds(), 2.0 / 30.0);
        assert_eq!(path.sample_position(0, 0.0), Some([0.0, 10.0, -4.0]));
        assert_eq!(path.sample_position(0, 0.5), Some([15.0, 0.0, -2.0]));
        assert_eq!(path.sample_position(1, 0.5), Some([30.0, -10.0, 0.0]));
        assert_eq!(path.sample_position(9, 0.5), None);
    }

    #[test]
    fn intro_paths_start_seven_frames_in() {
        assert_eq!(start_frame(0), 0);
        assert_eq!(start_frame(49), 0);
        assert_eq!(start_frame(50), CREATURE_INTRO_START);
        assert_eq!(start_frame(66), CREATURE_INTRO_START);
        assert_eq!(start_frame(99), CREATURE_INTRO_START);
        assert_eq!(start_frame(100), 0);
        assert_eq!(start_frame(201), 0);

        let bytes = synthetic(&[
            ([0.0; 3], IDENTITY, [0.0; 2]),
            ([0.0; 3], IDENTITY, [0.0; 2]),
        ]);
        let path = CameraPath::parse(&bytes).unwrap();
        assert_eq!(path.duration_seconds(), 2.0 / 30.0);
        assert_eq!(path.duration_seconds_from(1), 1.0 / 30.0);
        assert_eq!(path.duration_seconds_from(9), 0.0);
    }

    #[test]
    fn short_and_misframed_paths_are_refused() {
        assert_eq!(CameraPath::parse(&[0u8; 8]), Err(KcsError::TooShort));

        let mut bytes = synthetic(&[([0.0; 3], IDENTITY, [0.0; 2])]);
        bytes.push(0);
        assert!(matches!(
            CameraPath::parse(&bytes),
            Err(KcsError::LengthMismatch { .. })
        ));

        let mut bytes = synthetic(&[([0.0; 3], IDENTITY, [0.0; 2])]);
        bytes.truncate(bytes.len() - 4);
        assert!(matches!(
            CameraPath::parse(&bytes),
            Err(KcsError::LengthMismatch { frames: 1, .. })
        ));
    }
}
