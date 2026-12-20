//! Runtime asset model.
//!
//! Everything is decoded in memory from a user-supplied `KE.RSC` archive;
//! this crate never reads or writes a pre-extracted `assets/` directory.

use crate::formats::bob::decode_bob;
use crate::formats::dig::decode_dig;
use crate::formats::gif::{decode_gif, GifImage};
use crate::formats::pal::{expand_raw_palette, indices_to_rgb, require_palette};
use crate::rsc::{AssetError, KeResult, Rsc};
use std::path::Path;

#[derive(Clone)]
pub struct Palette {
    pub colors: [u32; 256],
}

impl Palette {
    pub fn from_colors(colors: [u32; 256]) -> Self {
        Palette { colors }
    }

    #[inline]
    pub fn color_dim(&self, idx: u16, dim: u16) -> u32 {
        let c = self.colors[idx as usize & 0xff];
        if dim >= 256 {
            return c;
        }
        let d = dim as u32;
        let r = (((c >> 16) & 0xff) * d) >> 8;
        let g = (((c >> 8) & 0xff) * d) >> 8;
        let b = ((c & 0xff) * d) >> 8;
        (r << 16) | (g << 8) | b
    }
}

#[derive(Clone)]
pub struct Sprite {
    pub w: u16,
    pub h: u16,
    pub dx: i16,
    pub dy: i16,
    pub pix: Vec<u16>, // w*h palette indices, 0xffff = transparent
}

pub struct Bank {
    pub sprites: Vec<Sprite>,
}

impl Bank {
    /// Sprite numbers in the original engine are 1-based.
    #[inline]
    pub fn get(&self, num: usize) -> Option<&Sprite> {
        if num == 0 { None } else { self.sprites.get(num - 1) }
    }
}

pub struct Screen {
    pub w: usize,
    pub h: usize,
    pub pix: Vec<u32>, // 0xRRGGBB
}

impl Screen {
    #[cfg(test)]
    fn blank(w: usize, h: usize) -> Self {
        Screen { w, h, pix: vec![0; w * h] }
    }

    fn from_gif(gif: &GifImage, colors: &[u32; 256]) -> KeResult<Self> {
        if gif.indices.len() != gif.width * gif.height {
            return Err(AssetError("GIF decoded pixel count mismatch".to_string()));
        }
        Ok(Screen {
            w: gif.width,
            h: gif.height,
            pix: indices_to_rgb(&gif.indices, colors),
        })
    }
}

pub struct LevelDef {
    pub spawn_interval: u16,
    pub spawn_types: [u8; 8],
    /// 288 cells, row-major 16 rows x 18 cols: (flags byte, brick type)
    pub cells: Vec<(u8, u8)>,
}

pub struct Assets {
    pub pal_play: Palette,
    pub pal_monst: Palette,
    pub pal_score: Palette,
    pub pal_infos: Palette,
    #[allow(dead_code)]
    pub pal_end: Palette,
    pub pal_menubob: Palette,
    pub pal_menu_text: Palette,
    pub pal_order_text: Palette,

    pub scr_menu: Screen,
    pub scr_monst: Screen,
    pub scr_order: Screen,
    pub scr_title: Screen,
    pub scr_score: Screen,
    pub scr_info: Screen,

    pub brick: Bank,
    pub spell: Bank,
    pub nmy: Bank,
    pub rack: Bank,
    pub fill: Bank,
    pub bord: Bank,
    pub font: Bank,
    #[allow(dead_code)]
    pub digit: Bank,
    pub menu: Bank,
    pub monst: Bank,
    pub infos: Bank,

    pub levels: Vec<LevelDef>,

    /// Decoded music tracks: (name, 8-bit unsigned mono PCM, loop flag).
    pub music: Vec<(String, Vec<u8>, bool)>,
    /// Decoded one-shot SFX from KE_MAIN.DIG, indexed by original 1-based id - 1.
    pub sfx: Vec<Vec<u8>>,
}

