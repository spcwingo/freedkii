//! Bullfrog `PSFB` sprite sheets.
//!
//! The container is a frame table followed by one run-length encoded indexed
//! bitmap per frame. The layout was recovered from the 24 sheets in
//! `Sprite.WAD` and agrees with the public 010 Editor template:
//!
//! ```text
//! 0x00  4  "PSFB"
//! 0x04  u32  frame count
//! 0x08  8 * count  { u16 width, u16 height, u32 absolute data offset }
//! ...   frame data
//! ```
//!
//! `DKII.exe`'s own loader (`0x5ac780`, probe `0x5ac6f0`) confirms that layout:
//! it reads the count at `+4`, then rewrites each 8-byte entry in place to a
//! pointer `buffer + offset` and a packed `height << 16 | width`. The offsets
//! are therefore from the start of the file, and the packed form is what the
//! draw path reads. The loader takes no palette argument and stores none.
//!
//! Frame data is a byte stream with three kinds of token:
//!
//! - `0x00`: end the current row;
//! - `0x01..=0x7F`: a literal run of that many palette indices, stored next;
//! - `0x80..=0xFF`: skip `256 - token` pixels.
//!
//! Pixels are palette indices. The retail game does not ship a PSFB palette;
//! callers supply one to [`SpriteFrame::rgba`]. The sprite sheets are legacy
//! UI art, while the creature/room icons actually used by DK2 are PNGs in
//! `EngineTextures.WAD`.

#![forbid(unsafe_code)]

/// Why a `PSFB` sheet could not be decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpriteError {
    /// The file is too short for the magic and frame count.
    TooShort,
    /// The magic is not `PSFB`.
    BadMagic,
    /// The frame table would run past the end of the file.
    TableOutOfBounds,
    /// A frame offset or its data lies outside the file.
    FrameOutOfBounds { frame: usize },
    /// Frame offsets are not in ascending order.
    FrameOrder { frame: usize },
    /// A frame has a zero dimension.
    EmptyFrame { frame: usize },
    /// The run-length stream does not exactly fill the frame.
    BadRunLength { frame: usize },
}

impl core::fmt::Display for SpriteError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            SpriteError::TooShort => write!(f, "file is shorter than the PSFB header"),
            SpriteError::BadMagic => write!(f, "missing PSFB magic"),
            SpriteError::TableOutOfBounds => write!(f, "PSFB frame table is out of bounds"),
            SpriteError::FrameOutOfBounds { frame } => {
                write!(f, "PSFB frame {frame} data is out of bounds")
            }
            SpriteError::FrameOrder { frame } => {
                write!(f, "PSFB frame {frame} starts before the previous frame")
            }
            SpriteError::EmptyFrame { frame } => write!(f, "PSFB frame {frame} is empty"),
            SpriteError::BadRunLength { frame } => {
                write!(
                    f,
                    "PSFB frame {frame} run-length data does not fill the frame"
                )
            }
        }
    }
}

impl std::error::Error for SpriteError {}

/// One decoded frame, still indexed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpriteFrame {
    width: u16,
    height: u16,
    pixels: Vec<u8>,
    written: Vec<bool>,
}

impl SpriteFrame {
    /// Frame width in pixels.
    pub fn width(&self) -> u16 {
        self.width
    }

    /// Frame height in pixels.
    pub fn height(&self) -> u16 {
        self.height
    }

    /// Palette index at `(x, y)`, or `None` for a transparent pixel.
    pub fn pixel(&self, x: u16, y: u16) -> Option<u8> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let index = y as usize * self.width as usize + x as usize;
        if self.written[index] {
            Some(self.pixels[index])
        } else {
            None
        }
    }

    /// Whole indexed pixel plane; transparent pixels retain index zero.
    pub fn indices(&self) -> &[u8] {
        &self.pixels
    }

    /// Transparency mask, one byte per pixel (`0` or `255`).
    pub fn alpha(&self) -> Vec<u8> {
        self.written
            .iter()
            .map(|&written| if written { 255 } else { 0 })
            .collect()
    }

    /// Convert to RGBA using a 256-entry palette.
    pub fn rgba(&self, palette: &[[u8; 4]; 256]) -> Vec<[u8; 4]> {
        self.pixels
            .iter()
            .zip(&self.written)
            .map(|(&index, &written)| {
                if written {
                    palette[index as usize]
                } else {
                    [0, 0, 0, 0]
                }
            })
            .collect()
    }

    /// A solid silhouette of this frame in `tint`. Useful when the original
    /// palette is unavailable: the shape is the shipped sprite, the colour is
    /// the caller's.
    pub fn silhouette(&self, tint: [u8; 4]) -> Vec<[u8; 4]> {
        self.written
            .iter()
            .map(|&written| if written { tint } else { [0, 0, 0, 0] })
            .collect()
    }
}

