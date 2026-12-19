//! Minimal GIF87a/GIF89a decoder for the static screens stored in `KE.RSC`.
//!
//! Only the first image is decoded (all original screens are single-frame).
//! The palette bytes are returned raw, exactly as stored in the GIF, so the
//! caller can apply the original game's VGA DAC expansion.

use crate::rsc::{AssetError, KeResult};

pub struct GifImage {
    pub width: usize,
    pub height: usize,
    /// Palette indices, row-major, `width * height` bytes.
    pub indices: Vec<u8>,
    /// Raw (unexpanded) GIF palette padded to 768 bytes.
    pub palette: Vec<u8>,
}

fn read_subblocks(data: &[u8], pos: &mut usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    while *pos < data.len() {
        let size = data[*pos] as usize;
        *pos += 1;
        if size == 0 {
            return Ok(out);
        }
        if *pos + size > data.len() {
            return Err("truncated GIF sub-block".to_string());
        }
        out.extend_from_slice(&data[*pos..*pos + size]);
        *pos += size;
    }
    Err("unterminated GIF sub-block stream".to_string())
}

struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, bit_pos: 0 }
    }

    fn read(&mut self, bits: usize) -> Option<usize> {
        if bits == 0 {
            return Some(0);
        }
        let total_bits = self.data.len() * 8;
        if self.bit_pos + bits > total_bits {
            return None;
        }
        let mut value = 0usize;
        for i in 0..bits {
            let byte = self.data[(self.bit_pos + i) / 8];
            let bit = (byte >> ((self.bit_pos + i) % 8)) & 1;
            value |= (bit as usize) << i;
        }
        self.bit_pos += bits;
        Some(value)
    }
}

fn lzw_decode(data: &[u8], min_code_size: usize, expected_len: usize, fill: u8) -> Result<Vec<u8>, String> {
    if !(2..=8).contains(&min_code_size) {
        return Err(format!("unsupported GIF LZW minimum code size {min_code_size}"));
    }
    let clear = 1usize << min_code_size;
    let end = clear + 1;
    let mut code_size = min_code_size + 1;
    let mut next_code = clear + 2;

    let make_dict = |clear: usize| -> Vec<Vec<u8>> {
        // Slots clear and clear+1 are reserved for the Clear and End codes so
        // dictionary indices line up with GIF code values.
        let mut dict: Vec<Vec<u8>> = Vec::with_capacity(4096);
        for i in 0..clear {
            dict.push(vec![i as u8]);
        }
        dict.push(Vec::new()); // Clear code slot
        dict.push(Vec::new()); // End code slot
        dict
    };
    let mut dict = make_dict(clear);

    let mut reader = BitReader::new(data);
    let mut out: Vec<u8> = Vec::with_capacity(expected_len);
    let mut prev: Option<Vec<u8>> = None;

    loop {
        let code = match reader.read(code_size) {
            Some(c) => c,
            None => break,
        };
        if code == clear {
            dict = make_dict(clear);
            code_size = min_code_size + 1;
            next_code = clear + 2;
            prev = None;
            continue;
        }
        if code == end {
            break;
        }

        let entry = if code < dict.len() {
            dict[code].clone()
        } else if code == next_code {
            let p = prev.as_ref().ok_or_else(|| "GIF LZW: missing previous entry".to_string())?;
            if p.is_empty() {
                return Err("GIF LZW: empty previous entry".to_string());
            }
            let mut e = p.clone();
            e.push(p[0]);
            e
        } else {
            return Err(format!("GIF LZW: invalid code {code} (next {next_code})"));
        };

        if out.len() < expected_len {
            let take = (expected_len - out.len()).min(entry.len());
            out.extend_from_slice(&entry[..take]);
        }

        if let Some(p) = &prev {
            if next_code < 4096 {
                let mut new_entry = p.clone();
                new_entry.push(entry[0]);
                dict.push(new_entry);
                next_code += 1;
                if next_code == (1 << code_size) && code_size < 12 {
                    code_size += 1;
                }
            }
        }
        prev = Some(entry);

        if out.len() >= expected_len {
            break;
        }
    }

    if out.len() < expected_len {
        out.resize(expected_len, fill);
    }
    Ok(out)
}

