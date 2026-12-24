mod assets;
mod audio;
mod formats;
mod fullscreen;
mod game;
mod glpresent;
mod mousegrab;
mod render;
mod rsc;
mod tables;
mod x11meta;
mod x11present;

use assets::Assets;
use audio::AudioSys;
use fullscreen::Fullscreen;
use glpresent::GpuPresenter;
use game::{Game, GameInput, GameStatus};
use minifb::{Icon, Key, KeyRepeat, MouseButton, MouseMode, Window, WindowOptions};
use mousegrab::MouseGrab;
use render::{draw_text, measure_line, Canvas, TextCfg, W};
use x11meta::set_wm_class;
use x11present::X11Shm;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

const INITIAL_W: usize = 960;
const INITIAL_H: usize = 720;
const ASPECT_NUM: usize = 4;
const ASPECT_DEN: usize = 3;


#[derive(Clone)]
struct HighScore {
    name: String,
    score: u32,
}

fn default_scores() -> Vec<HighScore> {
    // Clean-room placeholder table (not the original KE_SCORE.LST values).
    vec![
        HighScore { name: "PLAYER".into(), score: 5000 },
        HighScore { name: "ARCADE".into(), score: 4000 },
        HighScore { name: "CLASSIC".into(), score: 3412 },
        HighScore { name: "RETRO".into(), score: 3248 },
        HighScore { name: "GAME".into(), score: 3000 },
    ]
}

fn load_highscores(data_dir: &Path) -> Vec<HighScore> {
    if let Ok(data) = fs::read_to_string(data_dir.join("highscores.lst")) {
        let mut v = Vec::new();
        for line in data.lines() {
            let mut it = line.splitn(2, '\t');
            let s = it.next().unwrap_or("");
            let n = it.next().unwrap_or("");
            if let Ok(sc) = s.parse::<u32>() {
                v.push(HighScore { name: n.chars().take(8).collect(), score: sc });
            }
        }
        if v.len() >= 5 {
            v.sort_by(|a, b| b.score.cmp(&a.score));
            v.truncate(5);
            return v;
        }
    }
    default_scores()
}

fn save_highscores(data_dir: &Path, v: &[HighScore]) {
    if fs::create_dir_all(data_dir).is_err() {
        return;
    }
    if let Ok(mut f) = fs::File::create(data_dir.join("highscores.lst")) {
        for h in v.iter().take(5) {
            let _ = writeln!(f, "{}\t{}", h.score, h.name);
        }
    }
}

#[derive(Clone, Copy)]
struct Options {
    music_volume: u8,
    sfx_volume: u8,
    music_muted: bool,
    sfx_muted: bool,
    start_level: usize,
    start_lives: i32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            music_volume: 100,
            sfx_volume: 100,
            music_muted: false,
            sfx_muted: false,
            start_level: 0,
            start_lives: 4,
        }
    }
}

fn load_options(data_dir: &Path) -> Options {
    let mut o = Options::default();
    if let Ok(data) = fs::read_to_string(data_dir.join("options.lst")) {
        for line in data.lines() {
            let Some((k, v)) = line.split_once('=') else { continue; };
            match k.trim() {
                "music_volume" => if let Ok(n) = v.trim().parse::<u8>() { o.music_volume = n.min(100); },
                "sfx_volume" => if let Ok(n) = v.trim().parse::<u8>() { o.sfx_volume = n.min(100); },
                "music_muted" => o.music_muted = v.trim() == "1",
                "sfx_muted" => o.sfx_muted = v.trim() == "1",
                "start_level" => if let Ok(n) = v.trim().parse::<usize>() { o.start_level = n.min(59); },
                "start_lives" => if let Ok(n) = v.trim().parse::<i32>() { o.start_lives = n.clamp(1, 10); },
                _ => {}
            }
        }
    }
    o
}

fn save_options(data_dir: &Path, o: &Options) {
    if fs::create_dir_all(data_dir).is_err() { return; }
    if let Ok(mut f) = fs::File::create(data_dir.join("options.lst")) {
        let _ = writeln!(f, "music_volume={}", o.music_volume);
        let _ = writeln!(f, "sfx_volume={}", o.sfx_volume);
        let _ = writeln!(f, "music_muted={}", if o.music_muted { 1 } else { 0 });
        let _ = writeln!(f, "sfx_muted={}", if o.sfx_muted { 1 } else { 0 });
        let _ = writeln!(f, "start_level={}", o.start_level);
        let _ = writeln!(f, "start_lives={}", o.start_lives);
    }
}

struct RawInput {
    mx: f32, // window pixels 0..960
    my: f32, // window pixels 0..720
    mouse_valid: bool,
    left_pressed: bool,
    right_pressed: bool,
    /// Logical canvas coordinates of this frame's left/right click event.
    left_click: Option<(f32, f32)>,
    right_click: Option<(f32, f32)>,
    ctrl_down: bool,
    ctrl_pressed: bool,
    space_pressed: bool,
    escape_pressed: bool,
    p_pressed: bool,
    s_pressed: bool,
    q_pressed: bool,
    f_pressed: bool,
    enter_pressed: bool,
    backspace_pressed: bool,
    left_arrow: bool,
    right_arrow: bool,
    up_arrow: bool,
    down_arrow: bool,
    left_arrow_pressed: bool,
    right_arrow_pressed: bool,
    up_arrow_pressed: bool,
    down_arrow_pressed: bool,
    any_key: bool,
    hex_keys: Vec<u8>,
    text_keys: Vec<u8>,
}

struct EdgeState {
    left: bool,
    right: bool,
    ctrl: bool,
}

#[derive(Clone, Copy)]
struct ContentRect {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

impl ContentRect {
    /// Letterbox the original 4:3 game display inside an arbitrarily sized
    /// resizable window.  Both 320x200 (VGA 4:3 output) and 320x240 screens use
    /// this same display aspect so resizing never stretches the picture.
    fn for_window(win_w: usize, win_h: usize) -> Self {
        if win_w == 0 || win_h == 0 {
            return Self { x: 0, y: 0, w: 1, h: 1 };
        }
        if win_w * ASPECT_DEN >= win_h * ASPECT_NUM {
            // Window is wider than 4:3: pillarbox left/right.
            let cw = ((win_h * ASPECT_NUM) / ASPECT_DEN).max(1).min(win_w);
            Self { x: (win_w - cw) / 2, y: 0, w: cw, h: win_h }
        } else {
            // Window is taller/narrower than 4:3: letterbox top/bottom.
            let ch = ((win_w * ASPECT_DEN) / ASPECT_NUM).max(1).min(win_h);
            Self { x: 0, y: (win_h - ch) / 2, w: win_w, h: ch }
        }
    }
}

struct Presenter {
    win_w: usize,
    win_h: usize,
    canvas_w: usize,
    canvas_h: usize,
    rect: ContentRect,
    xs: Vec<usize>,
    ys: Vec<usize>,
    /// One horizontally scaled copy of each canvas row (canvas_h x rect.w).
    /// Fullscreen repeats each source row many times, so scaling once per
    /// source row and then copying rows is far cheaper than scaling every
    /// destination pixel.
    row_cache: Vec<u32>,
    gpu: Option<GpuPresenter>,
    gpu_failed: bool,
    gpu_disabled: bool,
    shm: Option<X11Shm>,
    shm_failed: bool,
}

impl Presenter {
    fn new() -> Self {
        Self {
            win_w: 0, win_h: 0, canvas_w: 0, canvas_h: 0,
            rect: ContentRect { x: 0, y: 0, w: 1, h: 1 },
            xs: Vec::new(), ys: Vec::new(),
            row_cache: Vec::new(),
            gpu: None,
            gpu_failed: false,
            gpu_disabled: std::env::var_os("KE_NO_GPU").is_some(),
            shm: None,
            shm_failed: false,
        }
    }

    fn prepare(&mut self, win_w: usize, win_h: usize, canvas_w: usize, canvas_h: usize) {
        if self.win_w == win_w && self.win_h == win_h &&
           self.canvas_w == canvas_w && self.canvas_h == canvas_h {
            return;
        }
        self.win_w = win_w;
        self.win_h = win_h;
        self.canvas_w = canvas_w;
        self.canvas_h = canvas_h;
        self.rect = ContentRect::for_window(win_w, win_h);
        self.xs = (0..self.rect.w)
            .map(|dx| (dx * canvas_w / self.rect.w.max(1)).min(canvas_w.saturating_sub(1)))
            .collect();
        self.ys = (0..self.rect.h)
            .map(|dy| (dy * canvas_h / self.rect.h.max(1)).min(canvas_h.saturating_sub(1)))
            .collect();
        self.row_cache.resize(canvas_h * self.rect.w, 0);
    }