/// A decoded sprite sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpriteSheet {
    frames: Vec<SpriteFrame>,
}

impl SpriteSheet {
    /// Parse a complete `PSFB` payload.
    pub fn parse(bytes: &[u8]) -> Result<SpriteSheet, SpriteError> {
        if bytes.len() < 8 {
            return Err(SpriteError::TooShort);
        }
        if &bytes[..4] != b"PSFB" {
            return Err(SpriteError::BadMagic);
        }
        let count = read_u32(bytes, 4) as usize;
        let table_end = 8usize
            .checked_add(count.saturating_mul(8))
            .ok_or(SpriteError::TableOutOfBounds)?;
        if table_end > bytes.len() {
            return Err(SpriteError::TableOutOfBounds);
        }

        let mut headers = Vec::with_capacity(count);
        for frame in 0..count {
            let at = 8 + frame * 8;
            let width = u16::from_le_bytes([bytes[at], bytes[at + 1]]);
            let height = u16::from_le_bytes([bytes[at + 2], bytes[at + 3]]);
            let offset = read_u32(bytes, at + 4) as usize;
            if width == 0 || height == 0 {
                return Err(SpriteError::EmptyFrame { frame });
            }
            headers.push((width, height, offset));
        }

        let mut frames = Vec::with_capacity(count);
        for (frame, &(width, height, offset)) in headers.iter().enumerate() {
            if offset < table_end || offset > bytes.len() {
                return Err(SpriteError::FrameOutOfBounds { frame });
            }
            let end = match headers.get(frame + 1) {
                Some((_, _, next)) => {
                    if *next < offset {
                        return Err(SpriteError::FrameOrder { frame: frame + 1 });
                    }
                    *next
                }
                None => bytes.len(),
            };
            if end > bytes.len() {
                return Err(SpriteError::FrameOutOfBounds { frame });
            }
            let pixels = decode_frame(&bytes[offset..end], width, height, frame)?;
            frames.push(SpriteFrame {
                width,
                height,
                pixels: pixels.0,
                written: pixels.1,
            });
        }

        Ok(SpriteSheet { frames })
    }

    /// Decoded frames.
    pub fn frames(&self) -> &[SpriteFrame] {
        &self.frames
    }

    /// Frame count.
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    /// True when the sheet has no frames.
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }
}

fn decode_frame(
    data: &[u8],
    width: u16,
    height: u16,
    frame: usize,
) -> Result<(Vec<u8>, Vec<bool>), SpriteError> {
    let mut pixels = vec![0u8; width as usize * height as usize];
    let mut written = vec![false; width as usize * height as usize];
    let mut x = 0usize;
    let mut y = 0usize;
    let mut literal = 0usize;
    let mut cursor = 0usize;

    while y < height as usize {
        let Some(&token) = data.get(cursor) else {
            return Err(SpriteError::BadRunLength { frame });
        };
        cursor += 1;

        if literal > 0 {
            if x >= width as usize {
                return Err(SpriteError::BadRunLength { frame });
            }
            let index = y * width as usize + x;
            pixels[index] = token;
            written[index] = true;
            x += 1;
            literal -= 1;
        } else if token < 0x80 {
            literal = token as usize;
            if literal == 0 {
                x = 0;
                y += 1;
            }
        } else {
            x = x
                .checked_add(256 - token as usize)
                .ok_or(SpriteError::BadRunLength { frame })?;
            if x > width as usize {
                return Err(SpriteError::BadRunLength { frame });
            }
        }
    }

    if literal != 0 || x > width as usize || cursor > data.len() {
        return Err(SpriteError::BadRunLength { frame });
    }
    Ok((pixels, written))
}