pub fn decode_gif(data: &[u8]) -> KeResult<GifImage> {
    decode_gif_inner(data).map_err(AssetError)
}

fn decode_gif_inner(data: &[u8]) -> Result<GifImage, String> {
    if data.len() < 13 {
        return Err("GIF too small".to_string());
    }
    if !(data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a")) {
        return Err("not a GIF87a/GIF89a file".to_string());
    }
    let packed = data[10];
    let background = data[11];
    let mut pos = 13usize;

    let mut global_palette: Vec<u8> = vec![0u8; 768];
    if packed & 0x80 != 0 {
        let entries = 1usize << ((packed & 0x07) + 1);
        let bytes = entries * 3;
        if pos + bytes > data.len() {
            return Err("truncated GIF global color table".to_string());
        }
        global_palette[..bytes.min(768)].copy_from_slice(&data[pos..pos + bytes.min(768)]);
        pos += bytes;
    }

    while pos < data.len() {
        let block = data[pos];
        pos += 1;
        match block {
            0x3B => break,
            0x21 => {
                // Extension block: label + data sub-blocks.
                if pos >= data.len() {
                    return Err("truncated GIF extension".to_string());
                }
                pos += 1; // label
                let _ = read_subblocks(data, &mut pos)?;
            }
            0x2C => {
                if pos + 9 > data.len() {
                    return Err("truncated GIF image descriptor".to_string());
                }
                let left = u16::from_le_bytes([data[pos], data[pos + 1]]) as usize;
                let top = u16::from_le_bytes([data[pos + 2], data[pos + 3]]) as usize;
                let width = u16::from_le_bytes([data[pos + 4], data[pos + 5]]) as usize;
                let height = u16::from_le_bytes([data[pos + 6], data[pos + 7]]) as usize;
                let image_packed = data[pos + 8];
                pos += 9;
                if width == 0 || height == 0 {
                    return Err("GIF image has zero dimensions".to_string());
                }

                let mut palette = global_palette.clone();
                if image_packed & 0x80 != 0 {
                    let entries = 1usize << ((image_packed & 0x07) + 1);
                    let bytes = entries * 3;
                    if pos + bytes > data.len() {
                        return Err("truncated GIF local color table".to_string());
                    }
                    let mut local = vec![0u8; 768];
                    local[..bytes.min(768)].copy_from_slice(&data[pos..pos + bytes.min(768)]);
                    palette = local;
                    pos += bytes;
                }

                if pos >= data.len() {
                    return Err("truncated GIF LZW code size".to_string());
                }
                let min_code_size = data[pos] as usize;
                pos += 1;
                let compressed = read_subblocks(data, &mut pos)?;
                let expected = width.checked_mul(height).ok_or("GIF dimensions overflow")?;
                let raw = lzw_decode(&compressed, min_code_size, expected, background)?;

                let interlaced = image_packed & 0x40 != 0;
                let mut indices = vec![background; expected];
                if interlaced {
                    let mut src_row = 0usize;
                    let passes: [(usize, usize); 4] = [(0, 8), (4, 8), (2, 4), (1, 2)];
                    for &(start, step) in &passes {
                        let mut y = start;
                        while y < height {
                            let src = src_row * width;
                            let dst = y * width;
                            if src + width <= raw.len() && dst + width <= indices.len() {
                                indices[dst..dst + width].copy_from_slice(&raw[src..src + width]);
                            }
                            src_row += 1;
                            y += step;
                        }
                    }
                } else {
                    indices.copy_from_slice(&raw);
                }

                // The original screens are all single-image and start at 0,0.
                // If an image is placed inside a larger logical screen, crop to
                // the frame's own dimensions like Pillow does for these files.
                let _ = (left, top);
                return Ok(GifImage {
                    width,
                    height,
                    indices,
                    palette,
                });
            }
            other => {
                return Err(format!("unexpected GIF block type 0x{other:02x}"));
            }
        }
    }
    Err("GIF contains no image".to_string())
}
