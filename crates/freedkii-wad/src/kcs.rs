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
//! +0x30  1  scalar, meaning not established
//! +0x34  1  scalar, meaning not established
//! ```
//!
//! The nine basis floats are a rotation: over all 34,176 keyframes in the
//! retail archive every row is unit length and every pair is perpendicular,
//! with a worst deviation of 2.4e-7. The two trailing scalars vary per file
//! (for example 1.5 and 3600, or 12000 on a static shot) and nothing in the
//! shipped data explains them, so this reader keeps them as [`CameraFrame::trailing`]
//! rather than naming them.
//!
//! # What is *not* established
//!
//! How keyframes interpolate, what the two trailing scalars mean, and the
//! world scale of the positions. Parsing therefore exposes the frames and
//! does not attempt a camera flight.

/// Offset of the first keyframe.
pub const HEADER_SIZE: usize = 16;
/// Size of one keyframe in bytes.
pub const FRAME_SIZE: usize = 56;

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
    /// The two scalars after the rotation, meaning not established.
    pub trailing: [f32; 2],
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
                trailing: [values[12], values[13]],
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
        assert_eq!(path.frames()[0].trailing, [0.5, 3600.0]);
        assert_eq!(path.frames()[1].position, [-1.0, 0.0, 0.0]);
        assert!(path.frames()[0].basis_is_orthonormal(1e-6));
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