fn read_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// The Windows halftone palette used by OpenKeeper for these legacy sheets.
/// It is an approximation: the retail game never ships the sheet palette, so
/// there is no authoritative colour table to recover.
pub const HALFTONE_PALETTE: [[u8; 4]; 256] = build_halftone();

const fn build_halftone() -> [[u8; 4]; 256] {
    let mut palette = [[0u8, 0, 0, 255]; 256];
    const SYSTEM: [[u8; 3]; 10] = [
        [0, 0, 0],
        [128, 0, 0],
        [0, 128, 0],
        [128, 128, 0],
        [0, 0, 128],
        [128, 0, 128],
        [0, 128, 128],
        [192, 192, 192],
        [127, 127, 127],
        [166, 202, 240],
    ];
    let mut i = 0;
    while i < SYSTEM.len() {
        palette[i] = [SYSTEM[i][0], SYSTEM[i][1], SYSTEM[i][2], 255];
        i += 1;
    }
    // The first 20 entries are the system colours and a short grey ramp. The
    // remaining canonical halftone cube is generated below; entry values are
    // the ordinary Windows 6x6x6 web-safe cube.
    const GREY: [[u8; 3]; 10] = [
        [4, 4, 4],
        [8, 8, 8],
        [12, 12, 12],
        [17, 17, 17],
        [22, 22, 22],
        [28, 28, 28],
        [34, 34, 34],
        [41, 41, 41],
        [85, 85, 85],
        [77, 77, 77],
    ];
    while i < 20 {
        palette[i] = [GREY[i - 10][0], GREY[i - 10][1], GREY[i - 10][2], 255];
        i += 1;
    }
    let steps = [0u8, 51, 102, 153, 204, 255];
    let mut r = 0;
    while r < 6 {
        let mut g = 0;
        while g < 6 {
            let mut b = 0;
            while b < 6 {
                palette[i] = [steps[r], steps[g], steps[b], 255];
                i += 1;
                b += 1;
            }
            g += 1;
        }
        r += 1;
    }
    while i < 256 {
        palette[i] = [i as u8, i as u8, i as u8, 255];
        i += 1;
    }
    palette
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_runs_and_rows() {
        let data = [0x02, 1, 2, 0x00, 0x02, 3, 4, 0x00];
        let (pixels, written) = decode_frame(&data, 2, 2, 0).unwrap();
        assert_eq!(pixels, vec![1, 2, 3, 4]);
        assert!(written.iter().all(|&value| value));
    }

    #[test]
    fn skips_transparent_pixels() {
        let data = [0xFE, 0x02, 7, 8, 0x00, 0xFE, 0x02, 9, 10, 0x00];
        let (pixels, written) = decode_frame(&data, 4, 2, 0).unwrap();
        assert_eq!(pixels[..4], [0, 0, 7, 8]);
        assert_eq!(written[..4], [false, false, true, true]);
        assert_eq!(pixels[4..], [0, 0, 9, 10]);
    }

    #[test]
    fn rejects_truncated_frame() {
        let data = [0x04, 1];
        assert_eq!(
            decode_frame(&data, 2, 2, 0),
            Err(SpriteError::BadRunLength { frame: 0 })
        );
    }

    #[test]
    fn parses_synthetic_sheet() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"PSFB");
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&[0x02, 1, 2, 0x00, 0x02, 3, 4, 0x00]);
        let sheet = SpriteSheet::parse(&bytes).unwrap();
        assert_eq!(sheet.len(), 1);
        assert_eq!(sheet.frames()[0].pixel(1, 1), Some(4));
    }

    #[test]
    fn palette_has_distinct_entries() {
        assert_eq!(HALFTONE_PALETTE[1], [128, 0, 0, 255]);
        assert_ne!(HALFTONE_PALETTE[20], HALFTONE_PALETTE[21]);
    }
}