    fn present(&mut self, window: &mut Window, out: &mut Vec<u32>, canvas: &Canvas) {
        // The canvas dimensions are fixed per screen; if the screen changed
        // since prepare(), refresh the row/column maps first.
        if self.canvas_w != canvas.w || self.canvas_h != canvas.h {
            let (win_w, win_h) = window.get_size();
            self.prepare(win_w, win_h, canvas.w, canvas.h);
        }
        let rect = self.rect;

        // Best path: upload the small canvas as a texture and let the GPU
        // stretch it to the window.  No per-pixel CPU work at all.
        if !self.gpu_failed && !self.gpu_disabled {
            let gpu_ok = match self.gpu.as_mut() {
                Some(g) => g.ensure_size(self.win_w, self.win_h),
                None => {
                    self.gpu = GpuPresenter::new(window, self.win_w, self.win_h);
                    if self.gpu.is_none() {
                        self.gpu_failed = true;
                        false
                    } else {
                        true
                    }
                }
            };
            if gpu_ok {
                if let Some(g) = self.gpu.as_mut() {
                    g.present(
                        &canvas.pix,
                        canvas.w,
                        canvas.h,
                        (rect.x, rect.y, rect.w, rect.h),
                    );
                }
                window.update();
                return;
            }
        }

        let rw = rect.w;
        let cw = canvas.w;

        // Scale every source row once into the row cache.
        let ch = canvas.h;
        if self.row_cache.len() != ch * rw {
            self.row_cache.resize(ch * rw, 0);
        }
        let xs = &self.xs;
        for sy in 0..ch {
            let src_row = &canvas.pix[sy * cw..sy * cw + cw];
            let dst = &mut self.row_cache[sy * rw..(sy + 1) * rw];
            for (d, &sx) in dst.iter_mut().zip(xs.iter()) {
                *d = src_row[sx];
            }
        }

        // Rebuild the MIT-SHM image if the window size changed.
        if !self.shm_failed
            && (self.shm.is_none()
                || self.shm.as_ref().map_or(true, |s| s.w != self.win_w || s.h != self.win_h))
        {
            self.shm = X11Shm::new(window, self.win_w, self.win_h);
            if self.shm.is_none() {
                self.shm_failed = true;
            }
        }

        if let Some(shm) = self.shm.as_mut() {
            let stride = shm.stride();
            let buf = shm.pixels();
            let ys = &self.ys;
            let cache = &self.row_cache;
            for dy in 0..rect.h {
                let sy = ys[dy];
                let src = &cache[sy * rw..(sy + 1) * rw];
                let start = (rect.y + dy) * stride + rect.x;
                buf[start..start + rw].copy_from_slice(src);
            }
            shm.present();
            window.update();
        } else {
            // Fallback: minifb's own present path (XPutImage / other backends).
            let stride = self.win_w;
            let needed = self.win_h * stride;
            if out.len() != needed {
                out.resize(needed, 0);
            }
            out.fill(0); // letterbox bars
            let ys = &self.ys;
            let cache = &self.row_cache;
            for dy in 0..rect.h {
                let sy = ys[dy];
                let src = &cache[sy * rw..(sy + 1) * rw];
                let start = (rect.y + dy) * stride + rect.x;
                out[start..start + rw].copy_from_slice(src);
            }
            let _ = window.update_with_buffer(out, self.win_w, self.win_h);
        }
    }
}

fn read_raw(window: &Window, edges: &mut EdgeState, rect: &ContentRect, canvas_h: usize) -> RawInput {
    let kp = |k: Key| window.is_key_pressed(k, KeyRepeat::No);
    let kd = |k: Key| window.is_key_down(k);

    let (mx, my, mouse_valid) = match window.get_mouse_pos(MouseMode::Clamp) {
        Some((x, y)) => {
            // Map window coordinates through the letterboxed 4:3 content rect
            // into the active screen's logical 320x200/320x240 coordinates.
            let nx = ((x - rect.x as f32) / rect.w.max(1) as f32) * W as f32;
            let ny = ((y - rect.y as f32) / rect.h.max(1) as f32) * canvas_h as f32;
            (
                nx.clamp(0.0, (W as f32 - 0.001).max(0.0)),
                ny.clamp(0.0, (canvas_h as f32 - 0.001).max(0.0)),
                true,
            )
        }
        None => (0.0, 0.0, false),
    };
    let left_down = window.get_mouse_down(MouseButton::Left);
    let right_down = window.get_mouse_down(MouseButton::Right);
    let left_pressed = left_down && !edges.left;
    let right_pressed = right_down && !edges.right;
    let ctrl_down = kd(Key::LeftCtrl) || kd(Key::RightCtrl);
    let ctrl_pressed = ctrl_down && !edges.ctrl;
    edges.left = left_down;
    edges.right = right_down;
    edges.ctrl = ctrl_down;

    let mut hex_keys = Vec::new();
    let mut text_keys = Vec::new();
    let digit_keys = [
        (Key::Key0, b'0'), (Key::Key1, b'1'), (Key::Key2, b'2'), (Key::Key3, b'3'),
        (Key::Key4, b'4'), (Key::Key5, b'5'), (Key::Key6, b'6'), (Key::Key7, b'7'),
        (Key::Key8, b'8'), (Key::Key9, b'9'),
    ];
    for (k, c) in digit_keys {
        if kp(k) { hex_keys.push(c); text_keys.push(c); }
    }
    let letter_keys = [
        (Key::A, b'A'), (Key::B, b'B'), (Key::C, b'C'), (Key::D, b'D'), (Key::E, b'E'),
        (Key::F, b'F'), (Key::G, b'G'), (Key::H, b'H'), (Key::I, b'I'), (Key::J, b'J'),
        (Key::K, b'K'), (Key::L, b'L'), (Key::M, b'M'), (Key::N, b'N'), (Key::O, b'O'),
        (Key::P, b'P'), (Key::Q, b'Q'), (Key::R, b'R'), (Key::S, b'S'), (Key::T, b'T'),
        (Key::U, b'U'), (Key::V, b'V'), (Key::W, b'W'), (Key::X, b'X'), (Key::Y, b'Y'),
        (Key::Z, b'Z'),
    ];
    for (k, c) in letter_keys {
        if kp(k) {
            text_keys.push(c);
            if (b'A'..=b'F').contains(&c) { hex_keys.push(c); }
        }
    }

    let mut any_key = false;
    let mut all_keys: Vec<Key> = vec![
        Key::Space, Key::Enter, Key::Escape, Key::Backspace, Key::Left, Key::Right,
        Key::Up, Key::Down, Key::P, Key::S, Key::Key0, Key::Key1, Key::Key2,
        Key::Key3, Key::Key4, Key::Key5, Key::Key6, Key::Key7, Key::Key8, Key::Key9,
    ];
    for k in [Key::A, Key::B, Key::C, Key::D, Key::E, Key::G, Key::H, Key::I,
              Key::J, Key::K, Key::L, Key::M, Key::N, Key::O, Key::P, Key::Q, Key::R,
              Key::S, Key::T, Key::U, Key::V, Key::W, Key::X, Key::Y, Key::Z] {
        all_keys.push(k);
    }
    for k in all_keys {
        if kp(k) { any_key = true; }
    }
    if left_pressed || right_pressed { any_key = true; }

    RawInput {
        mx, my, mouse_valid,
        left_pressed, right_pressed,
        left_click: None,
        right_click: None,
        ctrl_down, ctrl_pressed,
        space_pressed: kp(Key::Space),
        escape_pressed: kp(Key::Escape),
        p_pressed: kp(Key::P),
        s_pressed: kp(Key::S),
        q_pressed: kp(Key::Q),
        f_pressed: kp(Key::F),
        enter_pressed: kp(Key::Enter) || kp(Key::NumPadEnter),
        backspace_pressed: kp(Key::Backspace),
        left_arrow: kd(Key::Left),
        right_arrow: kd(Key::Right),
        up_arrow: kd(Key::Up),
        down_arrow: kd(Key::Down),
        left_arrow_pressed: kp(Key::Left),
        right_arrow_pressed: kp(Key::Right),
        up_arrow_pressed: kp(Key::Up),
        down_arrow_pressed: kp(Key::Down),
        any_key,
        hex_keys,
        text_keys,
    }
}

/// Original menu mouse-ball animation script at 0x45340 (90 one-frame sprites,
/// terminator jumps back to entry 0).  Drawn at the mouse position by
/// FUN_000138fc when mouse_y < 199.
const MENU_MOUSE_BALL: [usize; 90] = [
    15,14,13,12,11,10,9,8,7,6,5,4,3,2,1,2,3,4,5,6,7,8,9,10,11,12,13,14,
    15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,30,29,28,27,26,25,
    24,23,22,21,20,19,18,17,16,15,32,33,34,35,36,37,38,39,40,41,42,43,44,
    45,46,45,44,43,42,41,40,39,38,37,36,35,34,33,32,
];

/// Original menu button hit rectangles at 0x47248: (x1, x2, y1, y2), tested
/// strictly: x1 < mouse_x < x2 && y1 < mouse_y < y2.
const MENU_BUTTON_RECTS: [(f32, f32, f32, f32); 4] = [
    (91.0, 222.0, 70.0, 93.0),   // PLAY
    (91.0, 222.0, 111.0, 134.0), // SCORES
    (91.0, 222.0, 151.0, 174.0), // INFO
    (91.0, 222.0, 191.0, 214.0), // ABOUT
];

fn tinted_menu_palette(base: &assets::Palette, tint: (u32, u32, u32)) -> assets::Palette {
    let mut colors = base.colors;
    // Menu font glyphs use palette entries 176..=191 with a green brightness
    // ramp. Re-tint only those entries so all four redrawn menu labels share
    // the same typeface while keeping the original pill colour themes.
    for idx in 176..=191usize {
        let c = base.colors[idx];
        let shade = ((c >> 8) & 0xff).max(1);
        let r = (tint.0 * shade / 255).min(255);
        let g = (tint.1 * shade / 255).min(255);
        let b = (tint.2 * shade / 255).min(255);
        colors[idx] = (r << 16) | (g << 8) | b;
    }
    assets::Palette::from_colors(colors)
}

fn draw_scaled_label(canvas: &mut Canvas, assets: &Assets, text: &str, center_x: i32, top_y: i32, scale: i32, pal: &assets::Palette) {
    let glyphs: Vec<usize> = text.bytes().filter_map(render::menu_glyph).collect();
    if glyphs.is_empty() { return; }
    let spacing = 2; // scaled pixel gap between glyphs
    let mut total = 0i32;
    for (i, &g) in glyphs.iter().enumerate() {
        let w = assets.menu.get(g).map(|sp| sp.w as i32).unwrap_or(0) * scale;
        total += w;
        if i + 1 < glyphs.len() { total += spacing; }
    }
    let mut x = center_x - total / 2;
    for &g in &glyphs {
        canvas.draw_sprite_scaled_raw(&assets.menu, g, x, top_y, &pal, scale);
        let w = assets.menu.get(g).map(|sp| sp.w as i32).unwrap_or(0) * scale;
        x += w + spacing;
    }
}

fn draw_menu(canvas: &mut Canvas, assets: &Assets, frame: u64, code_entry: bool, code_buf: &str, msg: &str, last_code: Option<&str>, score_exp_cheat: bool, mouse_x: f32, mouse_y: f32, mouse_valid: bool, mouse_ball_step: usize) {
    canvas.clear(0);
    canvas.draw_screen_top(&assets.scr_menu);

    // Menu redesign: repaint the four baked pill labels and draw them with one
    // consistent scaled font. The pill colour themes are preserved by tinting
    // the menu-font palette ramp (pink/blue/teal/green).
    let label_pal_play = tinted_menu_palette(&assets.pal_menu_text, (255, 120, 255));
    let label_pal_scores = tinted_menu_palette(&assets.pal_menu_text, (200, 200, 255));
    let label_pal_info = tinted_menu_palette(&assets.pal_menu_text, (150, 200, 190));
    let labels: [(i32, &str, &assets::Palette); 4] = [
        (70, "PLAY", &label_pal_play),
        (111, "SCORES", &label_pal_scores),
        (151, "INFO", &label_pal_info),
        (190, "SETUP", &assets.pal_menu_text),
    ];
    for (rect_y, text, pal) in labels {
        canvas.fill_rect(110, rect_y, 94, 17, 0x000000);
        draw_scaled_label(canvas, assets, text, 157, rect_y + 1, 2, pal);
    }

    // Original FUN_000138fc draws the animated mouse ball (sprites 1..46 from
    // KE_MENU.BOB, duration 1 frame each) while y < 199 because the original
    // gameplay screens are 320x200. The full-version menu is 320x240 and the
    // port's SETUP button/footer live below y=199, so the OS cursor must not
    // vanish there: draw the in-game pointer over the whole 240-line canvas.
    if mouse_valid && mouse_y < 240.0 {
        let sp_num = MENU_MOUSE_BALL[mouse_ball_step % MENU_MOUSE_BALL.len()];
        canvas.draw_sprite(&assets.menu, sp_num, mouse_x.round() as i32, mouse_y.round() as i32, &assets.pal_menubob);
    }

    let pal = &assets.pal_menu_text;
    let cfg = TextCfg { spacing: 1, line_height: 3, proportional: true };
    let version = "Unofficial Rust Port 0.3 60 levels";
    let vw = measure_line(&assets.menu, render::menu_glyph, cfg, version);
    draw_text(canvas, &assets.menu, render::menu_glyph, pal, cfg,
              (W as i32 - vw) / 2, 62, 0, version);

    if code_entry {
        let l1 = "Enter your code.";
        let w1 = measure_line(&assets.menu, render::menu_glyph, cfg, l1);
        draw_text(canvas, &assets.menu, render::menu_glyph, pal, cfg,
                  (W as i32 - w1) / 2, 230, 0, l1);
        let shown = if code_buf.is_empty() { "XXXX".to_string() } else { format!("{:4}", code_buf) };
        let w2 = measure_line(&assets.menu, render::menu_glyph, cfg, &shown);
        draw_text(canvas, &assets.menu, render::menu_glyph, pal, cfg,
                  (W as i32 - w2) / 2, 239, 0, &shown);
    } else if !msg.is_empty() {
        let w = measure_line(&assets.menu, render::menu_glyph, cfg, msg);
        draw_text(canvas, &assets.menu, render::menu_glyph, pal, cfg,
                  (W as i32 - w).max(0) / 2, 230, 0, msg);
    } else {
        let pair = match (frame / 180) % 3 {
            0 => "Unofficial Rust Port\nof Krypton Egg.",
            1 => "Original Game and Ideas by\nAlexandre Kral.",
            _ => "Fan port source license\nGPL 3.0 or later.",
        };
        let mut y = 226;
        for line in pair.split('\n') {
            let w = measure_line(&assets.menu, render::menu_glyph, cfg, line);
            draw_text(canvas, &assets.menu, render::menu_glyph, pal, cfg,
                      (W as i32 - w) / 2, y, 0, line);
            y += 11;
        }
        if let Some(lc) = last_code {
            let s = format!("Your last code is {}", lc);
            let w = measure_line(&assets.menu, render::menu_glyph, cfg, &s);
            draw_text(canvas, &assets.menu, render::menu_glyph, pal, cfg,
                      (W as i32 - w) / 2, 236, 0, &s);
        }
    }
    let _ = score_exp_cheat;
}

fn draw_scores(canvas: &mut Canvas, assets: &Assets, scores: &[HighScore], title: &str, footer: Option<&str>) {
    canvas.clear(0);
    canvas.draw_screen_top(&assets.scr_score);
    let cfg = TextCfg { spacing: 17, line_height: 23, proportional: false };
    // Original uses padded strings drawn at x=8 (title at y=16, footer at y=174).
    draw_text(canvas, &assets.font, render::score_glyph, &assets.pal_score, cfg,
              8, 16, 0, title);
    for (i, h) in scores.iter().take(5).enumerate() {
        let y = 50 + i as i32 * 23;
        let rank = format!("{}.", i + 1);
        draw_text(canvas, &assets.font, render::score_glyph, &assets.pal_score, cfg, 14, y, 0, &rank);
        let name = h.name.to_uppercase();
        draw_text(canvas, &assets.font, render::score_glyph, &assets.pal_score, cfg, 51, y, 0, &name);
        let sc = format!("{}", h.score);
        let sx = 210 + (6 - sc.len() as i32) * 17;
        draw_text(canvas, &assets.font, render::score_glyph, &assets.pal_score, cfg, sx, y, 0, &sc);
    }
    if let Some(f) = footer {
        draw_text(canvas, &assets.font, render::score_glyph, &assets.pal_score, cfg,
                  8, 174, 0, f);
    }
}

const INFO_BODIES: [&str; 4] = [
    "         HOW TO PLAY

LEFT BUTTON..TO RELEASE THE BALL
SPACE KEY....TO RELEASE THE BALL
RIGHT BUTTON.TO SHOOT
CONTROL KEY..TO SHOOT
KEY ESCAPE...TO KILL THE RACKET
KEY   P......TO PAUSE THE GAME

 IF YOU MOVE THE RACKET WHILE 
RECEIVING THE BALL YOU CREATE A 
SLIDE EFFECT 
                   PAGE 1 OF 4
",
    "
         THE ENEMIES
  THE ENEMIES ARRIVE ON SCREEN
TROUGH THE UPPER DOOR. YOU CAN
TOUCH MOST OF THEM. THE ONLY ONE
THAT CAN KILL YOU IF YOU HAVE NO
SHIELD IS THE PICUS VULGARUS.

         THE SHIELDS
TO HAVE SHIELDS CATCH THE SPELLS
A STAR ON YOUR RACKET INDICATES
THAT YOU POSSESS SOME SHIELDS.
                   PAGE 2 OF 4
",
    "
IF YOU WANT TO ADJUST THE MOUSE
SPEED KEEP PUSHING THE CONTROL 
KEY AND CLICK MANY TIMES THE...
..LEFT MOUSE BUTTON TO SLOW DOWN
..RIGHT MOUSE BUTTON TO SPEED UP

    IN THE HIGHSCORE SCREEN

    IF YOU ARE IN THE TOP 5
YOU CAN ENTER YOUR NAME WITH
      THE KEYBOARD
                   PAGE 3 OF 4
",
    "           PROGRAMMING

 ALEXANDRE KRAL  1988  AMIGA ST
    XAVIER KRAL  1995     PC

 GRAPHIC ARTIST       BLACK RAY
                  KRAL BROTHERS
               PHILIPPE GEURTEN

 SOUND SCULPTOR    RYO INNAGAKI
               PHILIPPE DENEYER

                   PAGE 4 OF 4
",
];

const ENDING_BODIES: [&str; 5] = [
    "
          YOU MADE IT


   THROUGH EVERY LEVEL
     AND EVERY BOSS.


 WHAT A JOURNEY IT WAS.

                   PAGE 1 OF 5
",
    "
          YOU DID IT


      CONGRATULATIONS

   THE FINAL LEVEL IS CLEARED
    AND THE GAME IS COMPLETE

     THANK YOU FOR PLAYING

                   PAGE 2 OF 5
",
    "
   THANKS FOR EXPLORING
      THIS RUST PORT

   THE ORIGINAL GAME WAS
   CREATED BY C2V IN 1994

   THIS PORT IS AN
   UNOFFICIAL FAN PROJECT

                   PAGE 3 OF 5
",
    "
     WE HOPE YOU ENJOYED
        THIS PORT

   ORIGINAL ART, MUSIC AND
   LEVELS BELONG TO THEIR
   RESPECTIVE COPYRIGHT
   HOLDERS.

   NO ORIGINAL GAME DATA IS
   INCLUDED IN THIS REPOSITORY.
                   PAGE 4 OF 5
",
    "
     EVERYTHING HAS AN END
      EVEN THE END ITSELF

   THANK YOU FOR PLAYING

   ORIGINAL GAME AND IDEAS
        ALEXANDRE KRAL

   PC PROGRAMMING
        XAVIER KRAL

                   PAGE 5 OF 5
",
];

fn draw_info_page(canvas: &mut Canvas, assets: &Assets, page: usize, body: &str) {
    canvas.clear(0);
    canvas.draw_screen_top(&assets.scr_info);
    let hcfg = TextCfg { spacing: 17, line_height: 23, proportional: false };
    draw_text(canvas, &assets.infos, render::info_glyph, &assets.pal_infos, hcfg,
              67, 22, 0, "KRYPTON EGG");
    let bcfg = TextCfg { spacing: 10, line_height: 13, proportional: false };
    let mut y = 42;
    let mut first = true;
    for line in body.split('\n') {
        let x = if first { 11 } else { 4 };
        first = false;
        if !line.is_empty() {
            draw_text(canvas, &assets.infos, render::info_glyph, &assets.pal_infos, bcfg,
                      x, y, 0, line);
        }
        y += 13;
    }
    let _ = page;
}

fn draw_end_page(canvas: &mut Canvas, assets: &Assets, page: usize) {
    draw_info_page(canvas, assets, page, ENDING_BODIES[page.min(4)]);
}

fn draw_info(canvas: &mut Canvas, assets: &Assets, page: usize) {
    let last = INFO_BODIES.len() - 1;
    let p = page.min(last);
    draw_info_page(canvas, assets, p, INFO_BODIES[p]);
}

const OPTION_ROWS: usize = 6;
// Nominal draw_text y (glyphs are 8 px tall with dy = -8, so they occupy y-8..y).
const OPTION_ROW_Y: i32 = 60;
const OPTION_ROW_STEP: i32 = 27;
const OPTION_MINUS_X: i32 = 136;
const OPTION_PLUS_X: i32 = 204;
const OPTION_TOGGLE_X: i32 = 150;
const OPTION_BOX_Y_OFF: i32 = -12;
const OPTION_BOX_W: i32 = 20;
const OPTION_BOX_H: i32 = 15;
const OPTION_TOGGLE_W: i32 = 56;
const OPTION_BACK_X: i32 = 112;
const OPTION_BACK_Y: i32 = 214;
const OPTION_BACK_W: i32 = 96;
const OPTION_BACK_H: i32 = 20;

fn draw_option_box(canvas: &mut Canvas, x: i32, y: i32, w: i32, h: i32) {
    canvas.fill_rect(x, y, w, h, 0x000000);
    canvas.fill_rect(x, y, w, 1, 0xffffff);
    canvas.fill_rect(x, y + h - 1, w, 1, 0xffffff);
    canvas.fill_rect(x, y, 1, h, 0xffffff);
    canvas.fill_rect(x + w - 1, y, 1, h, 0xffffff);
}

fn draw_options(canvas: &mut Canvas, assets: &Assets, opts: &Options, selected: usize) {
    canvas.clear(0);
    canvas.draw_screen_top(&assets.scr_order);
    let pal = &assets.pal_order_text;
    let cfg = TextCfg { spacing: 1, line_height: 3, proportional: true };

    let title = "OPTIONS";
    let tw = measure_line(&assets.menu, render::menu_glyph, cfg, title);
    draw_text(canvas, &assets.menu, render::menu_glyph, pal, cfg,
              (W as i32 - tw).max(0) / 2, 16, 0, title);

    let labels = [
        "MUSIC VOLUME", "SFX VOLUME", "MUSIC MUTE", "SFX MUTE",
        "START LEVEL", "START LIVES",
    ];
    for i in 0..OPTION_ROWS {
        let y = OPTION_ROW_Y + i as i32 * OPTION_ROW_STEP;
        draw_text(canvas, &assets.menu, render::menu_glyph, pal, cfg, 14, y, 0, labels[i]);

        if i == selected {
            let (ox, oy, ow, oh) = (8, y - 15, 304, 20);
            canvas.fill_rect(ox, oy, ow, 1, 0xffffff);
            canvas.fill_rect(ox, oy + oh - 1, ow, 1, 0xffffff);
            canvas.fill_rect(ox, oy, 1, oh, 0xffffff);
            canvas.fill_rect(ox + ow - 1, oy, 1, oh, 0xffffff);
        }

        let by = y + OPTION_BOX_Y_OFF;
        if i < 2 || i >= 4 {
            draw_option_box(canvas, OPTION_MINUS_X, by, OPTION_BOX_W, OPTION_BOX_H);
            canvas.fill_rect(OPTION_MINUS_X + 4, y - 6, 12, 2, 0xffffff);
            draw_option_box(canvas, OPTION_PLUS_X, by, OPTION_BOX_W, OPTION_BOX_H);
            canvas.fill_rect(OPTION_PLUS_X + 4, y - 6, 12, 2, 0xffffff);
            canvas.fill_rect(OPTION_PLUS_X + 9, y - 10, 2, 10, 0xffffff);
            let text = match i {
                0 => format!("{}", opts.music_volume),
                1 => format!("{}", opts.sfx_volume),
                4 => format!("{:02}", opts.start_level + 1),
                _ => format!("{:02}", opts.start_lives),
            };
            let tw = measure_line(&assets.menu, render::menu_glyph, cfg, &text);
            let center = (OPTION_MINUS_X + OPTION_BOX_W + OPTION_PLUS_X) / 2;
            draw_text(canvas, &assets.menu, render::menu_glyph, pal, cfg,
                      center - tw / 2, y, 0, &text);
        } else {
            draw_option_box(canvas, OPTION_TOGGLE_X, by, OPTION_TOGGLE_W, OPTION_BOX_H);
            let muted = if i == 2 { opts.music_muted } else { opts.sfx_muted };
            let text = if muted { "ON" } else { "OFF" };
            let tw = measure_line(&assets.menu, render::menu_glyph, cfg, text);
            let center = OPTION_TOGGLE_X + OPTION_TOGGLE_W / 2;
            draw_text(canvas, &assets.menu, render::menu_glyph, pal, cfg,
                      center - tw / 2, y, 0, text);
        }
    }

    draw_option_box(canvas, OPTION_BACK_X, OPTION_BACK_Y, OPTION_BACK_W, OPTION_BACK_H);
    let footer = "ESC BACK";
    let fw = measure_line(&assets.menu, render::menu_glyph, cfg, footer);
    draw_text(canvas, &assets.menu, render::menu_glyph, pal, cfg,
              (W as i32 - fw).max(0) / 2, 229, 0, footer);
}

fn options_adjust(row: usize, delta: i32, opts: &mut Options, audio: &mut AudioSys, data_dir: &Path) {
    match row {
        0 => {
            let v = (opts.music_volume as i32 + delta * 10).clamp(0, 100) as u8;
            if v != opts.music_volume {
                opts.music_volume = v;
                audio.set_music_volume(v);
                save_options(data_dir, opts);
            }
        }
        1 => {
            let v = (opts.sfx_volume as i32 + delta * 10).clamp(0, 100) as u8;
            if v != opts.sfx_volume {
                opts.sfx_volume = v;
                audio.set_sfx_volume(v);
                save_options(data_dir, opts);
            }
        }
        2 => {
            opts.music_muted = !opts.music_muted;
            audio.set_music_muted(opts.music_muted);
            save_options(data_dir, opts);
        }
        3 => {
            opts.sfx_muted = !opts.sfx_muted;
            audio.set_sfx_muted(opts.sfx_muted);
            save_options(data_dir, opts);
        }
        4 => {
            let v = (opts.start_level as i32 + delta).clamp(0, 59) as usize;
            if v != opts.start_level {
                opts.start_level = v;
                save_options(data_dir, opts);
            }
        }
        5 => {
            let v = (opts.start_lives + delta).clamp(1, 10);
            if v != opts.start_lives {
                opts.start_lives = v;
                save_options(data_dir, opts);
            }
        }
        _ => {}
    }
}

fn draw_name_entry(canvas: &mut Canvas, assets: &Assets, name: &str, score: u32) {
    draw_scores(canvas, assets, &[], "   Hall Of Fame", None);
    let cfg = TextCfg { spacing: 17, line_height: 23, proportional: false };
    let t1 = "ENTER YOUR NAME";
    let w1 = t1.len() as i32 * 17;
    draw_text(canvas, &assets.font, render::score_glyph, &assets.pal_score, cfg,
              (W as i32 - w1).max(0) / 2, 100, 0, t1);
    let padded = format!("{:<8}", name.to_uppercase());
    let w2 = 8 * 17;
    draw_text(canvas, &assets.font, render::score_glyph, &assets.pal_score, cfg,
              (W as i32 - w2) / 2, 124, 0, &padded);
    // cursor
    let cx = (W as i32 - w2) / 2 + name.len().min(8) as i32 * 17;
    canvas.fill_rect(cx, 141, 12, 2, 0xffffff);
    let sc = format!("{}", score);
    let sw = sc.len() as i32 * 17;
    draw_text(canvas, &assets.font, render::score_glyph, &assets.pal_score, cfg,
              (W as i32 - sw) / 2, 160, 0, &sc);
}

fn game_input(raw: &RawInput) -> GameInput {
    let (mx, my) = if raw.mouse_valid { (raw.mx, raw.my) } else { (0.0, 0.0) };
    GameInput {
        mouse_x: mx, mouse_y: my, mouse_valid: raw.mouse_valid,
        left_pressed: raw.left_pressed,
        right_pressed: raw.right_pressed,
        ctrl_pressed: raw.ctrl_pressed,
        space_pressed: raw.space_pressed,
        escape_pressed: raw.escape_pressed, p_pressed: raw.p_pressed,
        left_arrow: raw.left_arrow, right_arrow: raw.right_arrow,
        up_arrow: raw.up_arrow, down_arrow: raw.down_arrow,
    }
}

fn make_game(assets: &Assets, start_level: usize, start_lives: i32, cheat_horde: bool, cheat_boss: bool, start_boss6: bool, highscore: u32) -> Game {
    let env_level_override = std::env::var("KE_LEVEL").ok().and_then(|s| s.parse::<usize>().ok());
    let lvl = env_level_override.unwrap_or(start_level);
    let mut g = Game::new_with_lives(assets, lvl, start_lives, highscore);
    g.enable_level_intro();
    // load_level queued the racket-spawn sound before the intro was enabled;
    // intro completion emits it once at the actual materialization.
    let _ = g.drain_sfx();
    g.horde_disabled = cheat_horde;
    g.boss_disabled = cheat_boss;
    if start_boss6 && env_level_override.is_none() {
        // Hidden bonus boss reachable from checkpoint-group-6 codes: the
        // original clamps level counter 60 to 59 and selects boss 6; after
        // its defeat the normal counter then loads the final level (59).
        g.level_index = 58;
        g.debug_start_boss(assets, 6);
    }
    if let Ok(h) = std::env::var("KE_HORDE") {
        if let Ok(n) = h.parse::<usize>() { g.debug_start_horde(assets, n.max(1)); }
    }
    if let Ok(b) = std::env::var("KE_BOSS") {
        if let Ok(n) = b.parse::<usize>() { g.debug_start_boss(assets, n.max(1)); }
    }
    g
}

enum Screen {
    Title { t: u32 },
    Menu { code_entry: bool, code_buf: String, msg: String, msg_timer: u32 },
    Scores,
    Info { page: usize, timer: u32 },
    Options { selected: usize, hold: i32 },
    Game(Game),
    Ending { page: usize, timer: u32, score: u32 },
    NameEntry { name: String, score: u32 },
}

/// Build the window icon at runtime from the game's own assets (KE.RSC):
/// the boss-head sprite (KE_MONST.BOB #27) inside a gold pill frame like the
/// menu buttons, coloured with the KE_MONST.GIF screen palette (green face,
/// pink mouth) as the game's boss screen renders it.
fn make_window_icon(assets: &Assets) -> Vec<u64> {
    const N: usize = 128;
    fn in_round_rect(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> bool {
        if px < x0 || px >= x1 || py < y0 || py >= y1 {
            return false;
        }
        let cx = px.clamp(x0 + r, x1 - r);
        let cy = py.clamp(y0 + r, y1 - r);
        (px - cx) * (px - cx) + (py - cy) * (py - cy) <= r * r
    }

    let mut canvas = vec![0u32; N * N]; // 0xAARRGGBB, 0 = transparent
    for y in 0..N {
        for x in 0..N {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            if in_round_rect(px, py, 0.0, 0.0, N as f32, N as f32, 20.0) {
                canvas[y * N + x] = 0xFFFF_CB00; // gold pill border
            }
            if in_round_rect(px, py, 5.0, 5.0, (N - 5) as f32, (N - 5) as f32, 15.0) {
                let t = (1.0 - (py - 64.0).abs() / 64.0).clamp(0.0, 1.0);
                let r = (4.0 + 14.0 * t) as u32;
                let g = (4.0 + 10.0 * t) as u32;
                let b = (10.0 + 28.0 * t) as u32;
                canvas[y * N + x] = 0xFF00_0000 | (r << 16) | (g << 8) | b;
            }
        }
    }

    if let Some(sp) = assets.monst.get(27) {
        let sc = 3usize;
        let w = sp.w as usize;
        let h = sp.h as usize;
        let x0 = (N - w * sc) / 2;
        let y0 = (N - h * sc) / 2;
        for sy in 0..h {
            for sx in 0..w {
                let v = sp.pix[sy * w + sx];
                if v == 0xFFFF {
                    continue;
                }
                let rgb = assets.pal_monst.colors[(v as usize) & 0xff] & 0x00FF_FFFF;
                for dy in 0..sc {
                    for dx in 0..sc {
                        let x = x0 + sx * sc + dx;
                        let y = y0 + sy * sc + dy;
                        if x < N && y < N {
                            canvas[y * N + x] = 0xFF00_0000 | rgb;
                        }
                    }
                }
            }
        }
    }

    let sizes = [128usize, 64, 48, 32, 16];
    let mut out: Vec<u64> = Vec::new();
    for &size in &sizes {
        out.push(size as u64);
        out.push(size as u64);
        for y in 0..size {
            let sy = y * N / size;
            for x in 0..size {
                let sx = x * N / size;
                out.push(canvas[sy * N + sx] as u64);
            }
        }
    }
    out
}

fn create_window() -> Window {
    let opts = WindowOptions { resize: true, ..WindowOptions::default() };
    #[cfg(target_os = "linux")]
    {
        // Prefer X11/XWayland when DISPLAY is available so XGrabPointer pointer
        // capture can confine the mouse.  If X11 creation fails, restore the
        // Wayland environment and fall back to minifb's native Wayland backend.
        let wayland_env = std::env::var_os("WAYLAND_DISPLAY");
        if std::env::var_os("DISPLAY").is_some() && wayland_env.is_some() {
            std::env::remove_var("WAYLAND_DISPLAY");
            if let Ok(w) = Window::new("Krypton Egg (Rust)", INITIAL_W, INITIAL_H, opts) {
                return w;
            }
            if let Some(v) = wayland_env {
                std::env::set_var("WAYLAND_DISPLAY", v);
            }
        }
    }
    Window::new("Krypton Egg (Rust)", INITIAL_W, INITIAL_H, opts)
        .expect("window")
}

fn usage() {
    println!("krypton-egg-rs {}", env!("CARGO_PKG_VERSION"));
    println!("Unofficial Rust reimplementation of Krypton Egg (1994).");
    println!();
    println!("USAGE:");
    println!("    krypton-egg-rs [OPTIONS]");
    println!();
    println!("OPTIONS:");
    println!("    --rsc <PATH>       Path to KE.RSC from a legal copy of Krypton Egg");
    println!("    --data-dir <DIR>   Directory for highscores");
    println!("    -h, --help         Show this help");
    println!("    -V, --version      Show version");
    println!();
    println!("ENVIRONMENT:");
    println!("    KE_RSC             Path to KE.RSC");
    println!("    KE_DATA_DIR        Highscore/data directory");
    println!();
    println!("This program does not include original game assets. You must supply");
    println!("KE.RSC from a legally obtained copy of the original game.");
}

fn default_data_dir() -> PathBuf {
    if let Ok(p) = std::env::var("KE_DATA_DIR") {
        if !p.is_empty() { return PathBuf::from(p); }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(a) = std::env::var("APPDATA") {
            if !a.is_empty() { return PathBuf::from(a).join("krypton-egg-rs"); }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(h) = std::env::var("HOME") {
            if !h.is_empty() {
                return PathBuf::from(h).join("Library").join("Application Support").join("krypton-egg-rs");
            }
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Ok(x) = std::env::var("XDG_DATA_HOME") {
            if !x.is_empty() { return PathBuf::from(x).join("krypton-egg-rs"); }
        }
        if let Ok(h) = std::env::var("HOME") {
            if !h.is_empty() { return PathBuf::from(h).join(".local/share/krypton-egg-rs"); }
        }
    }
    PathBuf::from(".")
}

fn resolve_rsc(explicit: Option<PathBuf>) -> Result<PathBuf, String> {
    if let Some(p) = explicit {
        if p.is_file() { return Ok(p); }
        return Err(format!("KE.RSC not found at {}", p.display()));
    }
    if let Ok(p) = std::env::var("KE_RSC") {
        if !p.is_empty() {
            let path = PathBuf::from(p);
            if path.is_file() { return Ok(path); }
            return Err(format!("KE_RSC points to a missing file: {}", path.display()));
        }
    }
    let mut candidates: Vec<PathBuf> = vec![PathBuf::from("KE.RSC")];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("KE.RSC"));
        }
    }
    candidates.push(default_data_dir().join("KE.RSC"));
    #[cfg(target_os = "linux")]
    {
        if let Ok(x) = std::env::var("XDG_DATA_HOME") {
            if !x.is_empty() {
                candidates.push(PathBuf::from(x).join("krypton-egg").join("KE.RSC"));
            }
        }
        if let Ok(h) = std::env::var("HOME") {
            if !h.is_empty() {
                candidates.push(PathBuf::from(h).join(".local/share/krypton-egg/KE.RSC"));
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(h) = std::env::var("HOME") {
            if !h.is_empty() {
                candidates.push(PathBuf::from(h).join("Library/Application Support/krypton-egg/KE.RSC"));
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(a) = std::env::var("APPDATA") {
            if !a.is_empty() {
                candidates.push(PathBuf::from(a).join("krypton-egg").join("KE.RSC"));
            }
        }
    }
    for candidate in &candidates {
        if candidate.is_file() { return Ok(candidate.clone()); }
    }
    Err("KE.RSC was not found.\n\n\
This project does not include the original game assets. Obtain a legal copy of\n\
Krypton Egg (1994) and pass its KE.RSC file explicitly:\n\n\
    krypton-egg-rs --rsc /path/to/KE.RSC\n\n\
You can also set KE_RSC=/path/to/KE.RSC or place KE.RSC next to the executable\n\
or in the game's user data directory.".to_string())
}

struct RunConfig {
    rsc: Option<PathBuf>,
    data_dir: PathBuf,
}

fn parse_args() -> Result<Option<RunConfig>, String> {
    let mut rsc: Option<PathBuf> = None;
    let mut data_dir: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                usage();
                return Ok(None);
            }
            "--version" | "-V" => {
                println!("krypton-egg-rs {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "--rsc" => {
                let v = args.next().ok_or("--rsc requires a path argument")?;
                rsc = Some(PathBuf::from(v));
            }
            "--data-dir" => {
                let v = args.next().ok_or("--data-dir requires a directory argument")?;
                data_dir = Some(PathBuf::from(v));
            }
            a if a.starts_with("--rsc=") => {
                rsc = Some(PathBuf::from(&a[6..]));
            }
            a if a.starts_with("--data-dir=") => {
                data_dir = Some(PathBuf::from(&a[11..]));
            }
            a if a.starts_with('-') => {
                return Err(format!("unknown option '{}' (try --help)", a));
            }
            a => {
                if rsc.is_some() {
                    return Err(format!("unexpected extra argument '{}' (try --help)", a));
                }
                rsc = Some(PathBuf::from(a));
            }
        }
    }
    Ok(Some(RunConfig {
        rsc,
        data_dir: data_dir.unwrap_or_else(default_data_dir),
    }))
}

fn main() {
    if let Err(e) = run() {
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let Some(cfg) = parse_args()? else { return Ok(()); };
    let rsc_path = resolve_rsc(cfg.rsc)?;
    let assets = Assets::from_rsc(&rsc_path)
        .map_err(|e| format!("failed to load {}: {}", rsc_path.display(), e))?;
    let mut audio = AudioSys::new(&assets);
    let opts = load_options(&cfg.data_dir);
    audio.set_music_volume(opts.music_volume);
    audio.set_sfx_volume(opts.sfx_volume);
    audio.set_music_muted(opts.music_muted);
    audio.set_sfx_muted(opts.sfx_muted);
    let highs = load_highscores(&cfg.data_dir);
    run_game(assets, audio, cfg.data_dir, highs, opts)
}

fn run_game(assets: Assets, mut audio: AudioSys, data_dir: PathBuf, mut highs: Vec<HighScore>, mut opts: Options) -> Result<(), String> {

        let mut window = create_window();
        let icon = make_window_icon(&assets);
        window.set_icon(Icon::Buffer(icon.as_ptr(), icon.len() as u32));
        set_wm_class(&window, "krypton-egg", "krypton-egg");
        window.set_target_fps(70);
        let mut out: Vec<u32> = Vec::new();
        let mut presenter = Presenter::new();
        let mut mouse_grab = MouseGrab::new(&window);
        let mut fullscreen = Fullscreen::new(&window);
        let mut cursor_hidden = false;
        let mut edges = EdgeState { left: false, right: false, ctrl: false };

        let mut screen = Screen::Title { t: 0 };
        let mut frame: u64 = 0;
        let mut game_jingle_level: Option<usize> = None;
        let mut game_jingle_active = false;
        let mut cheat_horde = false;
        let mut cheat_boss = false;
        let mut start_boss6 = false;
        let mut last_code: Option<String> = None;
        let mut quit = false;
        let mut menu_ball_step: usize = 0;
        let mut was_menu = false;
        let mut game_clock: Option<Instant> = None;
        let profile = std::env::var_os("KE_PROFILE").is_some();
        let mut prof_last = Instant::now();
        let mut prof_frames = 0u32;
        let mut prof_sum = 0f64;
        let mut prof_max = 0f64;
        let mut prof_slow = 0u32;

        while window.is_open() && !quit {
            frame += 1;
            let (win_w, win_h) = window.get_size();
            if !matches!(screen, Screen::Game(_)) {
                game_clock = None;
            }
            let in_menu = matches!(screen, Screen::Menu { .. });
            if in_menu && !was_menu { menu_ball_step = 0; }
            was_menu = in_menu;
            let canvas_h = match screen {
                Screen::Menu { .. } | Screen::Options { .. } => 240,
                _ => 200,
            };
            presenter.prepare(win_w, win_h, W, canvas_h);
            let active = window.is_active();
            if let Some(grab) = mouse_grab.as_mut() {
                grab.sync(active);
            }
            // Original DOS game draws its own custom mouse ball in the menu and
            // hides the OS pointer on every screen; restore it only when the window
            // loses focus so the desktop remains usable.
            let want_hidden = active && !matches!(&screen, Screen::Options { .. });
            if want_hidden != cursor_hidden {
                window.set_cursor_visibility(!want_hidden);
                cursor_hidden = want_hidden;
            }
            let mut raw = read_raw(&window, &mut edges, &presenter.rect, canvas_h);

            // Mouse buttons: prefer ButtonPress events from our private X11
            // connection (window pixels -> logical canvas coordinates) so fast
            // clicks shorter than a frame are not dropped.  Fall back to
            // minifb's polled state when no event connection is available.
            let (left_ev, right_ev) = match mouse_grab.as_mut() {
                Some(g) => g.poll_clicks(),
                None => (None, None),
            };
            let rect = presenter.rect;
            let map_click = |p: (f32, f32)| -> (f32, f32) {
                let nx = ((p.0 - rect.x as f32) / rect.w.max(1) as f32) * W as f32;
                let ny = ((p.1 - rect.y as f32) / rect.h.max(1) as f32) * canvas_h as f32;
                (
                    nx.clamp(0.0, (W as f32 - 0.001).max(0.0)),
                    ny.clamp(0.0, (canvas_h as f32 - 0.001).max(0.0)),
                )
            };
            if mouse_grab.as_ref().map_or(false, |g| g.is_grabbed()) {
                raw.left_click = left_ev.map(map_click);
                raw.right_click = right_ev.map(map_click);
                raw.left_pressed = raw.left_click.is_some();
                raw.right_pressed = raw.right_click.is_some();
            } else {
                raw.left_click = if raw.left_pressed && raw.mouse_valid { Some((raw.mx, raw.my)) } else { None };
                raw.right_click = if raw.right_pressed && raw.mouse_valid { Some((raw.mx, raw.my)) } else { None };
            }

            // F toggles fullscreen everywhere except while typing (checkpoint
            // code entry, high-score name entry), where F is a text character.
            if raw.f_pressed && !is_text_entry(&screen) {
                if let Some(fs) = fullscreen.as_mut() {
                    fs.toggle();
                }
            }

            if !matches!(&screen, Screen::Game(_)) {
                game_jingle_level = None;
                game_jingle_active = false;
            }

            let mut canvas = Canvas::new(W, canvas_h);
            let mut next: Option<Screen> = None;

            match &mut screen {
                Screen::Title { t } => {
                    audio.play("title");
                    *t += 1;
                    let mut c = Canvas::new(W, 200);
                    c.clear(0);
                    c.draw_screen_top(&assets.scr_title);
                    canvas = c;
                    if raw.any_key || raw.left_pressed {
                        next = Some(Screen::Menu { code_entry: false, code_buf: String::new(), msg: String::new(), msg_timer: 0 });
                        audio.play("menu");
                    }
                }
                Screen::Menu { code_entry, code_buf, msg, msg_timer } => {
                    audio.play("menu");
                    if *msg_timer > 0 { *msg_timer -= 1; if *msg_timer == 0 { msg.clear(); } }

                    // Menu option bands (logical 320x240 coordinates, already mapped
                    // through the aspect-preserving content rect).
                    let (mx, my) = (raw.mx, raw.my);
                    let click = raw.left_pressed;
                    let (cx, cy) = raw.left_click.unwrap_or((mx, my));
                    let hover_idx = if raw.mouse_valid {
                        MENU_BUTTON_RECTS.iter().position(|&(x1, x2, y1, y2)| {
                            mx > x1 && mx < x2 && my > y1 && my < y2
                        })
                    } else { None };
                    let click_idx = if click {
                        MENU_BUTTON_RECTS.iter().position(|&(x1, x2, y1, y2)| {
                            cx > x1 && cx < x2 && cy > y1 && cy < y2
                        })
                    } else { None };

                    // Main menu callback calls FUN_00021270 once per frame; being
                    // inside a button additionally calls it in FUN_00013968.
                    menu_ball_step = (menu_ball_step + 1) % MENU_MOUSE_BALL.len();
                    if hover_idx.is_some() {
                        menu_ball_step = (menu_ball_step + 1) % MENU_MOUSE_BALL.len();
                    }

                    if *code_entry {
                        if raw.escape_pressed {
                            *code_entry = false;
                            code_buf.clear();
                        } else if raw.backspace_pressed {
                            code_buf.pop();
                        } else if raw.enter_pressed {
                            let code = code_buf.to_uppercase();
                            *code_entry = false;
                            code_buf.clear();
                            if code == "DADA" {
                                cheat_horde = true;
                                start_boss6 = false;
                                *msg = "Horde attacks disabled.".into();
                                *msg_timer = 300;
                            } else if code == "D0D0" {
                                cheat_boss = true;
                                start_boss6 = false;
                                *msg = "Final bosses disabled.".into();
                                *msg_timer = 300;
                            } else if code == "0000" {
                                cheat_horde = false; cheat_boss = false;
                                start_boss6 = false;
                                *msg = "Hordes and bosses enabled.".into();
                                *msg_timer = 300;
                            } else {
                                let parsed = if code.len() == 4 {
                                    u16::from_str_radix(&code, 16).ok()
                                } else { None };
                                let decoded = parsed.and_then(Game::decode_checkpoint_code);
                                if let Some((lives, cp)) = decoded {
                                    opts.start_level = (cp * 10).min(59);
                                    opts.start_lives = lives.max(0).min(63);
                                    // FUN_00022ae8 + FUN_00022c54: checkpoint
                                    // group 6 starts the hidden bonus boss 6,
                                    // then the final normal level.
                                    start_boss6 = cp >= 6;
                                    last_code = Some(format!("{:04X}", parsed.unwrap()));
                                    *msg = "Code accepted.".into();
                                    *msg_timer = 300;
                                } else {
                                    // FUN_00013ea0 invalid-code path resets (lives=4, level=0)
                                    opts.start_level = 0;
                                    opts.start_lives = 4;
                                    start_boss6 = false;
                                    *msg = "Code not recognized.".into();
                                    *msg_timer = 300;
                                }
                            }
                        } else {
                            if let Some(ch) = raw.hex_keys.first() {
                                if code_buf.len() < 4 { code_buf.push(*ch as char); }
                            }
                        }
                    } else {
                        if raw.escape_pressed || kp_raw(&raw, b'X') || raw.q_pressed {
                            quit = true;
                        }
                        if raw.p_pressed {
                            next = Some(Screen::Game(make_game(&assets, opts.start_level, opts.start_lives, cheat_horde, cheat_boss, start_boss6, highs[0].score)));
                            start_boss6 = false;
                            audio.play("go");
                        } else if raw.s_pressed {
                            next = Some(Screen::Scores);
                            audio.play("score");
                        } else if kp_raw(&raw, b'I') {
                            next = Some(Screen::Info { page: 0, timer: 0 });
                            audio.play("infos");
                        } else if kp_raw(&raw, b'O') {
                            next = Some(Screen::Options { selected: 0, hold: -1 });
                            audio.play("infos");
                        } else if raw.space_pressed {
                            *code_entry = true;
                            code_buf.clear();
                            msg.clear();
                        } else if click {
                            if cx < 16.0 && cy < 16.0 {
                                // Original menu: left click in the upper-left corner quits to DOS.
                                quit = true;
                            } else if !raw.ctrl_down {
                                match click_idx {
                                    Some(0) => {
                                        next = Some(Screen::Game(make_game(&assets, opts.start_level, opts.start_lives, cheat_horde, cheat_boss, start_boss6, highs[0].score)));
                                        start_boss6 = false;
                                        audio.play("go");
                                    }
                                    Some(1) => {
                                        next = Some(Screen::Scores);
                                        audio.play("score");
                                    }
                                    Some(2) => {
                                        next = Some(Screen::Info { page: 0, timer: 0 });
                                        audio.play("infos");
                                    }
                                    Some(3) => {
                                        next = Some(Screen::Options { selected: 0, hold: -1 });
                                        audio.play("infos");
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                    draw_menu(&mut canvas, &assets, frame, *code_entry, code_buf, msg, last_code.as_deref(), cheat_horde, mx, my, raw.mouse_valid, menu_ball_step);
                }
                Screen::Scores => {
                    audio.play("score");
                    draw_scores(&mut canvas, &assets, &highs, "   Hall Of Fame", Some("  Enjoy the game"));
                    if raw.escape_pressed || raw.enter_pressed || raw.space_pressed || raw.left_pressed {
                        next = Some(Screen::Menu { code_entry: false, code_buf: String::new(), msg: String::new(), msg_timer: 0 });
                        audio.play("menu");
                    }
                }
                Screen::Info { page, timer } => {
                    *timer += 1;
                    audio.play("infos");
                    draw_info(&mut canvas, &assets, *page);
                    if raw.escape_pressed {
                        next = Some(Screen::Menu { code_entry: false, code_buf: String::new(), msg: String::new(), msg_timer: 0 });
                        audio.play("menu");
                    } else if raw.right_arrow_pressed || raw.space_pressed || raw.enter_pressed || raw.left_pressed {
                        if *page + 1 >= INFO_BODIES.len() {
                            // Past the last INFO page: cleanup and return to menu.
                            next = Some(Screen::Menu { code_entry: false, code_buf: String::new(), msg: String::new(), msg_timer: 0 });
                            audio.play("menu");
                        } else {
                            *page += 1;
                            *timer = 0;
                        }
                    } else if raw.left_arrow_pressed || raw.right_pressed {
                        if *page > 0 { *page -= 1; }
                        *timer = 0;
                    } else if *timer >= 2100 {
                        if *page + 1 >= INFO_BODIES.len() {
                            next = Some(Screen::Menu { code_entry: false, code_buf: String::new(), msg: String::new(), msg_timer: 0 });
                            audio.play("menu");
                        } else {
                            *page += 1;
                            *timer = 0;
                        }
                    }
                }
                Screen::Options { selected, hold } => {
                    audio.play("infos");
                    let (mx, my) = (raw.mx, raw.my);
                    let click = raw.left_pressed;
                    let (cx, cy) = raw.left_click.unwrap_or((mx, my));

                    if raw.up_arrow_pressed {
                        *selected = if *selected == 0 { OPTION_ROWS - 1 } else { *selected - 1 };
                        *hold = -1;
                    } else if raw.down_arrow_pressed {
                        *selected = (*selected + 1) % OPTION_ROWS;
                        *hold = -1;
                    }

                    // minifb's "pressed" edge arrives one update after the key
                    // goes down, so only start repeating once a press has been
                    // seen (hold > 0); hold == -1 means idle.
                    let mut adjust = 0i32;
                    if raw.left_arrow_pressed {
                        adjust = -1;
                        *hold = 8;
                    } else if raw.right_arrow_pressed {
                        adjust = 1;
                        *hold = 8;
                    } else if *hold > 0 {
                        *hold -= 1;
                        if *hold == 0 {
                            if raw.left_arrow {
                                adjust = -1;
                                *hold = 8;
                            } else if raw.right_arrow {
                                adjust = 1;
                                *hold = 8;
                            }
                        }
                    } else if *hold == 0 {
                        *hold = -1;
                    }
                    if adjust != 0 {
                        options_adjust(*selected, adjust, &mut opts, &mut audio, &data_dir);
                    }
                    if raw.space_pressed || raw.enter_pressed {
                        options_adjust(*selected, 1, &mut opts, &mut audio, &data_dir);
                    }

                    if click {
                        for i in 0..OPTION_ROWS {
                            let ry = OPTION_ROW_Y + i as i32 * OPTION_ROW_STEP;
                            if cy >= (ry - 15) as f32 && cy <= (ry + 5) as f32
                                && cx >= 8.0 && cx <= 312.0
                            {
                                *selected = i;
                            }
                        }
                        let in_rect = |x: f32, y: f32, w: f32, h: f32| {
                            cx >= x && cx <= x + w && cy >= y && cy <= y + h
                        };
                        if in_rect(OPTION_BACK_X as f32, OPTION_BACK_Y as f32, OPTION_BACK_W as f32, OPTION_BACK_H as f32) {
                            next = Some(Screen::Menu { code_entry: false, code_buf: String::new(), msg: String::new(), msg_timer: 0 });
                            audio.play("menu");
                        } else {
                            let ry = OPTION_ROW_Y + *selected as i32 * OPTION_ROW_STEP;
                            let by = ry + OPTION_BOX_Y_OFF;
                            if *selected < 2 || *selected >= 4 {
                                if in_rect(OPTION_MINUS_X as f32, by as f32, OPTION_BOX_W as f32, OPTION_BOX_H as f32) {
                                    options_adjust(*selected, -1, &mut opts, &mut audio, &data_dir);
                                } else if in_rect(OPTION_PLUS_X as f32, by as f32, OPTION_BOX_W as f32, OPTION_BOX_H as f32) {
                                    options_adjust(*selected, 1, &mut opts, &mut audio, &data_dir);
                                }
                            } else if in_rect(OPTION_TOGGLE_X as f32, by as f32, OPTION_TOGGLE_W as f32, OPTION_BOX_H as f32) {
                                options_adjust(*selected, 1, &mut opts, &mut audio, &data_dir);
                            }
                        }
                    }

                    draw_options(&mut canvas, &assets, &opts, *selected);
                    if raw.escape_pressed {
                        next = Some(Screen::Menu { code_entry: false, code_buf: String::new(), msg: String::new(), msg_timer: 0 });
                        audio.play("menu");
                    }
                }
                Screen::Game(game) => {
                    let now = Instant::now();
                    let dt_ms = match game_clock {
                        Some(prev) => now.duration_since(prev).as_secs_f32() * 1000.0,
                        None => 1000.0 / 70.0,
                    };
                    game_clock = Some(now);
                    game.set_frame_dt_ms(dt_ms);
                    if raw.q_pressed {
                        let mut c = Canvas::new(W, 200);
                        c.clear(0);
                        game.draw(&mut c, &assets);
                        canvas = c;
                        next = Some(Screen::Menu { code_entry: false, code_buf: String::new(), msg: String::new(), msg_timer: 0 });
                        audio.play("menu");
                    } else {
                    if raw.s_pressed {
                        let m = audio.muted();
                        audio.set_muted(!m);
                    }
                    let gi = game_input(&raw);
                    let status = game.update(&assets, &gi);
                    for id in game.drain_sfx() { audio.play_sfx(id); }
                    if let Some(code) = game.generated_code.take() {
                        last_code = Some(code.clone());
                        start_boss6 = false;
                        if let Ok(c) = u16::from_str_radix(&code, 16) {
                            if let Some((lives, cp)) = Game::decode_checkpoint_code(c) {
                                opts.start_level = (cp * 10).min(59);
                                opts.start_lives = lives.max(0).min(63);
                            }
                        }
                    }
                    // Level-start jingle (KE_LVL.DIG, 2 s one-shot) then the
                    // looping gameplay track (KE_GO.DIG).  Plays whenever a new
                    // normal level begins (game start or level change).
                    if game_jingle_level != Some(game.level_index) {
                        game_jingle_level = Some(game.level_index);
                        game_jingle_active = true;
                        audio.play("lvl");
                    }
                    if game.paused {
                        audio.play("pause");
                    } else if game_jingle_active {
                        let still_jingle = audio.current_track().as_deref() == Some("lvl")
                            && !audio.music_finished();
                        if !still_jingle {
                            game_jingle_active = false;
                            audio.play("go");
                        }
                    } else {
                        audio.play("go");
                    }
                    let mut c = Canvas::new(W, 200);
                    c.clear(0);
                    game.draw(&mut c, &assets);
                    canvas = c;
                    match status {
                        GameStatus::Continue => {}
                        GameStatus::Victory => {
                            next = Some(Screen::Ending { page: 0, timer: 0, score: game.score });
                            audio.play("end");
                        }
                        GameStatus::GameOver => {
                            let score = game.score;
                            let qualified = score > 0 && score > highs[4].score;
                            if qualified {
                                next = Some(Screen::NameEntry { name: String::new(), score });
                            } else {
                                next = Some(Screen::Scores);
                            }
                            audio.play("score");
                        }
                    }
                    }
                }
                Screen::Ending { page, timer, score } => {
                    audio.play("end");
                    *timer += 1;
                    draw_end_page(&mut canvas, &assets, *page);
                    let go_next = raw.space_pressed || raw.enter_pressed ||
                        raw.right_arrow_pressed || raw.left_pressed || raw.escape_pressed ||
                        *timer >= 2100;
                    if go_next {
                        if raw.escape_pressed || *page >= 4 {
                            let sc = *score;
                            if sc > 0 && sc > highs[4].score {
                                next = Some(Screen::NameEntry { name: String::new(), score: sc });
                            } else {
                                next = Some(Screen::Scores);
                            }
                            audio.play("score");
                        } else {
                            *page += 1;
                            *timer = 0;
                        }
                    }
                }
                Screen::NameEntry { name, score } => {
                    audio.play("score");
                    draw_name_entry(&mut canvas, &assets, name, *score);
                    if raw.escape_pressed {
                        next = Some(Screen::Scores);
                    } else if raw.backspace_pressed {
                        name.pop();
                    } else if raw.enter_pressed {
                        let mut nm = name.to_uppercase();
                        if nm.is_empty() { nm = "PLAYER".into(); }
                        let entry = HighScore { name: nm.chars().take(8).collect(), score: *score };
                        highs.push(entry);
                        highs.sort_by(|a, b| b.score.cmp(&a.score));
                        highs.truncate(5);
                        save_highscores(&data_dir, &highs);
                        next = Some(Screen::Scores);
                    } else {
                        for &c in &raw.text_keys {
                            if name.len() < 8 { name.push(c as char); }
                        }
                        if raw.space_pressed && name.len() < 8 { name.push(' '); }
                    }
                }
            }

            if let Some(s) = next {
                screen = s;
            }

            presenter.present(&mut window, &mut out, &canvas);
            audio.update();
            if profile {
                let now = Instant::now();
                let dt_ms = now.duration_since(prof_last).as_secs_f64() * 1000.0;
                prof_last = now;
                prof_frames += 1;
                prof_sum += dt_ms;
                if dt_ms > prof_max { prof_max = dt_ms; }
                if dt_ms > 25.0 { prof_slow += 1; }
                if prof_frames >= 120 {
                    let avg = prof_sum / prof_frames as f64;
                    let screen_tag = match &screen {
                        Screen::Title { .. } => "title",
                        Screen::Menu { .. } => "menu",
                        Screen::Scores => "scores",
                        Screen::Info { .. } => "info",
                        Screen::Options { .. } => "options",
                        Screen::Game(_) => "game",
                        Screen::Ending { .. } => "ending",
                        Screen::NameEntry { .. } => "name",
                    };
                    eprintln!(
                        "[profile] {:7} frames={} avg={:.2}ms max={:.2}ms slow(>25ms)={} win={}x{}",
                        screen_tag, prof_frames, avg, prof_max, prof_slow, win_w, win_h
                    );
                    prof_frames = 0;
                    prof_sum = 0.0;
                    prof_max = 0.0;
                    prof_slow = 0;
                }
            }
        }
    Ok(())
}

fn kp_raw(raw: &RawInput, ch: u8) -> bool { raw.text_keys.iter().any(|&c| c == ch) }

fn is_text_entry(screen: &Screen) -> bool {
    matches!(screen,
        Screen::Menu { code_entry: true, .. } | Screen::NameEntry { .. })
}

#[cfg(test)]
mod tests {
    use super::*;
    use assets::Assets;

    #[test]
    fn menu_pointer_is_drawn_below_y_199() {
        let mut assets = Assets::test_assets();
        let mut pal = [0u32; 256];
        pal[1] = 0x00ff00;
        assets.pal_menubob = assets::Palette::from_colors(pal);
        // MENU_MOUSE_BALL[0] is sprite 15 (1-based) = index 14.
        let sp = &mut assets.menu.sprites[14];
        sp.w = 4; sp.h = 4; sp.dx = 0; sp.dy = 0; sp.pix.fill(1);
        let mut canvas = Canvas::new(W, 240);
        draw_menu(
            &mut canvas, &assets, 0, false, "", "", None, false,
            160.0, 220.0, true, 0,
        );
        assert_eq!(canvas.pix[220 * W + 160], 0x00ff00,
            "in-game mouse ball must remain visible in the 320x240 menu's bottom area");
        // Off-canvas mouse coordinates must still be ignored.
        let mut canvas2 = Canvas::new(W, 240);
        draw_menu(
            &mut canvas2, &assets, 0, false, "", "", None, false,
            160.0, 245.0, true, 0,
        );
        assert!(canvas2.pix.iter().all(|&p| p == 0),
            "cursor outside the 240-line canvas is not drawn");
    }

    #[test]
    fn make_game_checkpoint6_starts_hidden_boss6() {
        if std::env::var_os("KE_LEVEL").is_some()
            || std::env::var_os("KE_BOSS").is_some()
            || std::env::var_os("KE_HORDE").is_some()
        {
            return; // debug env overrides intentionally supersede code starts
        }
        let assets = Assets::test_assets();
        let mut g = make_game(&assets, 59, 4, false, false, true, 0);
        let mut inp = GameInput::default();
        inp.escape_pressed = true;
        let st = g.update(&assets, &inp);
        assert_eq!(g.test_boss_id_if_boss(), Some(6));
        assert_eq!(g.test_level_index(), 58);
        assert_eq!(st, GameStatus::GameOver,
            "checkpoint-6 start must be an active boss fight, not normal level 60");
    }
}