fn bank(rsc: &Rsc, name: &str) -> KeResult<Bank> {
    let data = rsc.get(name)?;
    let sprites = decode_bob(data)?;
    Ok(Bank { sprites })
}

fn palette_resource(rsc: &Rsc, name: &str) -> KeResult<Palette> {
    let raw = rsc.get(name)?;
    Ok(Palette::from_colors(require_palette(raw, name)?))
}

fn half_height_indices(gif: &GifImage) -> KeResult<Vec<u8>> {
    if gif.width != 320 || gif.height != 400 {
        return Err(AssetError(format!(
            "expected a 320x400 title GIF, got {}x{}",
            gif.width, gif.height
        )));
    }
    let mut out = Vec::with_capacity(320 * 200);
    // Matches the original extractor/Pillow nearest-neighbour vertical scale:
    // source rows 1,3,5,...,399.
    for y in 0..200usize {
        let src = (y * 2 + 1) * gif.width;
        out.extend_from_slice(&gif.indices[src..src + gif.width]);
    }
    Ok(out)
}

fn load_levels(rsc: &Rsc) -> KeResult<Vec<LevelDef>> {
    let raw = rsc.get("KE_LDCWC.TAB")?;
    const RECORD: usize = 0x24a;
    if raw.len() < 60 * RECORD {
        return Err(AssetError(format!(
            "KE_LDCWC.TAB is too small ({} bytes, expected at least {})",
            raw.len(),
            60 * RECORD
        )));
    }
    let mut levels = Vec::with_capacity(60);
    for l in 0..60usize {
        let rec = &raw[l * RECORD..(l + 1) * RECORD];
        let spawn_interval = u16::from_le_bytes([rec[0], rec[1]]);
        let mut spawn_types = [0u8; 8];
        spawn_types.copy_from_slice(&rec[2..10]);
        let mut cells = Vec::with_capacity(288);
        for i in 0..288usize {
            cells.push((rec[10 + i * 2], rec[10 + i * 2 + 1]));
        }
        levels.push(LevelDef { spawn_interval, spawn_types, cells });
    }
    Ok(levels)
}

fn load_music(rsc: &Rsc, name: &str, resource: &str) -> KeResult<(String, Vec<u8>, bool)> {
    let tracks = decode_dig(rsc.get(resource)?)?;
    let t = tracks.into_iter().next().ok_or_else(|| {
        AssetError(format!("{resource} contains no audio tracks"))
    })?;
    Ok((name.to_string(), t.pcm, t.looped))
}

