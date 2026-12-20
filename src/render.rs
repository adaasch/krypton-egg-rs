use crate::assets::{Bank, Palette, Screen, Sprite};

pub const W: usize = 320;

pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub pix: Vec<u32>,
    /// Palette brightness numerator: 256 = full brightness, 0..=255 scales
    /// every palette color like original FUN_210f8 (channel * dim >> 8).
    pub dim: u16,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Self {
        Canvas { w, h, pix: vec![0; w * h], dim: 256 }
    }
    pub fn clear(&mut self, color: u32) {
        self.pix.fill(color);
    }
    #[inline]
    fn scale_color(c: u32, dim: u16) -> u32 {
        if dim >= 256 {
            return c;
        }
        let d = dim as u32;
        let r = (((c >> 16) & 0xff) * d) >> 8;
        let g = (((c >> 8) & 0xff) * d) >> 8;
        let b = ((c & 0xff) * d) >> 8;
        (r << 16) | (g << 8) | b
    }
    #[inline]
    pub fn set(&mut self, x: usize, y: usize, color: u32) {
        if x < self.w && y < self.h {
            self.pix[y * self.w + x] = Self::scale_color(color, self.dim);
        }
    }
    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        for yy in y..y + h {
            for xx in x..x + w {
                if xx >= 0 && yy >= 0 && (xx as usize) < self.w && (yy as usize) < self.h {
                    self.set(xx as usize, yy as usize, color);
                }
            }
        }
    }
    /// Fade all pixels toward white (alpha 0..255), used by level-intro flash.
    pub fn blend_white(&mut self, alpha: u32) {
        if alpha == 0 { return; }
        let a = alpha.min(255);
        for c in self.pix.iter_mut() {
            let r = (*c >> 16) & 0xff;
            let g = (*c >> 8) & 0xff;
            let b = *c & 0xff;
            let nr = r + (255 - r) * a / 255;
            let ng = g + (255 - g) * a / 255;
            let nb = b + (255 - b) * a / 255;
            *c = (nr << 16) | (ng << 8) | nb;
        }
    }
    /// Multiply every pixel channel by a 0..1 brightness factor. Used for
    /// the boss screen palette fade-in and hit flash (FUN_210f8 / 1dfd0).
    pub fn scale_pixels(&mut self, factor: f32) {
        if factor >= 0.9999 {
            return;
        }
        let f = factor.clamp(0.0, 1.0);
        for c in self.pix.iter_mut() {
            let r = ((*c >> 16) & 0xff) as f32;
            let g = ((*c >> 8) & 0xff) as f32;
            let b = (*c & 0xff) as f32;
            let nr = (r * f) as u32;
            let ng = (g * f) as u32;
            let nb = (b * f) as u32;
            *c = (nr << 16) | (ng << 8) | nb;
        }
    }
    pub fn draw_screen_top(&mut self, scr: &Screen) {
        let w = scr.w.min(self.w);
        let h = scr.h.min(self.h);
        for y in 0..h {
            for x in 0..w {
                let c = scr.pix[y * scr.w + x];
                self.pix[y * self.w + x] = Self::scale_color(c, self.dim);
            }
        }
    }
    /// Draw a 1-based sprite from a bank. Uses the sprite's original alignment
    /// offsets (dx, dy) exactly like the DOS engine.
    pub fn draw_sprite(&mut self, bank: &Bank, num: usize, x: i32, y: i32, pal: &Palette) {
        if let Some(sp) = bank.get(num) {
            let px = x + sp.dx as i32;
            let py = y + sp.dy as i32;
            self.blit(sp, px, py, pal);
        }
    }
    /// Draw a sprite ignoring alignment offsets (top-left at x,y).
    pub fn draw_sprite_raw(&mut self, bank: &Bank, num: usize, x: i32, y: i32, pal: &Palette) {
        if let Some(sp) = bank.get(num) {
            self.blit(sp, x, y, pal);
        }
    }

    /// Draw a 1-based sprite ignoring alignment offsets, scaled by an integer
    /// factor with nearest-neighbour sampling.
    pub fn draw_sprite_scaled_raw(&mut self, bank: &Bank, num: usize, x: i32, y: i32, pal: &Palette, scale: i32) {
        let scale = scale.max(1);
        if let Some(sp) = bank.get(num) {
            for sy in 0..sp.h as i32 {
                for sx in 0..sp.w as i32 {
                    let v = sp.pix[(sy as usize) * (sp.w as usize) + sx as usize];
                    if v == 0xffff { continue; }
                    let c = pal.color_dim(v, self.dim);
                    self.fill_rect(x + sx * scale, y + sy * scale, scale, scale, c);
                }
            }
        }
    }

    fn blit(&mut self, sp: &Sprite, x: i32, y: i32, pal: &Palette) {
        let sw = sp.w as i32;
        let sh = sp.h as i32;
        for sy in 0..sh {
            let dy = y + sy;
            if dy < 0 || dy >= self.h as i32 { continue; }
            for sx in 0..sw {
                let dx = x + sx;
                if dx < 0 || dx >= self.w as i32 { continue; }
                let v = sp.pix[(sy as usize) * (sw as usize) + sx as usize];
                if v == 0xffff { continue; }
                let c = pal.color_dim(v, self.dim);
                self.pix[dy as usize * self.w + dx as usize] = c;
            }
        }
    }
}

