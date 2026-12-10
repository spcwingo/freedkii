//! The game's own `.bf4` bitmap fonts.
//!
//! `Data/Text/Default/FONT_*.bf4` hold the typefaces the original draws with.
//! The layout is a small header followed by one record per glyph:
//!
//! ```text
//! header: "F4FB", u8 max width, u8 max height, u16 glyph count, u32 offsets[]
//! glyph:  u16 character, 6 unused bytes, u32 data size, u8 flags,
//!         3 unused bytes, u16 width, u16 height, i8 offset x, i8 offset y,
//!         i16 advance, then `data size` bytes of 4-bit coverage
//! ```
//!
//! The coverage runs continuously, two pixels a byte, high nibble first. A
//! zero-width record carries no picture: it is the font's own space.

use crate::Canvas;

/// One glyph's picture and placement.
#[derive(Clone, Debug)]
pub struct Glyph {
    /// Picture width in pixels.
    pub width: u16,
    /// Picture height in pixels.
    pub height: u16,
    /// Where the picture starts relative to the pen.
    pub offset_x: i8,
    /// Where the picture starts relative to the line's top.
    pub offset_y: i8,
    /// How far the pen moves after the glyph.
    pub advance: i16,
    /// One coverage byte per pixel, 0…255.
    pub alpha: Vec<u8>,
}

/// A decoded `.bf4` font.
#[derive(Clone, Debug)]
pub struct Bf4 {
    /// The tallest line the font is built for.
    pub line_height: i32,
    glyphs: Vec<Option<Glyph>>,
}

impl Bf4 {
    /// Decode one shipped font file.
    pub fn parse(bytes: &[u8]) -> Result<Bf4, String> {
        if bytes.len() < 8 || &bytes[0..4] != b"F4FB" {
            return Err("not a BF4 font".to_string());
        }
        let max_height = bytes[5] as i32;
        let count = u16::from_le_bytes([bytes[6], bytes[7]]) as usize;
        let table_end = 8 + count * 4;
        if count == 0 || bytes.len() < table_end {
            return Err("short BF4 offset table".to_string());
        }
        let mut glyphs: Vec<Option<Glyph>> = vec![None; 256];
        for index in 0..count {
            let offset = read_u32(bytes, 8 + index * 4) as usize;
            let Some(glyph) = read_glyph(bytes, offset) else {
                continue;
            };
            let Some(code) = read_u16(bytes, offset) else {
                continue;
            };
            let slot = code as usize & 0xff;
            // A font may carry more than one record for a character; the
            // later record is the one the original resolves to.
            glyphs[slot] = Some(glyph);
        }
        Ok(Bf4 {
            line_height: max_height.max(1),
            glyphs,
        })
    }

