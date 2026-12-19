//! Decoder for the original Krypton Egg BOB sprite banks.
//!
//! Each bank starts with a little-endian u16 sprite count, followed by records:
//!   u16 record_size, u16 width, u16 height, u16 header_len, u16 flags,
//!   i16 dx, i16 dy, ... byte-lane RLE data at header_len.
//! Four pixel lanes (x = lane, lane+4, ...) are packed independently.

use crate::assets::Sprite;
use crate::rsc::{AssetError, KeResult};

fn read_u16(rec: &[u8], off: usize) -> Option<u16> {
    if off + 2 > rec.len() { return None; }
    Some(u16::from_le_bytes([rec[off], rec[off + 1]]))
}

pub fn decode_bob(data: &[u8]) -> KeResult<Vec<Sprite>> {
    decode_bob_inner(data).map_err(AssetError)
}

fn decode_bob_inner(data: &[u8]) -> Result<Vec<Sprite>, String> {
    if data.len() < 2 {
        return Err("BOB bank is too small".to_string());
    }
    let count = u16::from_le_bytes([data[0], data[1]]) as usize;
    if count > 4096 {
        return Err(format!("unreasonable BOB sprite count {count}"));
    }
    let mut pos = 2usize;
    let mut sprites = Vec::with_capacity(count);

    for sprite_idx in 0..count {
        if pos + 2 > data.len() {
            return Err(format!("BOB sprite {sprite_idx}: truncated size field"));
        }
        let record_size = u16::from_le_bytes([data[pos], data[pos + 1]]) as usize;
        if record_size < 28 || pos + record_size > data.len() {
            return Err(format!("BOB sprite {sprite_idx}: invalid record size {record_size}"));
        }
        let rec = &data[pos..pos + record_size];
        pos += record_size;

        let width = read_u16(rec, 2).ok_or_else(|| format!("BOB sprite {sprite_idx}: truncated header"))? as usize;
        let height = read_u16(rec, 4).ok_or_else(|| format!("BOB sprite {sprite_idx}: truncated header"))? as usize;
        let header_len = read_u16(rec, 6).ok_or_else(|| format!("BOB sprite {sprite_idx}: truncated header"))? as usize;
        let dx = i16::from_le_bytes([rec[10], rec[11]]);
        let dy = i16::from_le_bytes([rec[12], rec[13]]);

        if header_len > rec.len() {
            return Err(format!("BOB sprite {sprite_idx}: header length out of range"));
        }
        let rle = &rec[header_len..];
        let lane_count = 4usize;
        if rec.len() < 18 + lane_count * 2 {
            return Err(format!("BOB sprite {sprite_idx}: missing lane table"));
        }
        let mut lane_offsets = [0usize; 4];
        for (lane, off) in lane_offsets.iter_mut().enumerate() {
            let o = 18 + lane * 2;
            *off = u16::from_le_bytes([rec[o], rec[o + 1]]) as usize;
        }

        let pixels_count = width
            .checked_mul(height)
            .ok_or_else(|| format!("BOB sprite {sprite_idx}: dimensions overflow"))?;
        if pixels_count > 16_000_000 {
            return Err(format!("BOB sprite {sprite_idx}: dimensions too large"));
        }
        let mut pix = vec![0xFFFFu16; pixels_count];

        for (lane, &lane_off) in lane_offsets.iter().enumerate() {
            let mut p = lane_off;
            for y in 0..height {
                if p >= rle.len() {
                    break;
                }
                let runs = rle[p] as usize;
                p += 1;
                let mut x = lane as i32;
                for _ in 0..runs {
                    if p >= rle.len() {
                        break;
                    }
                    let len = rle[p] as i8;
                    p += 1;
                    if len > 0 {
                        for _ in 0..(len as usize) {
                            if p < rle.len() {
                                if x >= 0 && x < width as i32 {
                                    let idx = y * width + x as usize;
                                    pix[idx] = rle[p] as u16;
                                }
                                p += 1;
                            }
                            x += 4;
                        }
                    } else {
                        x += 4 * (-(len as i32));
                    }
                }
            }
        }

        sprites.push(Sprite {
            w: width as u16,
            h: height as u16,
            dx,
            dy,
            pix,
        });
    }
    Ok(sprites)
}