impl Assets {
    pub fn from_rsc(path: &Path) -> KeResult<Self> {
        let rsc = Rsc::load(path)?;

        // --- palettes
        let pal_play = palette_resource(&rsc, "KE_PLAY.PAL")?;
        let pal_score = palette_resource(&rsc, "KE_SCORE.PAL")?;
        let pal_infos = palette_resource(&rsc, "KE_INFOS.PAL")?;
        let pal_end = palette_resource(&rsc, "KE_END.PAL")?;
        let pal_menubob = palette_resource(&rsc, "KE_MNCYC.PAL")?;

        // --- GIF screens + their palettes
        let menu_gif = decode_gif(rsc.get("KE_MENU.GIF")?)?;
        let menu_colors = expand_raw_palette(&menu_gif.palette);
        let scr_menu = Screen::from_gif(&menu_gif, &menu_colors)?;

        let order_gif = decode_gif(rsc.get("KE_ORDER.GIF")?)?;
        let order_colors = expand_raw_palette(&order_gif.palette);
        let scr_order = Screen::from_gif(&order_gif, &order_colors)?;

        let monst_gif = decode_gif(rsc.get("KE_MONST.GIF")?)?;
        let monst_colors = expand_raw_palette(&monst_gif.palette);
        let scr_monst = Screen::from_gif(&monst_gif, &monst_colors)?;
        // Boss-screen sprites (KE_MONST.BOB) are drawn with the screen's own
        // palette, so they match the green/pink monster art of KE_MONST.GIF
        // (KE_MONST.PAL is a red-ramp palette not used by the boss screen).
        let pal_monst = Palette::from_colors(monst_colors);

        let title_gif = decode_gif(rsc.get("KE_TIT.GIF")?)?;
        let title_colors = expand_raw_palette(&title_gif.palette);
        let title_idx = half_height_indices(&title_gif)?;
        let scr_title = Screen {
            w: 320,
            h: 200,
            pix: indices_to_rgb(&title_idx, &title_colors),
        };

        let score_gif = decode_gif(rsc.get("KE_SCORE.GIF")?)?;
        let score_rgb = indices_to_rgb(&score_gif.indices, &pal_score.colors);
        let scr_score = Screen { w: score_gif.width, h: score_gif.height, pix: score_rgb };
        let info_rgb = indices_to_rgb(&score_gif.indices, &pal_infos.colors);
        let scr_info = Screen { w: score_gif.width, h: score_gif.height, pix: info_rgb };

        // --- sprite banks
        let brick = bank(&rsc, "KE_BRICK.BOB")?;
        let spell = bank(&rsc, "KE_SPELL.BOB")?;
        let nmy = bank(&rsc, "KE_NMY.BOB")?;
        let rack = bank(&rsc, "KE_RACK.BOB")?;
        let fill = bank(&rsc, "KE_FILL.BOB")?;
        let bord = bank(&rsc, "KE_BORD.BOB")?;
        let font = bank(&rsc, "KE_FONT.BOB")?;
        let digit = bank(&rsc, "KE_DIGIT.BOB")?;
        let menu = bank(&rsc, "KE_MENU.BOB")?;
        let monst = bank(&rsc, "KE_MONST.BOB")?;
        let infos = bank(&rsc, "KE_INFOS.BOB")?;

        // --- levels
        let levels = load_levels(&rsc)?;

        // --- audio
        let music = vec![
            load_music(&rsc, "title", "KE_TIT.DIG")?,
            load_music(&rsc, "menu", "KE_MENU.DIG")?,
            load_music(&rsc, "score", "KE_SCORE.DIG")?,
            load_music(&rsc, "infos", "KE_INFOS.DIG")?,
            load_music(&rsc, "end", "KE_END.DIG")?,
            load_music(&rsc, "go", "KE_GO.DIG")?,
            load_music(&rsc, "pause", "KE_PAUSE.DIG")?,
            load_music(&rsc, "lvl", "KE_LVL.DIG")?,
        ];
        let sfx_tracks = decode_dig(rsc.get("KE_MAIN.DIG")?)?;
        if sfx_tracks.len() < 45 {
            return Err(AssetError(format!(
                "KE_MAIN.DIG has {} SFX tracks, expected 45",
                sfx_tracks.len()
            )));
        }
        let sfx: Vec<Vec<u8>> = sfx_tracks.into_iter().take(45).map(|t| t.pcm).collect();

        Ok(Assets {
            pal_play, pal_monst, pal_score, pal_infos, pal_end, pal_menubob,
            pal_menu_text: Palette::from_colors(menu_colors),
            pal_order_text: Palette::from_colors(order_colors),
            scr_menu, scr_monst, scr_order, scr_title, scr_score, scr_info,
            brick, spell, nmy, rack, fill, bord, font, digit, menu, monst, infos,
            levels, music, sfx,
        })
    }

