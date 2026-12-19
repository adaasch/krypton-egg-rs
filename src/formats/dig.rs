//! Decoder for the original Krypton Egg DIG digital-audio containers.
//!
//! Header (20 bytes):
//!   u32 magic (0x2a474944 = "DIG*"), u32 track_count, three unused u32.
//! Per-track record (20 bytes at 0x14):
//!   u32 data_offset, u32 data_size, u32 format
//!   (low 16 bits = sample rate, high 16 bits = loop flag)
//!   u32 name_offset, u32 name_end (unused; name is a NUL-terminated string at
//!   name_offset inside the DIG blob).
//! Audio payload is 8-bit unsigned mono PCM.

use crate::rsc::{AssetError, KeResult};

pub struct DigTrack {
    #[allow(dead_code)]
    pub name: String,
    #[allow(dead_code)]
    pub rate: u16,
    pub looped: bool,
    pub pcm: Vec<u8>,
}

const DIG_MAGIC: u32 = 0x2a47_4944;

pub fn decode_dig(data: &[u8]) -> KeResult<Vec<DigTrack>> {
    decode_dig_inner(data).map_err(AssetError)
}

fn decode_dig_inner(data: &[u8]) -> Result<Vec<DigTrack>, String> {
    if data.len() < 20 {
        return Err("DIG blob is too small".to_string());
    }
    let read_u32 = |o: usize| -> u32 {
        let b = &data[o..o + 4];
        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
    };
    if read_u32(0) != DIG_MAGIC {
        return Err("bad DIG magic".to_string());
    }
    let count = read_u32(4) as usize;
    if count == 0 || count > 1024 {
        return Err(format!("unreasonable DIG track count {count}"));
    }
    if 0x14 + count * 20 > data.len() {
        return Err("DIG track table out of range".to_string());
    }

    let mut tracks = Vec::with_capacity(count);
    for i in 0..count {
        let rec = 0x14 + i * 20;
        let off = read_u32(rec) as usize;
        let size = read_u32(rec + 4) as usize;
        let fmt = read_u32(rec + 8);
        let name_off = read_u32(rec + 12) as usize;

        if off.checked_add(size).map_or(true, |e| e > data.len()) {
            return Err(format!("DIG track {i}: payload out of range"));
        }
        if name_off >= data.len() {
            return Err(format!("DIG track {i}: name offset out of range"));
        }
        let name_end = data[name_off..]
            .iter()
            .position(|&b| b == 0)
            .map(|n| name_off + n)
            .unwrap_or(data.len());
        let name: String = data[name_off..name_end].iter().map(|&b| b as char).collect();

        let rate = (fmt & 0xffff) as u16;
        let looped = ((fmt >> 16) & 0xffff) != 0;
        tracks.push(DigTrack {
            name,
            rate,
            looped,
            pcm: data[off..off + size].to_vec(),
        });
    }
    Ok(tracks)
}