#[derive(Clone, Copy)]
pub struct TextCfg {
    pub spacing: i32,
    pub line_height: i32,
    /// true: advance by glyph width + spacing (proportional font);
    /// false: advance by spacing only (fixed cells, glyph offsets center the glyph)
    pub proportional: bool,
}

pub fn draw_text<F: Fn(u8) -> Option<usize>>(
    canvas: &mut Canvas,
    bank: &Bank,
    mapper: F,
    pal: &Palette,
    cfg: TextCfg,
    x0: i32,
    y0: i32,
    _clip_left: i32,
    text: &str,
) {
    let mut x = x0;
    let mut y = y0;
    let ref_w = bank.get(84).map(|s| s.w as i32).unwrap_or(10);
    let ref_h = bank.get(84).map(|s| s.h as i32).unwrap_or(12);
    for &b in text.as_bytes() {
        if b == 0 { break; }
        if b == b'\n' {
            x = x0;
            y += cfg.line_height + if cfg.proportional { ref_h } else { 0 };
            continue;
        }
        if b == b'\r' { continue; }
        if b == b' ' {
            x += cfg.spacing + if cfg.proportional { ref_w } else { 0 };
            continue;
        }
        if let Some(g) = mapper(b) {
            canvas.draw_sprite(bank, g, x, y, pal);
            let w = bank.get(g).map(|s| s.w as i32).unwrap_or(0);
            x += cfg.spacing + if cfg.proportional { w } else { 0 };
        } else {
            x += cfg.spacing + if cfg.proportional { ref_w } else { 0 };
        }
    }
}

// ---------------------------------------------------------------- font mappings
pub fn menu_glyph(c: u8) -> Option<usize> {
    match c {
        b'a'..=b'z' => Some(47 + (c - b'a') as usize),
        b'0'..=b'9' => Some(74 + (c - b'0') as usize),
        b'A'..=b'Z' => Some(84 + (c - b'A') as usize),
        b'.' => Some(73),
        _ => None,
    }
}
pub fn score_glyph(c: u8) -> Option<usize> {
    match c {
        b'A'..=b'Z' => Some(62 + (c - b'A') as usize),
        b'a'..=b'z' => Some(62 + (c - b'a') as usize),
        b'.' => Some(88),
        b'0'..=b'9' => Some(89 + (c - b'0') as usize),
        _ => None,
    }
}
pub fn info_glyph(c: u8) -> Option<usize> {
    if (33..=126).contains(&c) {
        Some((c - 32) as usize)
    } else {
        None
    }
}
pub fn hud_digit_glyph(d: u8) -> usize {
    38 + (d - b'0') as usize
}

/// Width in pixels of a single line (no newlines) using the same advance rules as draw_text.
pub fn measure_line<F: Fn(u8) -> Option<usize>>(bank: &Bank, mapper: F, cfg: TextCfg, text: &str) -> i32 {
    let ref_w = bank.get(84).map(|s| s.w as i32).unwrap_or(10);
    let mut w = 0i32;
    for &b in text.as_bytes() {
        if b == b'\n' || b == 0 { break; }
        if b == b' ' {
            w += cfg.spacing + if cfg.proportional { ref_w } else { 0 };
        } else if let Some(g) = mapper(b) {
            let gw = bank.get(g).map(|s| s.w as i32).unwrap_or(0);
            w += cfg.spacing + if cfg.proportional { gw } else { 0 };
        } else {
            w += cfg.spacing + if cfg.proportional { ref_w } else { 0 };
        }
    }
    w
}