    /// Build a face out of 1-bit rows, scaled by an integer factor.
    ///
    /// Each entry is `(code, rows)`, one byte a row, with the most
    /// significant of `width` bits as the leftmost pixel.  The face is the
    /// port's own: it needs no shipped file, so a build with no install still
    /// draws every label.  The advance is one pixel wider than the glyph.
    pub fn from_pixel_rows(
        width: u8,
        height: u8,
        scale: u8,
        rows: &[(u8, [u8; 8])],
    ) -> Bf4 {
        let scale = scale.max(1) as usize;
        let glyph_width = width as usize * scale;
        let glyph_height = height as usize * scale;
        let advance = (width as usize + 1) * scale;
        let mut glyphs: Vec<Option<Glyph>> = vec![None; 256];
        for (code, bits) in rows {
            let mut alpha = vec![0u8; glyph_width * glyph_height];
            for row in 0..height as usize {
                let value = bits[row];
                for column in 0..width as usize {
                    if value & (1 << (width as usize - 1 - column)) == 0 {
                        continue;
                    }
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let px = column * scale + dx;
                            let py = row * scale + dy;
                            alpha[py * glyph_width + px] = 255;
                        }
                    }
                }
            }
            glyphs[*code as usize] = Some(Glyph {
                width: glyph_width as u16,
                height: glyph_height as u16,
                offset_x: 0,
                offset_y: 0,
                advance: advance as i16,
                alpha,
            });
        }
        Bf4 {
            line_height: glyph_height as i32,
            glyphs,
        }
    }

    /// This font with `top`'s glyphs laid over it.
    ///
    /// The port's own face covers printable ASCII, so the shipped font only
    /// supplies anything outside that range (an accent a level name carries,
    /// say) instead of being required for the whole interface.
    pub fn overlaid_with(&self, top: &Bf4) -> Bf4 {
        let mut glyphs = self.glyphs.clone();
        for (index, glyph) in top.glyphs.iter().enumerate() {
            if glyph.is_some() {
                glyphs[index] = glyph.clone();
            }
        }
        Bf4 {
            line_height: top.line_height,
            glyphs,
        }
    }

    /// The record for one character, falling back to its other case and then
    /// to a question mark like the original's own fallback.
    pub fn glyph(&self, character: char) -> Option<&Glyph> {
        let code = character as u32;
        if code < 256 {
            if let Some(glyph) = self.glyphs[code as usize].as_ref() {
                return Some(glyph);
            }
        }
        let upper = character.to_ascii_uppercase();
        if upper != character && (upper as u32) < 256 {
            if let Some(glyph) = self.glyphs[upper as usize].as_ref() {
                return Some(glyph);
            }
        }
        let lower = character.to_ascii_lowercase();
        if lower != character && (lower as u32) < 256 {
            if let Some(glyph) = self.glyphs[lower as usize].as_ref() {
                return Some(glyph);
            }
        }
        self.glyphs[b'?' as usize].as_ref()
    }

    /// How wide a line is at `scale`.
    pub fn measure(&self, text: &str, scale: i32) -> i32 {
        let scale = scale.max(1);
        text.chars()
            .map(|character| match self.glyph(character) {
                Some(glyph) => glyph.advance.max(0) as i32 * scale,
                None => self.line_height / 2 * scale,
            })
            .sum()
    }

    /// Draw a line from its top-left corner.
    pub fn draw(
        &self,
        canvas: &mut Canvas,
        x: i32,
        y: i32,
        text: &str,
        scale: i32,
        colour: [u8; 4],
    ) {
        let scale = scale.max(1);
        let mut pen = x;
        for character in text.chars() {
            let Some(glyph) = self.glyph(character) else {
                pen += self.line_height / 2 * scale;
                continue;
            };
            let left = pen + glyph.offset_x as i32 * scale;
            let top = y + glyph.offset_y as i32 * scale;
            for row in 0..glyph.height as i32 {
                for column in 0..glyph.width as i32 {
                    let alpha = glyph.alpha[(row * glyph.width as i32 + column) as usize];
                    if alpha == 0 {
                        continue;
                    }
                    let px = left + column * scale;
                    let py = top + row * scale;
                    for dy in 0..scale {
                        for dx in 0..scale {
                            canvas.blend(px + dx, py + dy, colour, alpha);
                        }
                    }
                }
            }
            pen += glyph.advance as i32 * scale;
        }
    }

    /// Draw a line centred on `centre_x`.
    pub fn draw_centred(
        &self,
        canvas: &mut Canvas,
        centre_x: i32,
        y: i32,
        text: &str,
        scale: i32,
        colour: [u8; 4],
    ) {
        let x = centre_x - self.measure(text, scale) / 2;
        self.draw(canvas, x, y, text, scale, colour);
    }
}

fn read_u16(bytes: &[u8], at: usize) -> Option<u16> {
    let pair = bytes.get(at..at + 2)?;
    Some(u16::from_le_bytes([pair[0], pair[1]]))
}