    /// Minimal synthetic asset pack used by unit tests so a clean checkout can
    /// run `cargo test` without `KE.RSC`.  Geometry matches the bounding boxes
    /// used by gameplay tests, but contains no original pixels/audio/text.
    #[cfg(test)]
    pub fn test_assets() -> Self {
        let blank_pal = Palette::from_colors([0u32; 256]);

        fn bank(count: usize, w: u16, h: u16, dx: i16, dy: i16) -> Bank {
            let pix = vec![0xFFFFu16; w as usize * h as usize];
            let sprites = (0..count)
                .map(|_| Sprite { w, h, dx, dy, pix: pix.clone() })
                .collect();
            Bank { sprites }
        }

        let mut levels = Vec::with_capacity(60);
        for lvl in 0..60usize {
            let mut cells = vec![(0u8, 0u8); 288];
            if lvl == 0 {
                // Generic breakable bricks so normal gameplay/bot tests can
                // score without copying any original level layout.
                for cell in cells.iter_mut() {
                    *cell = (0, 1);
                }
            } else if lvl == 2 {
                // Temporary brick for respawn-queue tests.
                cells[0] = (0, 0xfa);
            } else if lvl == 4 {
                // Multi-hit brick at the cell used by collision tests.
                cells[60] = (0, 0x30);
            }
            levels.push(LevelDef {
                spawn_interval: 500,
                spawn_types: [0u8; 8],
                cells,
            });
        }

        Assets {
            pal_play: blank_pal.clone(),
            pal_monst: blank_pal.clone(),
            pal_score: blank_pal.clone(),
            pal_infos: blank_pal.clone(),
            pal_end: blank_pal.clone(),
            pal_menubob: blank_pal.clone(),
            pal_menu_text: blank_pal.clone(),
            pal_order_text: blank_pal.clone(),
            scr_menu: Screen::blank(320, 240),
            scr_monst: Screen::blank(320, 200),
            scr_order: Screen::blank(320, 240),
            scr_title: Screen::blank(320, 200),
            scr_score: Screen::blank(320, 200),
            scr_info: Screen::blank(320, 200),
            brick: bank(256, 15, 8, 0, 0),
            spell: bank(90, 7, 7, -2, -4),
            nmy: bank(66, 16, 16, -8, -8),
            rack: bank(49, 33, 12, -15, -1),
            fill: bank(47, 32, 16, 0, 0),
            bord: bank(2, 16, 184, 0, -8),
            font: bank(98, 10, 12, 0, -12),
            digit: bank(10, 7, 8, 0, 0),
            menu: bank(110, 10, 12, 0, -12),
            monst: bank(28, 16, 16, -8, -8),
            infos: bank(94, 10, 12, 0, -12),
            levels,
            music: Vec::new(),
            sfx: vec![Vec::new(); 45],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::pal::expand_raw_palette;
    use std::fs;

    fn raw_rgb_to_colors(data: &[u8]) -> Vec<u32> {
        data.chunks_exact(3)
            .map(|c| ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32)
            .collect()
    }

    /// Local-only check: decode `KE.RSC` and compare every value against the
    /// previously verified Python extraction in `assets/`. Ignored by default
    /// so the public repo's tests run with synthetic assets only.
    #[test]
    #[ignore]
    fn verify_rsc_matches_extracted_assets() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let assets_dir = root.join("assets");
        if !assets_dir.exists() {
            eprintln!("skipping: assets/ not present");
            return;
        }
        let rsc_path = std::env::var_os("KE_RSC")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| root.join("KE.RSC"));
        let decoded = Assets::from_rsc(&rsc_path).expect("decode KE.RSC");

        // Palettes (raw 6-bit-scaled PAL files).
        for (name, got) in [
            ("play.pal", &decoded.pal_play),
            ("monst.pal", &decoded.pal_monst),
            ("score.pal", &decoded.pal_score),
            ("infos.pal", &decoded.pal_infos),
            ("end.pal", &decoded.pal_end),
            ("menubob.pal", &decoded.pal_menubob),
        ] {
            let raw = fs::read(assets_dir.join("palettes").join(name)).unwrap();
            let want = expand_raw_palette(&raw);
            assert_eq!(got.colors, want, "palette {name}");
        }
        for (name, got) in [
            ("menu_gif.pal", &decoded.pal_menu_text),
            ("order_gif.pal", &decoded.pal_order_text),
        ] {
            let raw = fs::read(assets_dir.join("palettes").join(name)).unwrap();
            let want: Vec<u32> = raw_rgb_to_colors(&raw);
            assert_eq!(got.colors.as_slice(), want.as_slice(), "palette {name}");
        }

        // Screens.
        for (name, scr) in [
            ("menu.rgb", &decoded.scr_menu),
            ("monst.rgb", &decoded.scr_monst),
            ("order.rgb", &decoded.scr_order),
            ("title.rgb", &decoded.scr_title),
            ("score.rgb", &decoded.scr_score),
            ("info.rgb", &decoded.scr_info),
        ] {
            let raw = fs::read(assets_dir.join("screens").join(name)).unwrap();
            let want = raw_rgb_to_colors(&raw);
            assert_eq!(scr.pix, want, "screen {name}");
        }

        // BOB banks.
        fn read_simple_bob(data: &[u8]) -> Vec<(u16, u16, i16, i16, Vec<u16>)> {
            let count = u16::from_le_bytes([data[0], data[1]]) as usize;
            let mut p = 2usize;
            let mut out = Vec::new();
            for _ in 0..count {
                let w = u16::from_le_bytes([data[p], data[p + 1]]);
                let h = u16::from_le_bytes([data[p + 2], data[p + 3]]);
                let dx = i16::from_le_bytes([data[p + 4], data[p + 5]]);
                let dy = i16::from_le_bytes([data[p + 6], data[p + 7]]);
                p += 8;
                let n = w as usize * h as usize;
                let mut pix = Vec::with_capacity(n);
                for i in 0..n {
                    let q = p + i * 2;
                    pix.push(u16::from_le_bytes([data[q], data[q + 1]]));
                }
                p += n * 2;
                out.push((w, h, dx, dy, pix));
            }
            out
        }
        for (name, bank) in [
            ("brick.bin", &decoded.brick),
            ("spell.bin", &decoded.spell),
            ("nmy.bin", &decoded.nmy),
            ("rack.bin", &decoded.rack),
            ("fill.bin", &decoded.fill),
            ("bord.bin", &decoded.bord),
            ("font.bin", &decoded.font),
            ("digit.bin", &decoded.digit),
            ("menu.bin", &decoded.menu),
            ("monst.bin", &decoded.monst),
            ("infos.bin", &decoded.infos),
        ] {
            let raw = fs::read(assets_dir.join("bob").join(name)).unwrap();
            let want = read_simple_bob(&raw);
            assert_eq!(bank.sprites.len(), want.len(), "bob {name} count");
            for (i, (w, h, dx, dy, pix)) in want.iter().enumerate() {
                let got = &bank.sprites[i];
                assert_eq!(
                    (got.w, got.h, got.dx, got.dy, got.pix.as_slice()),
                    (*w, *h, *dx, *dy, pix.as_slice()),
                    "bob {name} sprite {i}",
                );
            }
        }

        // Levels: compare parsed records against the raw extracted table.
        let raw_levels = fs::read(assets_dir.join("levels.bin")).unwrap();
        assert_eq!(raw_levels.len(), 60 * 0x24a);
        for l in 0..60usize {
            let rec = &raw_levels[l * 0x24a..(l + 1) * 0x24a];
            let lv = &decoded.levels[l];
            assert_eq!(lv.spawn_interval.to_le_bytes().as_slice(), &rec[0..2]);
            assert_eq!(lv.spawn_types, rec[2..10]);
            for i in 0..288usize {
                assert_eq!(lv.cells[i], (rec[10 + i * 2], rec[10 + i * 2 + 1]));
            }
        }

        // Audio.
        for (name, pcm, looped) in &decoded.music {
            let want = fs::read(assets_dir.join("audio").join(format!("{name}.pcm"))).unwrap();
            assert_eq!(pcm, &want, "music {name}");
            let manifest = fs::read_to_string(assets_dir.join("audio").join("manifest.txt")).unwrap();
            let line = manifest.lines().find(|l| l.split_whitespace().next() == Some(name.as_str())).unwrap();
            let mut it = line.split_whitespace();
            let _name = it.next();
            let _rate = it.next();
            let lf = it.next().unwrap();
            assert_eq!(*looped, lf != "0", "loop flag {name}");
        }
        for id in 1..=45usize {
            let want = fs::read(assets_dir.join("audio").join(format!("sfx_{id:02}.pcm"))).unwrap();
            assert_eq!(decoded.sfx[id - 1], want, "sfx {id}");
        }
    }
}
