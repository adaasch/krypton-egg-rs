//! Palette and indexed-image helpers shared by the RSC asset decoders.

use crate::rsc::{AssetError, KeResult};

/// Original VGA DAC values are stored as 8-bit values already scaled by 4.
/// Expand them to 8-bit RGB with the same bit replication as VGA/DOSBox:
/// `v6 = raw / 4` (clamped to 63), `out = (v6 << 2) | (v6 >> 4)`.
pub fn expand_raw_palette(raw: &[u8]) -> [u32; 256] {
    let mut colors = [0u32; 256];
    for i in 0..256 {
        let r = raw.get(i * 3).copied().unwrap_or(0);
        let g = raw.get(i * 3 + 1).copied().unwrap_or(0);
        let b = raw.get(i * 3 + 2).copied().unwrap_or(0);
        let expand = |v: u8| -> u32 {
            let v6 = (v as u32 / 4).min(63);
            (v6 << 2) | (v6 >> 4)
        };
        colors[i] = (expand(r) << 16) | (expand(g) << 8) | expand(b);
    }
    colors
}

pub fn require_palette(raw: &[u8], name: &str) -> KeResult<[u32; 256]> {
    if raw.len() < 768 {
        return Err(AssetError(format!("palette resource {name} is too small ({} bytes)", raw.len())));
    }
    Ok(expand_raw_palette(&raw[..768]))
}

/// Convert GIF palette indices into packed 0xRRGGBB canvas pixels using the
/// supplied expanded palette.
pub fn indices_to_rgb(indices: &[u8], colors: &[u32; 256]) -> Vec<u32> {
    indices
        .iter()
        .map(|&idx| colors[idx as usize])
        .collect()
}