fn read_u32(bytes: &[u8], at: usize) -> u32 {
    let Some(four) = bytes.get(at..at + 4) else {
        return 0;
    };
    u32::from_le_bytes([four[0], four[1], four[2], four[3]])
}

fn read_glyph(bytes: &[u8], offset: usize) -> Option<Glyph> {
    let data_size = read_u32(bytes, offset + 8) as usize;
    let flag = *bytes.get(offset + 12)?;
    let width = read_u16(bytes, offset + 16)?;
    let height = read_u16(bytes, offset + 18)?;
    let offset_x = *bytes.get(offset + 20)? as i8;
    let offset_y = *bytes.get(offset + 21)? as i8;
    let advance = *bytes.get(offset + 22)? as i16 | ((*bytes.get(offset + 23)? as i16) << 8);
    let data = bytes.get(offset + 24..offset + 24 + data_size)?;
    let pixels = width as usize * height as usize;
    // The record's flag says how the 4-bit coverage is stored: plain rows,
    // run-length rows, or one bit a pixel.
    let levels = match flag {
        1 => decode_rle4(data, pixels),
        2 => decode_one_bit(data, pixels),
        _ => decode_plain(data, pixels),
    };
    // Index 0 is the transparent entry; the rest are a grey ramp.
    let alpha = levels
        .into_iter()
        .map(|level| if level == 0 { 0 } else { level * 17 })
        .collect();
    Some(Glyph {
        width,
        height,
        offset_x,
        offset_y,
        advance,
        alpha,
    })
}

fn nibble(data: &[u8], index: usize) -> u8 {
    let byte = data.get(index / 2).copied().unwrap_or(0);
    if index % 2 == 0 {
        byte >> 4
    } else {
        byte & 0x0f
    }
}

/// Four bits a pixel, two pixels a byte, no row padding.
fn decode_plain(data: &[u8], pixels: usize) -> Vec<u8> {
    (0..pixels).map(|index| nibble(data, index)).collect()
}

/// Run-length rows: `0 n v` repeats `v` for `n` pixels, `0 0` ends.
fn decode_rle4(data: &[u8], pixels: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixels);
    let total = data.len() * 2;
    let mut at = 0;
    while at < total {
        let value = nibble(data, at);
        at += 1;
        if value == 0 {
            let count = nibble(data, at);
            at += 1;
            if count == 0 {
                break;
            }
            let repeated = nibble(data, at);
            at += 1;
            for _ in 0..count {
                out.push(repeated);
            }
        } else {
            out.push(value);
        }
        if out.len() >= pixels {
            break;
        }
    }
    out.resize(pixels, 0);
    out
}

/// One bit a pixel, most significant bit first; set bits are full coverage.
fn decode_one_bit(data: &[u8], pixels: usize) -> Vec<u8> {
    (0..pixels)
        .map(|index| {
            let byte = data.get(index / 8).copied().unwrap_or(0);
            if byte & (0x80 >> (index % 8)) != 0 {
                15
            } else {
                0
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{decode_one_bit, decode_rle4};

    /// `0 3 f` repeats full coverage three times, then `0 0` ends.
    #[test]
    fn runs_repeat_and_end() {
        let levels = decode_rle4(&[0x03, 0xf0, 0x00], 5);
        assert_eq!(levels, vec![15, 15, 15, 0, 0]);
    }

    /// A literal nibble is one pixel; the end marker pads the rest.
    #[test]
    fn literals_and_padding() {
        let levels = decode_rle4(&[0x9a, 0x00], 4);
        assert_eq!(levels, vec![9, 10, 0, 0]);
    }

    /// One-bit rows run from the most significant bit and reach full coverage.
    #[test]
    fn one_bit_rows() {
        let levels = decode_one_bit(&[0b1010_0000, 0b0100_0000], 10);
        assert_eq!(levels, vec![15, 0, 15, 0, 0, 0, 0, 0, 0, 15]);
    }
}
