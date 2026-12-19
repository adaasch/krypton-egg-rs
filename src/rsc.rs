//! Reader for the original Krypton Egg resource archive (`KE.RSC`).
//!
//! `KE.RSC` is a simple named-resource archive:
//!   header: 9 little-endian u32 values
//!     (count, tableoff, tablelen, namesoff, namelen, dataoff, datalen, _, _)
//!   table:  count x (nameoff, dataoff, size) u32, all offsets relative to
//!           their respective region (names/data).
//!
//! The archive contains GIF screens, BOB sprite banks, PAL palettes, DIG audio
//! and the level table.  No original game content is embedded in this crate;
//! it is decoded from a user-supplied `KE.RSC` at runtime.

use std::fmt;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct AssetError(pub String);

impl fmt::Display for AssetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for AssetError {}

impl From<String> for AssetError {
    fn from(s: String) -> Self { AssetError(s) }
}

pub type KeResult<T> = Result<T, AssetError>;

pub struct Rsc {
    resources: Vec<(String, Vec<u8>)>,
}

impl Rsc {
    pub fn load(path: &Path) -> KeResult<Self> {
        let data = fs::read(path)
            .map_err(|e| AssetError(format!("cannot read {}: {}", path.display(), e)))?;
        Self::parse(&data)
            .map_err(|e| AssetError(format!("invalid KE.RSC ({}): {}", path.display(), e)))
    }

    pub fn parse(data: &[u8]) -> Result<Self, String> {
        if data.len() < 36 {
            return Err("file is too small".to_string());
        }
        let read_u32 = |off: usize| -> u32 {
            let b = &data[off..off + 4];
            u32::from_le_bytes([b[0], b[1], b[2], b[3]])
        };
        let count = read_u32(0) as usize;
        let tableoff = read_u32(4) as usize;
        let tablelen = read_u32(8) as usize;
        let namesoff = read_u32(12) as usize;
        let namelen = read_u32(16) as usize;
        let dataoff = read_u32(20) as usize;
        let datalen = read_u32(24) as usize;

        if count == 0 || count > 4096 {
            return Err(format!("unreasonable resource count {count}"));
        }
        if tableoff.checked_add(tablelen).map_or(true, |e| e > data.len())
            || tablelen < count * 12
        {
            return Err("resource table out of range".to_string());
        }
        if namesoff.checked_add(namelen).map_or(true, |e| e > data.len()) {
            return Err("resource name table out of range".to_string());
        }
        if dataoff.checked_add(datalen).map_or(true, |e| e > data.len()) {
            return Err("resource data region out of range".to_string());
        }

        let mut resources = Vec::with_capacity(count);
        for i in 0..count {
            let entry = tableoff + i * 12;
            let nameoff = read_u32(entry) as usize;
            let off = read_u32(entry + 4) as usize;
            let size = read_u32(entry + 8) as usize;

            if nameoff >= namelen {
                return Err(format!("resource {i}: name offset out of range"));
            }
            let name_start = namesoff + nameoff;
            let name_end = namesoff + namelen;
            let nul = data[name_start..name_end]
                .iter()
                .position(|&b| b == 0)
                .ok_or_else(|| format!("resource {i}: unterminated name"))?;
            let name_bytes = &data[name_start..name_start + nul];
            let name: String = name_bytes.iter().map(|&b| b as char).collect();

            if off.checked_add(size).map_or(true, |e| e > datalen) {
                return Err(format!("resource {name}: data offset/size out of range"));
            }
            let start = dataoff + off;
            let end = start + size;
            resources.push((name, data[start..end].to_vec()));
        }
        Ok(Self { resources })
    }

    pub fn get(&self, name: &str) -> KeResult<&[u8]> {
        self.resources
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, d)| d.as_slice())
            .ok_or_else(|| AssetError(format!("KE.RSC is missing required resource '{name}'")))
    }

    /// Resource names, primarily for diagnostics/tests.
    #[allow(dead_code)]
    pub fn names(&self) -> Vec<&str> {
        self.resources.iter().map(|(n, _)| n.as_str()).collect()
    }
}
