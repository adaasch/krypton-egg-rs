use crate::assets::{Assets, LevelDef, Sprite};
use crate::render::{Canvas, W};
use crate::tables::{
    ENEMY_ANIMS, SPELL_ICONS, EFFECT_ENEMY_EXPLOSION, EFFECT_DOOR_ROCKET,
    EFFECT_DOOR_ROCKET_BOSS, EFFECT_WALL_SPARK, EFFECT_BRICK_SPARK,
    SHIELD_RED_ANIM, SHIELD_BLUE_ANIM, RACKET_SPAWN_SPARKLES,
    BOSS_BODY_CURVE, EFFECT_BOSS_EXPLOSION,
};

pub const H: usize = 200;
const LEFT: f32 = 16.0;
const RIGHT: f32 = 304.0;
const INIT_VX: f32 = 10.0 / 16.0;
const INIT_VY: f32 = -20.0 / 16.0;

/// First SFX id (1-based KE_MAIN.DIG track) played by each spell effect.
/// Taken from the `push imm; call FUN_00010eb0` in each FUN_0002dxxx spell.
const SPELL_SFX: [u16; 28] = [
    28, 27, 31, 25, 27, 30, 35, 26, 28, 25, 28, 27, 31, 33, 25, 26,
    26, 26, 25, 30, 26, 0, 27, 26, 26, 26, 26, 32,
];

#[derive(Clone, Debug, Default)]
pub struct GameInput {
    pub mouse_x: f32,
    pub mouse_y: f32,
    pub mouse_valid: bool,
    pub left_pressed: bool,
    pub right_pressed: bool,
    pub ctrl_pressed: bool,
    pub space_pressed: bool,
    pub escape_pressed: bool,
    pub p_pressed: bool,
    pub left_arrow: bool,
    pub right_arrow: bool,
    pub up_arrow: bool,
    pub down_arrow: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum GameStatus {
    Continue,
    GameOver,
    Victory,
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Normal,
    Horde,
    Boss,
}

struct Cell {
    flags: u8,
    btype: u8,
}

#[derive(Clone, Copy)]
struct TempRespawn {
    cell: usize,
    btype: u8,
    timer: i32,
}

#[derive(Clone)]
struct Ball {
    /// Original sprite-queue coordinates (pixel units, before sprite dx/dy
    /// alignment).  The engine uses them directly for drawing and collision
    /// boxes (left = floor(x)+dx, right = left+w-2, etc.).
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    size: usize,
    glued: bool,
    /// While glued, original stores ball.x relative to the racket x; this is
    /// the contact offset preserved as the racket moves.
    glue_dx: f32,
    /// Transpa Ball flag (original ball flag bit 1, bright-green sprites):
    /// passes through enemies until the spell expires / ball reaches bottom.
    transpa: bool,
    /// Original ball[8] consecutive-brick-hit counter used by FUN_2baf0's
    /// anti-stuck nudge. Reset to 0 when at least two probe points miss.
    hit_count: u8,
    /// One-frame sprite-selection latch: original FUN_2baf0 chooses the
    /// transpa sprite from flag bit 2 before clearing that flag at the cutoff,
    /// then uses the already-chosen sprite for this frame's box and draw.
    transpa_draw: bool,
}

struct Pickup {
    x: f32,
    y: f32,
    spell: usize,
    strength: u8,
    started: bool,
    frame: usize,
    timer: i32,
    w: f32,
    h: f32,
}

struct Enemy {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    etype: usize,
    hp: i32,
    /// Original enemy flag byte bit 2: set when hit by a ball/shot. A hit
    /// enemy with hp <= 0 is detonated later in FUN_2e350 after moving.
    hit: bool,
    started: bool,
    frame: usize,
    timer: i32,
    /// Original enemy[6] direction-change timer (0..511).
    move_timer: i32,
    w: f32,
    h: f32,
    dx: i16,
    dy: i16,
}

#[derive(Clone, Copy, PartialEq)]
#[derive(Debug)]
enum EffectKind {
    EnemyExplosion,
    DoorRocket,
    DoorRocketBoss,
    WallSpark,
    BrickSpark,
    BossExplosion,
}

struct Effect {
    kind: EffectKind,
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    started: bool,
    frame: usize,
    timer: i32,
}

#[derive(Clone)]
struct Shot {
    /// Original shot queue coordinates (pixels, updated by integer vy).
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    kind: usize,
}

struct Weapon {
    kind: usize,
    cooldown_total: i32,
    cooldown: i32,
    max_shots: usize,
    speed: f32, // upward speed in px/frame (positive)
}

#[derive(Clone)]
struct BossBullet {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    owner: u8,      // 0 = player shot, 1 = boss shot
    damage: i32,
    frame: usize,
    timer: i32,
}

#[derive(Clone, Copy)]
struct Rect {
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
}

pub struct Game {
    pub paused: bool,
    pub score: u32,
    pub lives: i32,
    pub highscore: u32,
    pub level_index: usize,

    phase: Phase,
    cells: Vec<Cell>,
    breakable: i32,
    tele_a: Option<usize>,
    tele_b: Option<usize>,

    spawn_interval: i32,
    spawn_timer: i32,
    spawn_types: [u8; 8],
    spawn_cycle: usize,
    bg_cycle: usize,

    balls: Vec<Ball>,
    shots: Vec<Shot>,
    pickups: Vec<Pickup>,
    enemies: Vec<Enemy>,
    effects: Vec<Effect>,
    temp_respawns: Vec<TempRespawn>,
    next_extra_life: u32,

    // racket / player state (racket_cx/racket_cy are the original racket[0]/[2]
    // sprite-queue coordinates, i.e. mouse x and home y 0xbc=188)
    racket_cx: f32,
    racket_cy: f32,
    racket_prev_x: f32,
    racket_prev2_x: f32,
    racket_size: i32,
    racket_target_size: i32,
    racket_size_timer: i32,
    racket_size_anim: bool,
    racket_spawn_anim: bool,
    racket_spawn_step: u16,
    racket_spawn_timer: u16,
    death_anim: bool,
    death_complete: bool,
    death_step: u16,
    death_timer: u16,
    idle_timer_ms: f32,
    frame_dt_ms: f32,
    shield_anim_frame: usize,
    shield_anim_timer: i32,

    // spell state
    score_exp: i32,
    shields: i32,
    invert_timer: i32,
    cage_timer: i32,
    glue_active: bool,
    glue_anim_timer: i32,
    reactor: bool,
    spectre: bool,
    spectre_x: f32,
    cag_timer: i32,
    bulb_timer: i32,
    transpa_timer: i32,
    power_active: bool,
    weapon: Option<Weapon>,

    // last logical pointer coordinates (for Bier/CAG re-seat and placement)
    pointer_x: f32,
    pointer_y: f32,
    pointer_valid: bool,

    // horde state
    horde_total: usize,
    horde_remaining: usize,
    horde_spawn_timer: i32,
    horde_ordinal: usize,

    // boss state (original 0x4b3xx variables)
    boss_id: usize,
    boss_hp: i32,           // DAT_4b36a
    boss_max_hp: i32,       // DAT_4b35e
    player_hp: i32,         // DAT_4b36e
    boss_bullets: Vec<BossBullet>,
    boss_player_x: f32,     // pointer x used for ship/player shots/collision
    boss_player_y: f32,     // mouse/anchor y (16..149)
    boss_recoil: i16,       // DAT_4b362
    boss_fire_cool: bool,   // DAT_48d5e
    boss_shot_damage: i32,  // DAT_4b368
    boss_mouth_timer: i32,  // DAT_4b36c
    boss_spacing_timer: i32,// DAT_4b360
    boss_bursts_left: i32,  // DAT_4b354
    boss_burst_count: i32,  // DAT_4b350
    boss_burst_shots_left: i32, // DAT_4b358
    boss_cycle_timer: i32,  // DAT_4b356
    boss_head_sprite: usize,// 26/27/28
    boss_prev_player_hp: i32, // DAT_4b370
    boss_prev_boss_hp: i32,   // DAT_4b364
    boss_end_timer: f32,    // DAT_4b340 (milliseconds)
    boss_explode_timer: f32,// DAT_4b34c (milliseconds)
    boss_end_state: u8,     // 0 fight, 1 boss dying/win, 2 player dying/lose
    boss_flash: i32,        // DAT_4b35c palette pulse counter
    boss_flash_draw: i32,   // pulse value applied during the current frame
    boss_fade: f32,         // 1.0 = black, 0.0 = normal (palette fade-in)

    pub checkpoint: usize,
    pub horde_disabled: bool,
    pub boss_disabled: bool,
    pub generated_code: Option<String>,

    /// Queued one-shot sound effects (1-based KE_MAIN.DIG ids), drained by main.
    sfx_events: Vec<u16>,

    // level-intro animation (enabled by the front-end; tests skip it)
    intro_enabled: bool,
    intro_stage: u8,
    intro_frame: u16,

    rng: u32,
    frame: u64,
}

impl Game {
    #[allow(dead_code)]
    pub fn new(assets: &Assets, start_level: usize, highscore: u32) -> Self {
        Self::new_with_lives(assets, start_level, 4, highscore)
    }

    pub fn new_with_lives(assets: &Assets, start_level: usize, lives: i32, highscore: u32) -> Self {
        let mut g = Game {
            paused: false,
            score: 0,
            lives: lives.max(0).min(63),
            highscore,
            level_index: start_level.min(59),
            phase: Phase::Normal,
            cells: Vec::new(),
            breakable: 0,
            tele_a: None,
            tele_b: None,
            spawn_interval: 500,
            spawn_timer: 500,
            spawn_types: [0; 8],
            spawn_cycle: 0,
            bg_cycle: (start_level + 40) % 41,
            balls: Vec::new(),
            shots: Vec::new(),
            pickups: Vec::new(),
            enemies: Vec::new(),
            effects: Vec::new(),
            temp_respawns: Vec::new(),
            next_extra_life: 1999,
            racket_cx: 0x90 as f32,
            racket_cy: 0xbc as f32,
            racket_prev_x: 0x90 as f32,
            racket_prev2_x: 0x90 as f32,
            racket_size: 3,
            racket_target_size: 3,
            racket_size_timer: 3,
            racket_size_anim: false,
            racket_spawn_anim: true,
            racket_spawn_step: 0,
            racket_spawn_timer: 4,
            death_anim: false,
            death_complete: false,
            death_step: 0,
            death_timer: 4,
            idle_timer_ms: 0.0,
            frame_dt_ms: 1000.0 / 70.0,
            shield_anim_frame: 0,
            shield_anim_timer: 3,
            score_exp: 0,
            shields: 0,
            invert_timer: 0,
            cage_timer: 0,
            glue_active: false,
            glue_anim_timer: 0,
            reactor: false,
            spectre: false,
            spectre_x: 0.0,
            cag_timer: 0,
            bulb_timer: 0,
            transpa_timer: 0,
            power_active: false,
            weapon: None,
            pointer_x: 0.0,
            pointer_y: 0.0,
            pointer_valid: false,
            horde_total: 0,
            horde_remaining: 0,
            horde_spawn_timer: 0,
            horde_ordinal: 0,
            boss_id: 0,
            boss_hp: 0,
            boss_max_hp: 0,
            player_hp: 0,
            boss_bullets: Vec::new(),
            boss_player_x: 4.0,
            boss_player_y: 82.0,
            boss_recoil: 0,
            boss_fire_cool: false,
            boss_shot_damage: 4,
            boss_mouth_timer: 0,
            boss_spacing_timer: 7,
            boss_bursts_left: 15,
            boss_burst_count: 3,
            boss_burst_shots_left: 3,
            boss_cycle_timer: 150,
            boss_head_sprite: 28,
            boss_prev_player_hp: 100,
            boss_prev_boss_hp: 200,
            boss_end_timer: 0.0,
            boss_explode_timer: 0.0,
            boss_end_state: 0,
            boss_flash: 0,
            boss_flash_draw: 0,
            boss_fade: 0.0,
            checkpoint: start_level / 10,
            horde_disabled: false,
            boss_disabled: false,
            generated_code: None,
            sfx_events: Vec::new(),
            intro_enabled: false,
            intro_stage: 0,
            intro_frame: 0,
            rng: 0x1234_5678,
            frame: 0,
        };
        g.load_level(assets, g.level_index);
        g
    }

    pub fn enable_level_intro(&mut self) {
        self.intro_enabled = true;
        if self.phase == Phase::Normal {
            self.intro_stage = 1;
            self.intro_frame = 0;
        }
    }

    /// Actual frame duration in milliseconds (used by the original
    /// millisecond-based timers: racket idle death and boss end sequence).
    pub fn set_frame_dt_ms(&mut self, dt_ms: f32) {
        if dt_ms.is_finite() && dt_ms > 0.0 {
            self.frame_dt_ms = dt_ms.clamp(1.0, 1000.0);
        }
    }

    pub fn drain_sfx(&mut self) -> Vec<u16> {
        std::mem::take(&mut self.sfx_events)
    }

    fn sfx(&mut self, id: u16) {
        if id != 0 { self.sfx_events.push(id); }
    }

    fn random_brick_sound(&mut self, btype: u8) {
        let id = if (1..=0x90).contains(&btype) {
            // KEBREA01..06
            10 + self.rand_range(6) as u16
        } else if (0xf5..=0xf7).contains(&btype) {
            // KEPAN01..05 (death bricks)
            20 + self.rand_range(5) as u16
        } else if (0xfa..=0xff).contains(&btype) {
            // KESLID01..09 (temporary bricks)
            1 + self.rand_range(9) as u16
        } else {
            // KEMETA01..04 (indestructible bricks)
            16 + self.rand_range(4) as u16
        };
        self.sfx(id);
    }

    fn rand(&mut self) -> u32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        x
    }
    fn rand_range(&mut self, n: u32) -> u32 {
        if n == 0 { 0 } else { self.rand() % n }
    }

    fn effect_script(kind: EffectKind) -> &'static [(u16, u16)] {
        match kind {
            EffectKind::EnemyExplosion => EFFECT_ENEMY_EXPLOSION,
            EffectKind::DoorRocket => EFFECT_DOOR_ROCKET,
            EffectKind::DoorRocketBoss => EFFECT_DOOR_ROCKET_BOSS,
            EffectKind::WallSpark => EFFECT_WALL_SPARK,
            EffectKind::BrickSpark => EFFECT_BRICK_SPARK,
            EffectKind::BossExplosion => EFFECT_BOSS_EXPLOSION,
        }
    }

    fn spawn_effect(&mut self, kind: EffectKind, x: f32, y: f32, vx: f32, vy: f32) {
        // Original FUN_2e240 initializes timer=0 and script pointer table-6;
        // the first FUN_2dfc0 update advances to record 0. Effects spawned
        // after FUN_2dfc0 (e.g. by enemies) are not processed/drawn until the
        // next frame.
        self.effects.push(Effect { kind, x, y, vx, vy, started: false, frame: 0, timer: 0 });
        // keep the particle list bounded
        if self.effects.len() > 96 {
            self.effects.remove(0);
        }
    }

    fn update_effects(&mut self) {
        let mut i = 0;
        while i < self.effects.len() {
            self.effects[i].x += self.effects[i].vx;
            self.effects[i].y += self.effects[i].vy;
            if !self.effects[i].started {
                self.effects[i].started = true;
                self.effects[i].frame = 0;
                let script = Self::effect_script(self.effects[i].kind);
                self.effects[i].timer = script[0].1 as i32;
            } else {
                self.effects[i].timer -= 1;
                if self.effects[i].timer < 1 {
                    let script = Self::effect_script(self.effects[i].kind);
                    self.effects[i].frame += 1;
                    if self.effects[i].frame >= script.len() {
                        self.effects.remove(i);
                        continue;
                    }
                    self.effects[i].timer = script[self.effects[i].frame].1 as i32;
                }
            }
            i += 1;
        }
    }

    fn spawn_enemy_explosion(&mut self, ex: f32, ey: f32, evx: f32, evy: f32) {
        self.spawn_effect(EffectKind::EnemyExplosion, ex, ey, evx, evy);
    }

    fn load_level(&mut self, assets: &Assets, idx: usize) {
        let def: &LevelDef = &assets.levels[idx.min(59)];
        self.level_index = idx.min(59);
        self.temp_respawns.clear();
        self.cells.clear();
        self.breakable = 0;
        self.tele_a = None;
        self.tele_b = None;
        for i in 0..288 {
            let (mut flags, btype) = def.cells[i];
            if btype == 0xf8 { self.tele_a = Some(i); }
            if btype == 0xf9 { self.tele_b = Some(i); }
            if (0xfa..=0xff).contains(&btype) {
                let hp = [2u8, 2, 3, 3, 4, 4][(btype - 0xfa) as usize];
                flags = (flags & 3) | (hp << 2);
            }
            if (1..=0x90).contains(&btype) {
                self.breakable += 1;
            }
            self.cells.push(Cell { flags, btype });
        }
        self.spawn_interval = def.spawn_interval as i32;
        self.spawn_types = def.spawn_types;
        self.spawn_timer = self.spawn_interval;
        self.spawn_cycle = 0;
        self.bg_cycle = (self.bg_cycle + 1) % 41;
        self.reset_ball_state();
        if self.phase == Phase::Normal {
            self.spawn_glued_ball(assets);
            if !self.intro_enabled {
                self.sfx(35); // KERAKBIR: racket materialization
            }
        }
        if self.intro_enabled && self.phase == Phase::Normal {
            self.intro_stage = 1;
            self.intro_frame = 0;
        } else {
            self.intro_stage = 0;
            self.intro_frame = 0;
        }
    }

    fn reset_ball_state(&mut self) {
        self.balls.clear();
        self.shots.clear();
        self.pickups.clear();
        self.enemies.clear();
        self.effects.clear();
        self.racket_cx = 0x90 as f32;
        self.racket_cy = 0xbc as f32;
        self.racket_prev_x = self.racket_cx;
        self.racket_prev2_x = self.racket_cx;
        self.racket_size = 3;
        self.racket_target_size = 3;
        self.racket_size_timer = 3;
        self.racket_size_anim = false;
        self.racket_spawn_anim = true;
        self.racket_spawn_step = 0;
        self.racket_spawn_timer = 4;
        self.death_anim = false;
        self.death_complete = false;
        self.death_step = 0;
        self.death_timer = 4;
        self.idle_timer_ms = 0.0;
        self.shield_anim_frame = 0;
        self.shield_anim_timer = 3;
        self.score_exp = 0;
        self.shields = 0;
        self.invert_timer = 0;
        self.cage_timer = 0;
        self.glue_active = false;
        self.glue_anim_timer = 0;
        self.reactor = false;
        self.spectre = false;
        self.cag_timer = 0;
        self.bulb_timer = 0;
        self.transpa_timer = 0;
        self.power_active = false;
        self.weapon = None;
        self.spawn_timer = self.spawn_interval;
        self.spawn_cycle = 0;
        self.boss_bullets.clear();
    }

    fn spawn_glued_ball(&mut self, _assets: &Assets) {
        // Original FUN_00022d38: FUN_2c560(0x90, 0xbc), set glued flag, then
        // ball.x -= 0x900 -> relative x 0.  Both racket and ball therefore share
        // the same queue x/y at spawn.
        let ball = Ball {
            x: self.racket_cx,
            y: self.racket_cy,
            vx: INIT_VX,
            vy: INIT_VY,
            size: 0,
            glued: true,
            glue_dx: 0.0,
            transpa: false,
            hit_count: 0,
            transpa_draw: false,
        };
        self.balls.push(ball);
    }

    /// Original paddle collision rectangle: FUN_21308 with the racket sprite,
    /// then x1+=2, x2-=2, y1+=3 and y2 forced to old_y1+13 (13-pixel box).
    fn paddle_rect(&self, assets: &Assets) -> Rect {
        let num = self.racket_sprite_at_size(self.racket_size.clamp(0, 12) as usize);
        let sp = assets.rack.get(num).unwrap();
        let top = self.racket_cy + sp.dy as f32;
        Rect {
            x1: self.racket_cx + sp.dx as f32 + 2.0,
            y1: top + 3.0,
            x2: self.racket_cx + sp.dx as f32 + sp.w as f32 - 4.0,
            y2: top + 13.0,
        }
    }

    /// Ghost paddle x-range from FUN_21308 with the ghost sprite; original
    /// vertical hit gate is shared with the main paddle rect.
    fn ghost_x_bounds(&self, assets: &Assets) -> (f32, f32) {
        let sp = assets.rack.get(49).unwrap();
        let x1 = self.spectre_x.floor() + sp.dx as f32;
        (x1, x1 + sp.w as f32 - 2.0)
    }

    /// FUN_21308: full sprite bounding box from queue coordinates:
    /// left = floor(x)+dx, top = floor(y)+dy, right = left+w-2, bottom = top+h-2.
    fn full_sprite_rect(sp: &Sprite, x: f32, y: f32) -> Rect {
        let x1 = x.floor() + sp.dx as f32;
        let y1 = y.floor() + sp.dy as f32;
        Rect { x1, y1, x2: x1 + sp.w as f32 - 2.0, y2: y1 + sp.h as f32 - 2.0 }
    }

    /// FUN_21354: shrunk sprite box (+3,+3, w-8, h-8) used for pickup-
    /// independent hit tests (enemy vs shots/ball, racket/ghost vs enemies).
    fn hit_sprite_rect(sp: &Sprite, x: f32, y: f32) -> Rect {
        let x1 = x.floor() + sp.dx as f32 + 3.0;
        let y1 = y.floor() + sp.dy as f32 + 3.0;
        Rect { x1, y1, x2: x1 + sp.w as f32 - 8.0, y2: y1 + sp.h as f32 - 8.0 }
    }

    /// FUN_21400 inclusive rectangle overlap test.
    fn rects_overlap(a: &Rect, b: &Rect) -> bool {
        !(a.x2 < b.x1 || a.y2 < b.y1 || b.x2 < a.x1 || b.y2 < a.y1)
    }

    fn racket_full_rect(&self, assets: &Assets) -> Rect {
        let sp = assets.rack.get(self.racket_sprite_at_size(self.racket_size.clamp(0, 12) as usize)).unwrap();
        Self::full_sprite_rect(sp, self.racket_cx, self.racket_cy)
    }

    fn racket_hit_rect(&self, assets: &Assets) -> Rect {
        let sp = assets.rack.get(self.racket_sprite_at_size(self.racket_size.clamp(0, 12) as usize)).unwrap();
        Self::hit_sprite_rect(sp, self.racket_cx, self.racket_cy)
    }

    fn ghost_hit_rect(&self, assets: &Assets) -> Rect {
        let sp = assets.rack.get(49).unwrap();
        Self::hit_sprite_rect(sp, self.spectre_x, self.racket_cy)
    }

    fn enemy_full_rect(&self, assets: &Assets, i: usize) -> Rect {
        let e = &self.enemies[i];
        let (sidx, _) = ENEMY_ANIMS[e.etype][e.frame];
        let sp = assets.nmy.get(sidx as usize).unwrap();
        Self::full_sprite_rect(sp, e.x, e.y)
    }

    fn enemy_hit_rect(&self, assets: &Assets, i: usize) -> Rect {
        let e = &self.enemies[i];
        let (sidx, _) = ENEMY_ANIMS[e.etype][e.frame];
        let sp = assets.nmy.get(sidx as usize).unwrap();
        Self::hit_sprite_rect(sp, e.x, e.y)
    }

    fn shot_sprite_idx(kind: usize) -> usize {
        match kind { 0 => 32, 1 => 33, _ => 34 }
    }

    /// Racket sprite for a given size index.  While a weapon is equipped the
    /// original game uses the armed racket skins (KE_RACK.BOB sprites 22..28,
    /// table at 0x48df0: two size steps per sprite), otherwise sprites 9..21
    /// (table at 0x48d9c).
    fn racket_sprite_at_size(&self, sz: usize) -> usize {
        let sz = sz.min(12);
        if self.weapon.is_some() {
            match sz {
                0 | 1 => 22,
                2 | 3 => 23,
                4 | 5 => 24,
                6 | 7 => 25,
                8 | 9 => 26,
                10 | 11 => 27,
                _ => 28,
            }
        } else {
            9 + sz
        }
    }

    fn shot_rect(&self, assets: &Assets, s: &Shot) -> Rect {
        let sp = assets.spell.get(Self::shot_sprite_idx(s.kind)).unwrap();
        Self::full_sprite_rect(sp, s.x, s.y)
    }


    fn add_score(&mut self, base: u32) {
        // Original adds `base << (score_exp & 0x1f)` to the 32-bit score
        // (x86 shift count is masked to 5 bits; the score does not clamp at
        // 999999 in RAM).
        let exp = (self.score_exp as u32) & 0x1f;
        let gain = base.wrapping_shl(exp);
        self.score = self.score.wrapping_add(gain);
        if self.score > self.highscore {
            self.highscore = self.score;
        }
    }

    fn spawn_enemy(&mut self, assets: &Assets, etype: usize, x: f32, y: f32) {
        if self.enemies.len() >= 8 { return; }
        let etype = etype.min(7);
        let anim = ENEMY_ANIMS[etype];
        let (sidx, _dur) = anim[0];
        let sp = assets.nmy.get(sidx as usize).unwrap();
        let mut vx = 1.0f32;
        if self.rand() & 1 == 0 { vx = -vx; }
        let hp = (self.level_index / 20) as i32 + 2;
        // Original spawn: enemy[6] = (FUN_2ebc4() & 0xffff) >> 7 (0..511)
        let move_timer = ((self.rand() & 0xffff) >> 7) as i32;
        self.sfx(40); // KENMYCRE
        self.enemies.push(Enemy {
            x, y, vx, vy: 1.0, etype, hp, hit: false,
            started: false, frame: 0, timer: 0, move_timer,
            w: sp.w as f32, h: sp.h as f32, dx: sp.dx, dy: sp.dy,
        });
    }

    fn spawn_pickup(&mut self, assets: &Assets, spell: usize, strength: u8, x: f32, y: f32) {
        if spell >= 28 || self.pickups.len() >= 24 { return; }
        let anim = SPELL_ICONS[spell];
        let (sidx, _dur) = anim[0];
        let sp = assets.spell.get(sidx as usize).unwrap();
        self.pickups.push(Pickup {
            x, y, spell, strength: strength.clamp(1, 4),
            started: false, frame: 0, timer: 0,
            w: sp.w as f32, h: sp.h as f32,
        });
        self.sfx(0x1d); // original FUN_2d700 plays SFX 0x1d on pickup spawn
    }

    // ------------------------------------------------------------ update
    pub fn update(&mut self, assets: &Assets, inp: &GameInput) -> GameStatus {
        self.update_with_dt(assets, inp, 1000.0 / 70.0)
    }

    pub fn update_with_dt(&mut self, assets: &Assets, inp: &GameInput, dt_ms: f32) -> GameStatus {
        if dt_ms.is_finite() && dt_ms > 0.0 {
            self.frame_dt_ms = dt_ms.clamp(1.0, 1000.0);
        }
        if self.paused {
            // Original pause screen resumes on mouse L/R, joystick buttons,
            // Space, Ctrl, Escape or P; arrows do not resume it.
            if inp.p_pressed || inp.space_pressed || inp.escape_pressed
                || inp.left_pressed || inp.right_pressed || inp.ctrl_pressed
            {
                self.paused = false;
            }
            return GameStatus::Continue;
        }
        // Original FUN_21edc pauses only on key 0x50 ('P'); Space is the
        // glued-ball release / boss fire key and must not pause normal play.
        if inp.p_pressed {
            self.paused = true;
            return GameStatus::Continue;
        }
        if self.intro_stage > 0 {
            // level intro: panels slide in (46), LEVEL slides in and holds (120),
            // LEVEL+digits fly out (50), white palette flash fades (20).
            self.intro_frame += 1;
            if self.intro_stage == 2 || self.intro_stage == 3 {
                if inp.space_pressed || inp.left_pressed {
                    self.intro_stage = 4;
                    self.intro_frame = 1;
                }
            }
            match self.intro_stage {
                1 => if self.intro_frame > 46 { self.intro_stage = 2; self.intro_frame = 0; },
                2 => if self.intro_frame > 120 { self.intro_stage = 3; self.intro_frame = 0; },
                3 => if self.intro_frame > 50 { self.intro_stage = 4; self.intro_frame = 0; },
                4 => if self.intro_frame > 20 {
                    self.intro_stage = 0;
                    self.intro_frame = 0;
                    if self.phase == Phase::Normal { self.sfx(35); }
                },
                _ => { self.intro_stage = 0; self.intro_frame = 0; }
            }
            return GameStatus::Continue;
        }
        self.frame += 1;
        if inp.mouse_valid {
            self.pointer_x = inp.mouse_x;
            self.pointer_y = inp.mouse_y;
            self.pointer_valid = true;
        }
        match self.phase {
            Phase::Normal | Phase::Horde => self.update_play(assets, inp),
            Phase::Boss => self.update_boss(assets, inp),
        }
    }

    /// Normal and horde gameplay share the original FUN_21edc frame order:
    /// racket, balls, shots, pickups, effects, enemies, temp respawns, then
    /// the death/clear/extra-life checks.
    fn update_play(&mut self, assets: &Assets, inp: &GameInput) -> GameStatus {
        // The glue effect's 50-frame growth timer (5 records * 10 frames)
        // starts on the pickup frame and advances from the next frame on.
        self.advance_glue_timer();

        self.update_racket(assets, inp);
        self.update_balls(assets, inp);
        self.update_weapon(assets, inp);
        self.update_shots(assets);
        self.update_pickups(assets, inp);
        self.update_effects();
        self.update_enemies(assets);
        self.update_temp_respawns();

        // FUN_21edc trigger: Escape or no balls and no pickups in a normal
        // level starts the racket death animation (through FUN_2b8cc).
        if !self.death_anim
            && (inp.escape_pressed
                || (self.balls.is_empty()
                    && self.pickups.is_empty()
                    && self.phase == Phase::Normal))
        {
            self.start_death();
        }

        // Level / horde clear check comes before the death-completion cleanup
        // in FUN_21edc (line 33).
        let cleared = match self.phase {
            Phase::Normal => self.breakable == 0,
            Phase::Horde => self.horde_remaining == 0,
            Phase::Boss => false,
        };
        if cleared && self.pickups.is_empty() {
            return self.advance_after_clear(assets);
        }

        // FUN_21edc line 42: pressing key 1 (Escape) while DAT_4ae24 == 0
        // skips the wait/extra-life path and goes straight to cleanup + lives
        // decrement (return 2 respawn / 3 game over), even if the death
        // animation was just started on the same frame.
        if inp.escape_pressed {
            self.death_anim = false;
            self.death_complete = false;
            self.lives -= 1;
            if self.lives < 0 {
                return GameStatus::GameOver;
            }
            self.complete_death_respawn(assets);
            return GameStatus::Continue;
        }

        if !self.death_complete {
            self.check_extra_life();
        }

        if self.death_complete {
            self.death_complete = false;
            self.death_anim = false;
            self.lives -= 1;
            if self.lives < 0 {
                return GameStatus::GameOver;
            }
            self.complete_death_respawn(assets);
            return GameStatus::Continue;
        }
        GameStatus::Continue
    }

    fn advance_glue_timer(&mut self) {
        if self.glue_anim_timer > 0 {
            self.glue_anim_timer -= 1;
            if self.glue_anim_timer == 0 {
                self.glue_active = true;
            }
        }
    }

    #[cfg(test)]
    fn update_spell_animations(&mut self) {
        self.advance_glue_timer();
        self.advance_size_animation();
    }

    fn advance_size_animation(&mut self) {
        if self.racket_size_anim {
            self.racket_size_timer -= 1;
            if self.racket_size_timer < 1 {
                self.racket_size_timer = 3;
                if self.racket_size < self.racket_target_size {
                    self.racket_size += 1;
                } else if self.racket_size > self.racket_target_size {
                    self.racket_size -= 1;
                } else {
                    self.racket_size_anim = false;
                }
            }
        }
    }

    fn update_racket(&mut self, assets: &Assets, inp: &GameInput) {
        // Idle auto-death: original FUN_2ae30 compares the current x with its
        // previous history entry at the start of the frame and accumulates
        // time delta; > 900000 ms sets lives to 0 and starts death (2b8cc).
        if self.racket_cx == self.racket_prev_x {
            self.idle_timer_ms += self.frame_dt_ms;
            if self.idle_timer_ms > 900_000.0 {
                self.lives = 0;
                self.start_death();
            }
        } else {
            self.idle_timer_ms = 0.0;
        }

        // FUN_2ae30 history shift at frame start:
        // racket[8]=racket[6]; racket[6]=racket[4]; racket[4]=racket[0].
        let old_x = self.racket_cx;
        self.racket_prev2_x = self.racket_prev_x;
        self.racket_prev_x = old_x;

        // Materialization animation (racket flag bit 1): advances timer and
        // step, clears the flag after size + 8 steps; no input/timers run.
        if self.racket_spawn_anim {
            self.racket_spawn_timer = self.racket_spawn_timer.saturating_sub(1);
            if self.racket_spawn_timer < 1 {
                self.racket_spawn_timer = 4;
                self.racket_spawn_step += 1;
                if self.racket_spawn_step as i32 >= self.racket_size + 8 {
                    self.racket_spawn_anim = false;
                }
            }
            return;
        }

        // Death animation (racket flag bit 0, FUN_2b8cc): timer 4 frames per
        // step; table 0x48eec has six 4-frame shrinking/explosion records and
        // a negative-duration terminator at index 6.
        if self.death_anim {
            self.death_timer = self.death_timer.saturating_sub(1);
            if self.death_timer < 1 {
                self.death_timer = 4;
                let idx = self.death_step as i32 - 11;
                self.death_step += 1;
                if idx >= 6 {
                    // Negative-duration record reached: DAT_4ae24 = 0xff.
                    self.death_step -= 1;
                    self.death_complete = true;
                }
            }
            return;
        }

        // Original timer order inside FUN_2ae30 (after spawn/death returns):
        // size animation, bulb fade, transparency timer.
        self.advance_size_animation();
        if self.bulb_timer > 0 {
            self.bulb_timer -= 1;
        }
        if self.transpa_timer > 0 {
            self.transpa_timer -= 1;
            if self.transpa_timer == 0 {
                for b in self.balls.iter_mut() {
                    if b.transpa && b.y > 0x980 as f32 / 16.0 {
                        b.transpa = false;
                    }
                }
            }
        }

        // Shield / C.A.G. star animation timer (original racket[0x24]/[0x26]).
        if self.shields > 0 || self.cag_timer > 0 {
            self.shield_anim_timer -= 1;
            if self.shield_anim_timer < 1 {
                self.shield_anim_timer = 3;
                self.shield_anim_frame = (self.shield_anim_frame + 1) % 10;
            }
        } else {
            self.shield_anim_frame = 0;
            self.shield_anim_timer = 3;
        }

        let sp = assets.rack.get((9 + self.racket_size.clamp(0, 12)) as usize).unwrap();
        // FUN_0002b954: span = sprite_width - 2; half = span >> 1;
        // min_x = 16 + half; max_x = 0x130 - half.
        let span = (sp.w as i32 - 2).max(0);
        let half = (span >> 1) as f32;
        let min_x = LEFT + half;
        let max_x = RIGHT - half;
        // FUN_0002ba3c: normal/horde y is locked at 0xbc (188); only the
        // Reactor handler installs 0x18..0xbc (24..188) bounds. Horde sets
        // the rocket-motor flag after 2ba3c, so it does not widen the bounds.
        let jetpack = self.reactor;
        let min_y = if jetpack { 0x18 as f32 } else { 0xbc as f32 };
        let max_y = 0xbc as f32;

        // C.A.G. branch (racket flag bit 8). Original decrements the timer,
        // clears the flag at <=0 but still performs tracking this frame.
        if self.cag_timer > 0 {
            self.cag_timer -= 1;
            let mut target_x = self.racket_cx;
            // Original FUN_2ae30 stores the selected y in pixels (`di`) but
            // compares the next ball's fixed-point 1/16 y directly against it
            // (`cmp dx, di`), while pickups are compared in pixels. Emulate
            // that mixed-unit selection rather than simply taking the lowest
            // ball.
            let mut best_y = 0i32;
            let mut found = false;
            for b in &self.balls {
                let fixed_y = (b.y * 16.0).floor() as i32;
                if !b.glued && fixed_y > best_y {
                    best_y = fixed_y >> 4;
                    target_x = b.x.floor();
                    found = true;
                }
            }
            // Original FUN_2ae30 only scans pickups when the first ball's vy
            // is negative (DAT_4acd4[3] < 0); the ball scan above is always
            // performed. If no balls exist the original reads stale memory;
            // Rust conservatively skips the pickup scan in that rare case.
            let scan_pickups = self.balls.first().map_or(false, |b| b.vy < 0.0);
            if scan_pickups {
                for p in &self.pickups {
                    let excluded = matches!(p.spell, 1 | 3 | 4 | 9 | 11 | 14 | 18 | 22);
                    if !excluded && p.y.floor() as i32 > best_y {
                        best_y = p.y.floor() as i32;
                        target_x = p.x.floor();
                        found = true;
                    }
                }
            }
            if found {
                let diff = target_x - self.racket_cx;
                if diff > 0.0 {
                    self.racket_cx += diff.min(8.0);
                } else if diff < 0.0 {
                    self.racket_cx += diff.max(-8.0);
                }
            }
            self.racket_cx = self.racket_cx.clamp(min_x, max_x).round();
            if self.racket_cy < max_y {
                self.racket_cy = (self.racket_cy + 5.0).min(max_y).round();
            }
            self.racket_cy = self.racket_cy.clamp(min_y, max_y).round();
            return;
        }

        // Cage branch (racket flag byte1 bit 0): original decrements the
        // timer and returns frozen regardless; when it reaches <=0 it clears
        // the flag and clamps position, so input resumes on the next frame.
        if self.cage_timer > 0 {
            self.cage_timer -= 1;
            if self.cage_timer < 0 {
                self.cage_timer = 0;
            }
            return;
        }

        // Normal pointer / arrows / joystick movement. The mouse pointer is
        // clamped to the installed racket pointer bounds (equivalent to the
        // original 1e6cc/1e774 mouse bounds), then arrow keys adjust it.
        let mut tx = if inp.mouse_valid {
            inp.mouse_x.round()
        } else {
            self.racket_cx
        };
        let mut ty = if inp.mouse_valid {
            inp.mouse_y.round()
        } else {
            self.racket_cy
        };
        tx = tx.clamp(min_x, max_x);
        ty = ty.clamp(min_y, max_y);
        if inp.left_arrow { tx = (tx - 4.0).max(min_x); }
        if inp.right_arrow { tx = (tx + 4.0).min(max_x); }
        if inp.up_arrow { ty = (ty - 3.0).max(min_y); }
        if inp.down_arrow { ty = (ty + 3.0).min(max_y); }
        tx = tx.clamp(min_x, max_x);
        ty = ty.clamp(min_y, max_y);
        if inp.mouse_valid || inp.left_arrow || inp.right_arrow || inp.up_arrow || inp.down_arrow {
            self.pointer_x = tx;
            self.pointer_y = ty;
            self.pointer_valid = true;
        }

        // Bier inversion (racket flag bit 0x10): original decrements the
        // timer, then positions the racket at mirror_x = min_x+max_x-pointer_x
        // and y=pointer_y. Even on the frame the timer reaches 0 the racket is
        // still placed at the mirrored position; normal following resumes on
        // the next frame. During the final 0x20 frames draw_racket flickers.
        let invert_active = self.invert_timer > 0;
        if invert_active {
            self.invert_timer -= 1;
            let mirrored = (min_x + max_x) - tx;
            self.racket_cx = mirrored.clamp(min_x, max_x).round();
            self.racket_cy = ty.clamp(min_y, max_y).round();
            return;
        }

        self.racket_cx = tx.round();
        self.racket_cy = ty.round();
    }

    fn update_weapon(&mut self, _assets: &Assets, inp: &GameInput) {
        let (kind, cooldown, cooldown_total, speed, max_shots) = match &self.weapon {
            Some(w) => (w.kind, w.cooldown, w.cooldown_total, w.speed, w.max_shots),
            None => return,
        };
        // Original FUN_2cb00 firing condition uses press-edge events:
        // FUN_1e268(2) right mouse click, FUN_107d4(6) Control key press,
        // joystick button 0x20, or racket flag 0x8 (C.A.G. auto-fire).
        let want_shoot = inp.right_pressed || inp.ctrl_pressed || self.cag_timer > 0;
        // Exact FUN_2cb00 timing: while cooldown != 0 it is decremented and
        // firing is not attempted; once it reaches 0 it stays 0 until a shot
        // is fired (new cooldown = cooldown_total). This makes the post-fire
        // gap cooldown_total + 1 frames, and firing becomes ready on the frame
        // after the last decrement reaches zero.
        if cooldown != 0 {
            if let Some(w) = self.weapon.as_mut() {
                w.cooldown -= 1;
            }
        } else if want_shoot && self.shots.len() < max_shots {
            // Original FUN_2d38c receives racket.x/racket.y (queue coords).
            self.shots.push(Shot {
                x: self.racket_cx, y: self.racket_cy,
                vx: 0.0, vy: -speed,
                kind,
            });
            let snd = match kind { 0 => 43, 1 => 44, _ => 42 };
            self.sfx(snd);
            if let Some(w) = self.weapon.as_mut() {
                w.cooldown = cooldown_total;
            }
        }
    }

    fn update_enemies(&mut self, assets: &Assets) {
        // ---- spawn block (start of original FUN_2e350) ----
        match self.phase {
            Phase::Normal => {
                if self.spawn_interval > 0 {
                    // Original checks DAT_4ae14 == 0x37 (55) before decrementing.
                    if self.spawn_timer == 55 {
                        self.spawn_effect(EffectKind::DoorRocket, 144.0, 16.0, 0.0, 0.0);
                    }
                    self.spawn_timer -= 1;
                    if self.spawn_timer <= 0 {
                        self.spawn_timer = self.spawn_interval.max(1);
                        if self.spawn_cycle > 7 {
                            self.spawn_cycle -= 8;
                        }
                        let t = self.spawn_types[self.spawn_cycle % 8] as usize;
                        self.spawn_cycle = (self.spawn_cycle + 1) % 8;
                        // FUN_2e8d4 itself enforces the 8-enemy cap; the spawn
                        // cycle and timer still advance when full.
                        self.spawn_enemy(assets, t.min(7), 160.0, 16.0);
                    }
                }
            }
            Phase::Horde => {
                // Original horde spawn gate: DAT_4adf2 - active_enemies >= 1.
                if self.horde_remaining > self.enemies.len() {
                    let interval = [120, 110, 100, 90, 80, 70]
                        [self.horde_ordinal.saturating_sub(1).min(5)];
                    // Original checks DAT_4ae14 == 0x16 (22) before decrement.
                    if self.horde_spawn_timer == 22 {
                        self.spawn_effect(EffectKind::DoorRocketBoss, 144.0, 16.0, 0.0, 0.0);
                    }
                    self.horde_spawn_timer -= 1;
                    if self.horde_spawn_timer <= 0 {
                        self.horde_spawn_timer = interval;
                        // Every horde spawn cycle drops a knife at (160,32),
                        // even if the enemy cap is full.
                        self.spawn_pickup(assets, 1, 1, 160.0, 32.0);
                        let mut etype = self.rand_range(8) as usize;
                        if etype == 5 {
                            etype = 0;
                        }
                        self.spawn_enemy(assets, etype, 160.0, 16.0);
                    }
                }
            }
            Phase::Boss => {}
        }

        let r_hit = self.racket_hit_rect(assets);
        let g_hit = if self.spectre { Some(self.ghost_hit_rect(assets)) } else { None };
        let frame_now = self.frame;
        let bottom_limit = if self.phase == Phase::Horde { 0x98 as f32 } else { 0xc8 as f32 };

        let mut i = 0;
        while i < self.enemies.len() {
            // ---- direction timer + movement (FUN_2e350 exact order):
            // decrement timer, move by current vx/vy, then if timer < 1 pick
            // a new 0..511 timer, flip velocity by frame bits and (in horde)
            // drop a knife at the post-movement enemy coordinates. ----
            {
                let e = &mut self.enemies[i];
                e.move_timer -= 1;
                e.x += e.vx;
                e.y += e.vy;
            }
            let mut horde_drop_at: Option<(f32, f32)> = None;
            if self.enemies[i].move_timer < 1 {
                let r = self.rand();
                let e = &mut self.enemies[i];
                e.move_timer = ((r & 0xffff) >> 7) as i32;
                if (frame_now & 0x20) == 0 {
                    if (frame_now & 0x08) != 0 {
                        e.vy = -e.vy;
                    }
                } else {
                    e.vx = -e.vx;
                }
                if self.phase == Phase::Horde {
                    horde_drop_at = Some((e.x, e.y));
                }
            }
            if let Some((dx, dy)) = horde_drop_at {
                self.spawn_pickup(assets, 1, 1, dx, dy);
            }

            // ---- animation script (FUN_21270: first call advances timer 0
            // to record 0 and sets its duration) ----
            {
                let e = &mut self.enemies[i];
                if !e.started {
                    e.started = true;
                    e.frame = 0;
                    e.timer = ENEMY_ANIMS[e.etype][0].1 as i32;
                } else {
                    e.timer -= 1;
                    if e.timer < 1 {
                        e.frame = (e.frame + 1) % ENEMY_ANIMS[e.etype].len();
                        e.timer = ENEMY_ANIMS[e.etype][e.frame].1 as i32;
                    }
                }
                let (sidx, _) = ENEMY_ANIMS[e.etype][e.frame];
                let sp = assets.nmy.get(sidx as usize).unwrap();
                e.w = sp.w as f32;
                e.h = sp.h as f32;
                e.dx = sp.dx;
                e.dy = sp.dy;
            }

            let full = self.enemy_full_rect(assets, i);
            let (etype, hit, hp) = {
                let e = &self.enemies[i];
                (e.etype, e.hit, e.hp)
            };
            // Original condition: `(enemy.flags & 2) == 0 || enemy.hp > 0`.
            let dying = hit && hp <= 0;

            if !dying {
                // Wall flips (original checks sprite box; flips velocity only,
                // no position clamp).
                {
                    let e = &mut self.enemies[i];
                    if full.x1 < 0x11 as f32 && e.vx < 0.0 { e.vx = -e.vx; }
                    if full.x2 > 0x12f as f32 && e.vx > 0.0 { e.vx = -e.vx; }
                    if full.y1 < 0x19 as f32 && e.vy < 0.0 { e.vy = -e.vy; }
                    if full.y2 >= bottom_limit && e.vy > 0.0 { e.vy = -e.vy; }
                }

                let hit_main = Self::rects_overlap(&full, &r_hit);
                let hit_ghost = g_hit
                    .as_ref()
                    .map(|g| Self::rects_overlap(&full, g))
                    .unwrap_or(false);
                let mut kill = false;
                if hit_main {
                    if etype == 2 {
                        // Picus Vulgarus: FUN_2e350 only calls the Knife
                        // handler FUN_2d7e8 when the C.A.G. flag (0x8) is
                        // clear. It plays SFX 0x1b and decrements shields; if
                        // shields becomes < 0 the racket death animation
                        // starts and the enemy survives this frame (unless the
                        // ghost paddle also overlaps).
                        if self.cag_timer == 0 {
                            self.sfx(27); // 0x1b Knife SFX
                            self.shields -= 1;
                            if self.shields < 0 {
                                self.start_death();
                                if !hit_ghost {
                                    kill = false;
                                } else {
                                    kill = true;
                                }
                            } else {
                                kill = true;
                            }
                        } else {
                            kill = true;
                        }
                    } else {
                        kill = true;
                    }
                } else if hit_ghost {
                    kill = true;
                }
                if kill {
                    self.remove_enemy_scored(i, assets);
                    // index i now points to the next enemy
                } else {
                    i += 1;
                }
            } else {
                // Shot/ball-killed enemy: no wall/paddle collision, detonates
                // and scores/drops at its post-movement position.
                self.remove_enemy_scored(i, assets);
                // index i now points to next enemy
            }
        }
    }

    fn ball_sprite_idx(&self, b: &Ball) -> usize {
        let transpa = b.transpa || b.transpa_draw;
        let base = if transpa { 13 } else if self.power_active { 7 } else { 1 };
        base + b.size
    }

    /// Original ball bounding box via FUN_21308:
    /// left = floor(ball.x) + sprite.dx, top = floor(ball.y) + sprite.dy,
    /// right = left + w - 2, bottom = top + h - 2.
    fn ball_box(&self, assets: &Assets, b: &Ball) -> (i32, i32, i32, i32) {
        let sp = assets.spell.get(self.ball_sprite_idx(b)).unwrap();
        let qx = b.x.floor() as i32;
        let qy = b.y.floor() as i32;
        let left = qx + sp.dx as i32;
        let top = qy + sp.dy as i32;
        (
            left,
            top,
            left + sp.w as i32 - 2,
            top + sp.h as i32 - 2,
        )
    }

    /// Original FUN_2c6a0/0x2ca31 bounce-axis selection for a probe point
    /// inside brick (col, row). Returns 1 to flip vy (point is closer to a
    /// horizontal face) or 2 to flip vx (point is closer to a vertical face).
    /// The brick is 16x8, so the y offset is doubled and both axes are
    /// mirrored around the nearer edge before comparing.
    fn brick_bounce_axis(px: i32, py: i32, col: i32, row: i32) -> u8 {
        let x_local = px - (16 + col * 16);
        let mut dx = x_local & 0xf;
        if dx > 7 {
            dx = 15 - dx;
        }
        let y_local = py - (24 + row * 8);
        let mut dy = (y_local & 7) * 2;
        if dy > 7 {
            dy = 15 - dy;
        }
        if dx < dy { 2 } else { 1 }
    }

    /// Original FUN_2baf0 anti-stuck nudge after more than 0x14 consecutive
    /// brick probe hits: x += +/-0x40 (4 px), y += 0x80 (8 px) with 50%
    /// probability each, in 1/16-px units.
    fn nudge_stuck_ball(&mut self, b: &mut Ball) {
        if b.hit_count > 0x14 {
            let r = self.rand();
            if (r & 4) == 0 { b.x -= 4.0; } else { b.x += 4.0; }
            let r = self.rand();
            if (r & 0x10) != 0 { b.y += 8.0; }
        }
    }

    fn horde_drop(&mut self, assets: &Assets, x: f32, y: f32) {
        if self.phase != Phase::Horde { return; }
        // Original FUN_2e7dc jump table at 0x2e7c4:
        // r=0,1,6 -> no drop; r=2,3,4 -> Knife (spell 1);
        // r=5 -> Dynamite (spell 0x1b); r=7 -> Shield (spell 0xf).
        let r = self.rand_range(8);
        let spell = match r {
            2 | 3 | 4 => Some(1usize),
            5 => Some(27usize),
            7 => Some(15usize),
            _ => None,
        };
        if let Some(sp) = spell {
            self.spawn_pickup(assets, sp, 1, x, y);
        }
    }

    fn remove_enemy_scored(&mut self, ei: usize, assets: &Assets) {
        let (ecx, ecy) = self.enemy_center(ei);
        let (evx, evy) = (self.enemies[ei].vx, self.enemies[ei].vy);
        let (ex, ey) = (self.enemies[ei].x, self.enemies[ei].y);
        self.spawn_enemy_explosion(ecx, ecy, evx, evy);
        self.add_score(3);
        self.sfx(41); // KENMYDET
        self.enemies.remove(ei);
        if self.phase == Phase::Horde && self.horde_remaining > 0 {
            self.horde_remaining -= 1;
        }
        self.horde_drop(assets, ex, ey);
    }

    fn teleport_ball(&mut self, b: &mut Ball, idx: usize) {
        let btype = self.cells[idx].btype;
        let dest = if btype == 0xf8 { self.tele_b } else { self.tele_a };
        if let Some(di) = dest {
            let col = di % 18;
            let row = di / 18;
            let src_x = 16.0 + (idx % 18) as f32 * 16.0;
            let src_y = 24.0 + (idx / 18) as f32 * 8.0;
            let dst_x = 16.0 + col as f32 * 16.0;
            let dst_y = 24.0 + row as f32 * 8.0;
            b.x += dst_x - src_x;
            b.y += dst_y - src_y;
            // Original teleport exit kick: vy<1/16 -> y-=8 else y+=8;
            // vx<1/16 -> x-=16 if negative else x+=16.
            if b.vy < 1.0 / 16.0 { b.y -= 8.0; } else { b.y += 8.0; }
            if b.vx < 1.0 / 16.0 {
                if b.vx < 0.0 { b.x -= 16.0; } else { b.x += 16.0; }
            }
        }
    }

    fn update_balls(&mut self, assets: &Assets, inp: &GameInput) {
        let mut bi = 0;
        let mut released_one = false;
        while bi < self.balls.len() {
            if self.balls[bi].glued {
                // Original glued branch (ball flag bit 0): y follows racket.y;
                // x is stored relative to racket.x. Release checks mouse LMB,
                // Space or C.A.G. flag and materialization flag clear, and
                // releases at most one glued ball per frame (local_c). A ball
                // released this frame does not move until the next update.
                let press = inp.left_pressed || inp.space_pressed || self.cag_timer > 0;
                let can_release = !self.racket_spawn_anim;
                let b = &mut self.balls[bi];
                b.transpa_draw = false;
                b.x = self.racket_cx + b.glue_dx;
                b.y = self.racket_cy;
                if can_release && press && !released_one {
                    b.glued = false;
                    released_one = true;
                }
                bi += 1;
                continue;
            }
            let mut b = self.balls[bi].clone();
            // Capture the sprite choice made from flag bit 2 before the cutoff
            // clears it; original keeps this frame's already-selected sprite.
            b.transpa_draw = b.transpa;
            // Original FUN_2baf0 clears the per-ball transparency flag at loop
            // start (before movement) when the racket transpa flag is clear and
            // the ball is already below y=0x980 (152 px).
            if b.transpa && self.transpa_timer == 0 && b.y > 0x980 as f32 / 16.0 {
                b.transpa = false;
            }
            // Original moves once per frame in 1/16-px fixed point.
            b.x += b.vx;
            b.y += b.vy;

            // Original removal gate: fixed-point x in [0, 0x1401), y in [0, 0xdc1).
            if b.x < 0.0 || b.x >= 0x1401 as f32 / 16.0 ||
               b.y < 0.0 || b.y >= 0xdc1 as f32 / 16.0 {
                self.balls.remove(bi);
                continue;
            }

            let (left, top, right, bottom) = self.ball_box(assets, &b);

            // Walls: original checks the sprite box against 0x11/0x12f/0x19
            // and flips velocity without snapping position.
            if left < 0x11 && b.vx < 0.0 {
                b.vx = -b.vx;
                self.spawn_effect(EffectKind::WallSpark, 16.0, b.y.floor(), 0.0, 0.0);
                self.sfx(38);
            }
            if right > 0x12f && b.vx > 0.0 {
                b.vx = -b.vx;
                self.spawn_effect(EffectKind::WallSpark, 304.0, b.y.floor(), 0.0, 0.0);
                self.sfx(38);
            }
            if top < 0x19 && b.vy < 0.0 {
                b.vy = -b.vy;
                self.spawn_effect(EffectKind::WallSpark, b.x.floor(), 24.0, 0.0, 0.0);
                self.sfx(38);
            }

            // Paddle collision: original gate ball_top < 0xbf (191), vy >= 0,
            // and inclusive sprite-box overlap with the 11-px high hitbox.
            if top < 0xbf && b.vy >= 0.0 {
                let p = self.paddle_rect(assets);
                let y_ok = p.y1 <= bottom as f32 && (top as f32) <= p.y2;
                if y_ok {
                    let x_overlap_paddle =
                        !((right as f32) < p.x1 || p.x2 < (left as f32));
                    if x_overlap_paddle {
                        if self.glue_active && self.cag_timer == 0 {
                            // Preserve the exact contact x relative to the
                            // racket queue x; ball.y snaps to racket.y next
                            // frame (original writes relative fixed-point x).
                            b.glue_dx = b.x - self.racket_cx;
                            b.glued = true;
                        } else if self.cag_timer > 0 && b.vx == 0.0 {
                            b.vx -= 4.0 / 16.0;
                        }
                        if b.transpa && self.transpa_timer == 0 {
                            b.transpa = false;
                        }
                        self.sfx(if self.weapon.is_some() { 36 } else { 39 });

                        let old_vy = b.vy;
                        let slide = ((self.racket_cx - self.racket_prev2_x).round() as i32)
                            .clamp(-24, 24);
                        let central = (p.x1 + 3.0) < right as f32 &&
                                      (left as f32) < (p.x2 - 3.0);
                        if central {
                            // Vertical bounce + slide-effect vx kick:
                            // vx += delta*2 + (delta>>1) in 1/16-px units,
                            // clamped to +/-32 (2 px/frame).
                            b.vy = -b.vy;
                            b.y -= old_vy;
                            let add_units = slide * 2 + (slide >> 1);
                            b.vx += add_units as f32 / 16.0;
                            b.vx = b.vx.clamp(-2.0, 2.0);
                        } else if p.x1 + 3.0 >= right as f32 {
                            // Left edge: reflect vx if moving right, then flip vy.
                            if b.vx > 0.0 { b.vx = -b.vx; }
                            b.vy = -b.vy;
                            b.y -= old_vy;
                        } else {
                            // Right edge: reflect vx if moving left, then flip vy.
                            if b.vx < 0.0 { b.vx = -b.vx; }
                            b.vy = -b.vy;
                            b.y -= old_vy;
                        }
                    } else if self.spectre {
                        let (gx1, gx2) = self.ghost_x_bounds(assets);
                        if gx1 <= right as f32 && (left as f32) <= gx2 {
                            self.sfx(39);
                            let old_vy = b.vy;
                            let slide = ((self.racket_cx - self.racket_prev2_x).round() as i32)
                                .clamp(-24, 24);
                            let central = (gx1 + 3.0) < right as f32 &&
                                          (left as f32) < (gx2 - 3.0);
                            if central {
                                b.vy = -b.vy;
                                b.y -= old_vy;
                                let add_units = slide * 2 + (slide >> 1);
                                b.vx += add_units as f32 / 16.0;
                                b.vx = b.vx.clamp(-2.0, 2.0);
                            } else if gx1 + 3.0 >= right as f32 {
                                if b.vx > 0.0 { b.vx = -b.vx; }
                                b.vy = -b.vy;
                                b.y -= old_vy;
                            } else {
                                if b.vx < 0.0 { b.vx = -b.vx; }
                                b.vy = -b.vy;
                                b.y -= old_vy;
                            }
                        }
                    }
                }
            }

            // Bricks: original ball flag 0x02 (Transpa Ball) skips the whole
            // brick+enemy collision block. Otherwise FUN_2baf0 probes the
            // leading-edge corners of the ball sprite box (three corners,
            // dropping the trailing corner opposite the velocity) against
            // FUN_2c6a0. The original never snaps the ball out of a brick:
            // flipping the velocity changes which edge is probed next frame.
            let mut skip_rest = false;
            if !b.transpa {
                // Corner probe points: flag bit0 = leading in y (top/bottom
                // edge), bit1 = leading in x (left/right edge).  Order:
                // 0 TL, 1 TR, 2 BR, 3 BL.  Original FUN_2baf0 builds these
                // corner flags from the velocity signs.
                let mut pts: [(i32, i32, u8); 4] = [
                    (left, top, 0),
                    (right, top, 0),
                    (right, bottom, 0),
                    (left, bottom, 0),
                ];
                if b.vy < 0.0 {
                    pts[0].2 |= 1;
                    pts[1].2 |= 1;
                } else {
                    pts[2].2 |= 1;
                    pts[3].2 |= 1;
                }
                if b.vx < 0.0 {
                    pts[0].2 |= 2;
                    pts[3].2 |= 2;
                } else if b.vx > 0.0 {
                    pts[1].2 |= 2;
                    pts[2].2 |= 2;
                }

                let mut last_col = -1i32;
                let mut last_row = -1i32;
                let mut results = [0u8; 4];
                let mut zero_count = 0usize;
                let mut nonzero_count = 0usize;

                for i in 0..4usize {
                    if pts[i].2 == 0 {
                        results[i] = 0;
                        continue;
                    }
                    let (px, py) = (pts[i].0, pts[i].1);
                    // FUN_2c6a0 only considers points strictly inside the
                    // 16-row brick field (x 16..303, y 24..151).
                    if !(px > 15 && px < 304 && py > 23 && py < 152) {
                        results[i] = 0;
                        zero_count += 1;
                        continue;
                    }
                    let col = (px - 16) >> 4;
                    let row = (py - 24) >> 3;
                    let res: u8;
                    if col == last_col && row == last_row {
                        // FUN_2c6a0 caches the last brick cell so a second
                        // probe point in the same brick does not hit it again,
                        // but still contributes its bounce normal.
                        res = Self::brick_bounce_axis(px, py, col, row);
                    } else {
                        let idx = row as usize * 18 + col as usize;
                        let bt = self.cells[idx].btype;
                        if bt == 0 {
                            results[i] = 0;
                            zero_count += 1;
                            continue;
                        }
                        if bt == 0xf8 || bt == 0xf9 {
                            self.teleport_ball(&mut b, idx);
                            b.hit_count = b.hit_count.wrapping_add(1);
                            self.nudge_stuck_ball(&mut b);
                            // FUN_2c6a0 returns 3; FUN_2baf0 jumps straight to
                            // the queue/draw stage (skipping the zero-count
                            // reset and all bounce flips).
                            results[i] = 3;
                            nonzero_count += 1;
                            skip_rest = true;
                            break;
                        }
                        let high = (0x91..=0xff).contains(&bt);
                        if high && self.power_active {
                            // Lead ball destroys high bricks directly through
                            // FUN_32840 and keeps flying; no brick sound.
                            self.destroy_brick_force(assets, idx);
                        } else {
                            self.random_brick_sound(bt);
                            self.hit_brick(assets, idx, self.power_active);
                        }
                        let kind = if (1..=0x90).contains(&bt) || (0xfa..=0xff).contains(&bt) {
                            EffectKind::BrickSpark
                        } else {
                            EffectKind::WallSpark
                        };
                        // FUN_2c6a0 places the spark at the probe point.
                        self.spawn_effect(kind, px as f32, py as f32, 0.0, 0.0);
                        last_col = col;
                        last_row = row;
                        res = Self::brick_bounce_axis(px, py, col, row);
                    }
                    results[i] = res;
                    if res == 0 {
                        zero_count += 1;
                    } else {
                        b.hit_count = b.hit_count.wrapping_add(1);
                        self.nudge_stuck_ball(&mut b);
                        nonzero_count += 1;
                    }
                }

                if !skip_rest {
                    if zero_count >= 2 {
                        b.hit_count = 0;
                    }
                    if !self.power_active {
                        let mut flip_vx = false;
                        let mut flip_vy = false;
                        // Original uses the corner flag (which velocity axes the
                        // corner leads in) to choose the bounce axis; only a
                        // flag-3 corner with a single nonzero probe uses the
                        // FUN_2c6a0 return value (1 = flip vy, otherwise vx).
                        for i in 0..4usize {
                            if results[i] == 0 {
                                continue;
                            }
                            match pts[i].2 {
                                1 => flip_vy = true,
                                2 => flip_vx = true,
                                3 => {
                                    // FUN_2baf0: a flag-3 corner only contributes
                                    // when it is the sole nonzero probe; then the
                                    // FUN_2c6a0 return axis decides (1 = vy, 2 = vx).
                                    // With multiple nonzero probes it contributes
                                    // no flip (the face probes already set the axis).
                                    if nonzero_count == 1 {
                                        if results[i] == 1 { flip_vy = true; } else { flip_vx = true; }
                                    }
                                }
                                _ => {}
                            }
                        }
                        if flip_vx { b.vx = -b.vx; }
                        if flip_vy { b.vy = -b.vy; }
                    }
                }
            }

            // Enemies: Transpa Ball passes straight through them, and the
            // teleporter early-out also skips this block for the frame.
            if !b.transpa && !skip_rest {
                let br = Rect {
                    x1: left as f32, y1: top as f32,
                    x2: right as f32, y2: bottom as f32,
                };
                let mut ei = 0;
                while ei < self.enemies.len() {
                    // Original ball-enemy test uses the shrunk enemy hitbox
                    // (FUN_21354) against the full ball sprite box.
                    let er = self.enemy_hit_rect(assets, ei);
                    if Self::rects_overlap(&br, &er) {
                        // Original sets enemy hp=0 and flag bit 2, adds
                        // (ball.vx >> 4, ball.vy >> 4) in pixels to the enemy's
                        // velocity, then (unless Power Ball is active) bounces.
                        let units_x = (b.vx * 16.0).round() as i32;
                        let units_y = (b.vy * 16.0).round() as i32;
                        {
                            let e = &mut self.enemies[ei];
                            e.hp = 0;
                            e.hit = true;
                            e.vx += (units_x >> 4) as f32;
                            e.vy += (units_y >> 4) as f32;
                        }
                        if !self.power_active {
                            if (self.frame & 0x10) == 0 { b.vx = -b.vx; } else { b.vy = -b.vy; }
                            if b.vx == 0.0 {
                                b.vx -= 4.0 / 16.0;
                            } else {
                                let strength = if (self.frame & 1) != 0 { -2 } else { 2 };
                                b.vx = Self::adjust_ball_axis(b.vx, strength, true);
                            }
                        }
                        // Original loops through all enemies; the hit enemy is
                        // detonated/scored/dropped later in FUN_2e350.
                    }
                    ei += 1;
                }
            }
            self.balls[bi] = b;
            bi += 1;
        }
    }

    /// Returns true if the brick was destroyed.
    fn hit_brick(&mut self, assets: &Assets, idx: usize, power_active: bool) -> bool {
        let (flags, btype) = (self.cells[idx].flags, self.cells[idx].btype);
        if btype == 0 { return false; }
        let col = idx % 18;
        let row = idx / 18;
        let bx = 16.0 + col as f32 * 16.0;
        let by = 24.0 + row as f32 * 8.0;

        // Power Ball (original racket flag byte1 0x10) destroys all high-type
        // bricks 0x91..0xff directly via FUN_32840 (including indestructible,
        // death and temporary bricks), without bounce-stage side effects.
        if power_active && (0x91..=0xff).contains(&btype) {
            self.add_score(1);
            self.cells[idx].btype = 0;
            self.cells[idx].flags = 0;
            return true;
        }

        // Death bricks: normal hit shrinks the racket by one (original calls
        // Extender with strength -1, so the target is current size - 1).
        if (0xf5..=0xf7).contains(&btype) {
            self.racket_target_size = (self.racket_size - 1).clamp(0, 12);
            self.racket_size_anim = self.racket_target_size != self.racket_size;
            self.racket_size_timer = 3;
            return false;
        }
        // Indestructible bricks stop the ball.
        if (0x91..=0xf4).contains(&btype) {
            return false;
        }
        // Temporary bricks lose one HP, then vanish "for a while" and are
        // restored by the original FUN_2eb44/FUN_2e9d0 respawn queue after
        // the per-type delay table [350,350,420,490,560,630] frames.
        if (0xfa..=0xff).contains(&btype) {
            let hp = flags >> 2;
            if hp <= 1 {
                // FUN_2c6a0 temporary-brick branch awards 2 << score_exp.
                self.add_score(2);
                let delay = [350, 350, 420, 490, 560, 630][(btype - 0xfa) as usize];
                self.temp_respawns.push(TempRespawn { cell: idx, btype, timer: delay });
                // Original FUN_32840 only clears the tile type byte; the low
                // 2 flag bits are preserved for FUN_2ea7c's respawn setup.
                self.cells[idx].btype = 0;
                self.cells[idx].flags = flags & 3;
                return true;
            } else {
                self.cells[idx].flags = (flags & 3) | ((hp - 1) << 2);
                return false;
            }
        }

        // Normal and spell bricks (1..=0x90)
        if (1..=0x90).contains(&btype) {
            let dec = (0x11..=0x30).contains(&btype) || (0x41..=0x60).contains(&btype) || (0x71..=0x90).contains(&btype);
            if dec {
                self.cells[idx].btype = btype - 0x10;
                return false;
            }
            // destroyed
            self.add_score(1);
            self.cells[idx].btype = 0;
            self.cells[idx].flags = 0;
            self.breakable -= 1;
            if (0x31..=0x60).contains(&btype) {
                let spell_1based = flags >> 2;
                let strength = (flags & 3) + 1;
                if (1..=28).contains(&spell_1based) {
                    let spell = (spell_1based - 1) as usize;
                    self.spawn_pickup(assets, spell, strength, bx + 8.0, by + 4.0);
                }
            }
            return true;
        }
        false
    }

    /// Original FUN_32840 direct destruction used by the heavy shot (kind 2):
    /// any non-teleporter brick is destroyed in one hit and the shot pierces.
    fn destroy_brick_force(&mut self, assets: &Assets, idx: usize) -> bool {
        let (flags, btype) = (self.cells[idx].flags, self.cells[idx].btype);
        if btype == 0 || btype == 0xf8 || btype == 0xf9 { return false; }
        let col = idx % 18;
        let row = idx / 18;
        let bx = 16.0 + col as f32 * 16.0;
        let by = 24.0 + row as f32 * 8.0;
        self.add_score(1);
        if (1..=0x90).contains(&btype) {
            self.breakable -= 1;
            if (0x31..=0x60).contains(&btype) {
                let spell_1based = flags >> 2;
                let strength = (flags & 3) + 1;
                if (1..=28).contains(&spell_1based) {
                    self.spawn_pickup(assets, (spell_1based - 1) as usize, strength, bx + 8.0, by + 4.0);
                }
            }
        }
        self.cells[idx].btype = 0;
        self.cells[idx].flags = 0;
        true
    }

    fn update_shots(&mut self, assets: &Assets) {
        let mut si = 0;
        while si < self.shots.len() {
            let (vx, vy) = (self.shots[si].vx, self.shots[si].vy);
            self.shots[si].x += vx;
            self.shots[si].y += vy;
            let s = self.shots[si].clone();
            let r = self.shot_rect(assets, &s);
            // Original FUN_2cb00 bounds gate:
            // right<0x141, left>-1, bottom<0xdd, top>0x13.
            if !(r.x2 < 0x141 as f32 && r.x1 > -1.0 &&
                 r.y2 < 0xdd as f32 && r.y1 > 0x13 as f32) {
                if s.kind == 2 {
                    self.spawn_effect(EffectKind::EnemyExplosion, s.x, s.y, 0.0, 0.0);
                } else {
                    self.spawn_effect(EffectKind::WallSpark, s.x, s.y, 0.0, 0.0);
                }
                self.shots.remove(si);
                continue;
            }
            let heavy = s.kind == 2;
            let mut consumed = false;
            // Enemies first, matching FUN_2cb00: full shot sprite rect
            // (FUN_21308) against the enemy shrunk hitbox (FUN_21354).
            let mut ei = 0;
            while ei < self.enemies.len() {
                let er = self.enemy_hit_rect(assets, ei);
                if Self::rects_overlap(&r, &er) {
                    // Original FUN_2cb00: mark enemy flag bit 2; kind 2 zeroes
                    // hp, kind 1 subtracts 4, kind 0 subtracts 1; if hp < 1
                    // add (shot vertical velocity >> 1) to enemy vy. Death and
                    // scoring/drops happen later in FUN_2e350, not here.
                    let knock = (s.vy as i32) >> 1;
                    {
                        let e = &mut self.enemies[ei];
                        e.hit = true;
                        if s.kind == 2 {
                            e.hp = 0;
                        } else {
                            e.hp -= match s.kind { 0 => 1, 1 => 4, _ => 1 };
                        }
                        if e.hp < 1 {
                            e.vy += knock as f32;
                        }
                    }
                    if !heavy {
                        // Non-heavy shot is consumed on the first enemy and
                        // spawns the shot-impact effect at its box center
                        // (scripts 0x4908c -> EffectKind::BrickSpark).
                        let cx = ((r.x1 + r.x2) / 2.0).floor();
                        let cy = ((r.y1 + r.y2) / 2.0).floor();
                        self.spawn_effect(EffectKind::BrickSpark, cx, cy, 0.0, 0.0);
                        consumed = true;
                        break;
                    }
                    // Heavy shot pierces and keeps scanning all enemies.
                }
                ei += 1;
            }
            // Bricks, only if no enemy consumed the shot. FUN_2cb00 uses
            // the shot's centre row and scans the brick columns covered by
            // its x span left-to-right (not the full sprite rectangle).
            if !consumed {
                let cy = ((r.y1 + r.y2) * 0.5) as i32;
                if cy > 0x17 && cy < 0x99 && r.x2 > 0xf as f32 && r.x1 < 0x131 as f32 {
                    let row = (((cy - 24) >> 3).clamp(0, 15)) as usize;
                    let c0 = (((r.x1 - 16.0) as i32) >> 4).clamp(0, 17);
                    let c1 = (((r.x2 - 16.0) as i32) >> 4).clamp(0, 17);
                    for col in c0..=c1 {
                        let idx = row * 18 + col as usize;
                        let bt = self.cells[idx].btype;
                        if bt == 0 { continue; }
                        if bt == 0xf8 || bt == 0xf9 {
                            // FUN_2cb00 teleports a shot through the paired
                            // teleporter, shifts it up by 8 px, and stops
                            // scanning bricks for this frame.
                            let dest = if bt == 0xf8 { self.tele_b } else { self.tele_a };
                            if let Some(di) = dest {
                                let src_x = 16.0 + col as f32 * 16.0;
                                let src_y = 24.0 + row as f32 * 8.0;
                                let dst_x = 16.0 + (di % 18) as f32 * 16.0;
                                let dst_y = 24.0 + (di / 18) as f32 * 8.0;
                                self.shots[si].x = s.x + (dst_x - src_x);
                                self.shots[si].y = s.y + (dst_y - src_y) - 8.0;
                            }
                            break;
                        }
                        let bx1 = 16.0 + col as f32 * 16.0;
                        let by1 = 24.0 + row as f32 * 8.0;
                        let is_breakable = (1..=0x90).contains(&bt) || (0xfa..=0xff).contains(&bt);
                        let effect_kind = if is_breakable { EffectKind::BrickSpark } else { EffectKind::WallSpark };
                        self.spawn_effect(effect_kind, bx1 + 8.0, by1 + 4.0, 0.0, 0.0);
                        if heavy {
                            // Heavy shot destroys any brick through FUN_32840
                            // and keeps flying left-to-right through the row.
                            self.destroy_brick_force(assets, idx);
                            continue;
                        }
                        self.random_brick_sound(bt);
                        self.hit_brick(assets, idx, false);
                        // Original FUN_2cb00 continues scanning all covered
                        // columns and removes the shot after the loop, so a
                        // wide shot can hit multiple adjacent bricks.
                        consumed = true;
                        continue;
                    }
                }
            }
            if consumed {
                self.shots.remove(si);
            } else {
                si += 1;
            }
        }
    }

    /// Applies pickups; a fatal Knife starts the racket death animation via
    /// FUN_2b8cc (lives are deducted after the animation in update_play).
    fn update_pickups(&mut self, assets: &Assets, _inp: &GameInput) -> bool {
        // Original pickup handler uses the full racket sprite box (FUN_21308)
        // and the pickup's current animated sprite full box.
        let r_rect = self.racket_full_rect(assets);
        let speed = if self.phase == Phase::Normal { 1.0 } else { 2.0 };
        let mut i = 0;
        while i < self.pickups.len() {
            let (spell, strength, frame, x, y) = {
                let p = &mut self.pickups[i];
                if !p.started {
                    p.started = true;
                    p.frame = 0;
                    p.timer = SPELL_ICONS[p.spell][0].1 as i32;
                } else {
                    p.timer -= 1;
                    if p.timer < 1 {
                        p.frame = (p.frame + 1) % SPELL_ICONS[p.spell].len();
                        p.timer = SPELL_ICONS[p.spell][p.frame].1 as i32;
                    }
                }
                p.y += speed;
                let (sidx, _) = SPELL_ICONS[p.spell][p.frame];
                if let Some(sp) = assets.spell.get(sidx as usize) {
                    p.w = sp.w as f32; p.h = sp.h as f32;
                }
                (p.spell, p.strength, p.frame, p.x, p.y)
            };
            // Original valid pickup bounds: -1 < x < 0x141, -1 < y < 0xd9.
            if x < 0.0 || x >= 0x141 as f32 || y < 0.0 || y >= 0xd9 as f32 {
                self.pickups.remove(i);
                continue;
            }
            let (sidx, _) = SPELL_ICONS[spell][frame];
            let sp = assets.spell.get(sidx as usize).unwrap();
            let pr = Self::full_sprite_rect(sp, x, y);
            // Original FUN_2d470 re-checks the racket spawn/death flags inside
            // the loop for each pickup, and invokes the spell handler before
            // awarding the pickup's 2-point score.
            let can_collect = !self.racket_spawn_anim && !self.death_anim;
            if can_collect && y < 0xc3 as f32 && Self::rects_overlap(&pr, &r_rect) {
                self.pickups.remove(i);
                self.apply_spell(assets, spell, strength);
                self.add_score(2);
                continue;
            }
            i += 1;
        }
        false
    }

    fn apply_spell(&mut self, assets: &Assets, spell: usize, strength: u8) -> bool {
        if spell >= 28 { return false; }
        let s = strength as i32;
        // Original FUN_2d470 calls the spell function which starts by playing
        // its own KESPLxx sound from KE_MAIN.DIG (id list read from each
        // FUN_0002dxxx prologue). Interrogation (21) recurses and plays only
        // the selected spell's sound.
        if spell != 21 && spell != 1 {
            self.sfx(SPELL_SFX[spell]);
        }
        match spell {
            0 => { // Extender: grow racket toward target, 1 step / 3 frames
                self.racket_target_size = (self.racket_size + s).clamp(0, 12);
                self.racket_size_anim = self.racket_target_size != self.racket_size;
                self.racket_size_timer = 3;
            }
            1 => { // Knife: removes a shield; with no shield/cage-down, kills racket
                if self.cag_timer == 0 || self.shields > 0 {
                    // Original FUN_2d7e8 plays SFX 0x1b only inside this guard.
                    self.sfx(SPELL_SFX[1]);
                    self.shields -= 1;
                    if self.shields < 0 {
                        self.start_death();
                        return true;
                    }
                }
            }
            2 => { // Multiplier: score exponent + strength
                // Original stores a 16-bit signed exponent and masks to 5 bits
                // when computing score; do not clamp to 15.
                self.score_exp = (self.score_exp as i16).wrapping_add(s as i16) as i32;
            }
            3 => { // Bier (inverted controls for 64*strength frames)
                if self.cag_timer == 0 {
                    let add = s * 64;
                    if self.invert_timer == 0 && self.pointer_valid {
                        // Original first-activation immediately re-seats the
                        // racket at (min_x+max_x)-pointer_x, pointer_y, clamped.
                        let sp = assets.rack.get((9 + self.racket_size.clamp(0, 12)) as usize).unwrap();
                        let span = (sp.w as i32 - 2).max(0);
                        let half = (span >> 1) as f32;
                        let min_x = LEFT + half;
                        let max_x = RIGHT - half;
                        let jetpack = self.reactor;
                        let min_y = if jetpack { 0x18 as f32 } else { 0xbc as f32 };
                        let max_y = 0xbc as f32;
                        let px = self.pointer_x.clamp(min_x, max_x);
                        let py = self.pointer_y.clamp(min_y, max_y);
                        let mirrored = (min_x + max_x) - px;
                        self.racket_cx = mirrored.clamp(min_x, max_x).round();
                        self.racket_cy = py.clamp(min_y, max_y).round();
                    }
                    self.invert_timer += add;
                }
            }
            4 => { // Deflater: shrink all balls
                for b in self.balls.iter_mut() { b.size = b.size.saturating_sub(s as usize); }
            }
            5 => { // Glue: 50-frame growth animation (sprites 25..29), then sticky flag
                self.glue_anim_timer = 50;
            }
            6 => { // Bonus Racket (extra lives)
                self.lives += s;
            }
            7 => { // Bonus Ball: one ball at racket top, max 25 balls total
                if self.balls.len() < 25 {
                    // Original FUN_2c560(racket.x, racket.y): spawn one ball at
                    // the racket's queue coordinates, unglued.
                    self.balls.push(Ball {
                        x: self.racket_cx, y: self.racket_cy, vx: INIT_VX, vy: INIT_VY,
                        size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0,
                        transpa_draw: false,
                    });
                }
            }
            8 => { // Pumper: grow all balls (size 0..5)
                for b in self.balls.iter_mut() { b.size = (b.size + s as usize).min(5); }
            }
            9 => { // Bulb: dim screen, strength*128 frames
                self.bulb_timer += s * 128;
            }
            10 => { // Speed Ball: +/- strength*4 (1/16 px) on vx & vy
                if s > 0 {
                    for b in self.balls.iter_mut() { Self::adjust_ball_speed(b, s); }
                }
            }
            11 => { // Slow Ball
                for b in self.balls.iter_mut() { Self::adjust_ball_speed(b, -s); }
            }
            12 => { // C.A.G.: auto-guidance for strength*1024 frames
                self.cag_timer = s * 1024;
                if self.invert_timer > 0 {
                    // Original clears the Bier flag and re-seats the racket
                    // at (min_x+max_x)-pointer_x, pointer_y, clamped.
                    if self.pointer_valid {
                        let sp = assets.rack.get((9 + self.racket_size.clamp(0, 12)) as usize).unwrap();
                        let span = (sp.w as i32 - 2).max(0);
                        let half = (span >> 1) as f32;
                        let min_x = LEFT + half;
                        let max_x = RIGHT - half;
                        let jetpack = self.reactor;
                        let min_y = if jetpack { 0x18 as f32 } else { 0xbc as f32 };
                        let max_y = 0xbc as f32;
                        let px = self.pointer_x.clamp(min_x, max_x);
                        let py = self.pointer_y.clamp(min_y, max_y);
                        let mirrored = (min_x + max_x) - px;
                        self.racket_cx = mirrored.clamp(min_x, max_x).round();
                        self.racket_cy = py.clamp(min_y, max_y).round();
                    }
                }
                self.invert_timer = 0;
                self.cage_timer = 0;
            }
            13 => { // Reactor: vertical racket movement + rocket motor flame
                // Horde init already sets the rocket-motor flag (without
                // widening bounds), so catching Reactor in horde does nothing.
                if self.phase != Phase::Horde && !self.reactor {
                    self.reactor = true;
                    self.racket_cy = 0xbc as f32;
                }
            }
            14 => { // Cage: freezes racket for strength*32 frames
                if self.cag_timer == 0 {
                    self.cage_timer += s * 32;
                }
            }
            15 => { // Shield: adds strength shields; resets star animation if 0
                if self.shields == 0 {
                    self.shield_anim_frame = 0;
                    self.shield_anim_timer = 3;
                }
                self.shields += s;
            }
            16 => { // Canon Shoot (single heavy shot: 15/15, max 1, kind 2, speed 2)
                self.weapon = Some(Weapon { kind: 2, cooldown_total: 15, cooldown: 15, max_shots: 1, speed: 2.0 });
            }
            17 => { // Power Ball: permanent; dark green; destroys high bricks
                self.power_active = true;
            }
            18 => { // Transpa Ball: strength*512 frames, bright green, passes enemies
                self.transpa_timer += s * 512;
                for b in self.balls.iter_mut() { b.transpa = true; }
            }
            19 => { // Spectre: ghost paddle frozen at current x, current y
                self.spectre = true;
                self.spectre_x = self.racket_cx;
            }
            20 => { // Canon Multi Shoot (max 5 shots)
                self.weapon = Some(Weapon { kind: 2, cooldown_total: 15, cooldown: 15, max_shots: 5, speed: 2.0 });
            }
            21 => { // Interrogation point: deterministic frame-based spell choice
                // FUN_2dda0: index = (DAT_4afc0 >> 2) & 31; >=28 -> -28;
                // 1 -> 15 (Shield); 21 -> 19 (Spectre).
                let mut r = ((self.frame >> 2) & 0x1f) as usize;
                if r > 27 { r -= 28; }
                if r == 1 { r = 15; }
                if r == 21 { r = 19; }
                return self.apply_spell(assets, r, strength);
            }
            22 => { // Shrinker: shrink racket toward target, 1 step / 3 frames
                self.racket_target_size = (self.racket_size - s).clamp(0, 12);
                self.racket_size_anim = self.racket_target_size != self.racket_size;
                self.racket_size_timer = 3;
            }
            23 => { // Rapid Shoot (kind 0, 4/4, max1, speed5)
                self.weapon = Some(Weapon { kind: 0, cooldown_total: 4, cooldown: 4, max_shots: 1, speed: 5.0 });
            }
            24 => { // Double Shoot (kind 1, 6/6, max1, speed4)
                self.weapon = Some(Weapon { kind: 1, cooldown_total: 6, cooldown: 6, max_shots: 1, speed: 4.0 });
            }
            25 => { // Rapid Multi Shoot (kind0, max5)
                self.weapon = Some(Weapon { kind: 0, cooldown_total: 4, cooldown: 4, max_shots: 5, speed: 5.0 });
            }
            26 => { // Double Multi Shoot (kind1, max3)
                self.weapon = Some(Weapon { kind: 1, cooldown_total: 6, cooldown: 6, max_shots: 3, speed: 4.0 });
            }
            27 => { // Dynamite: kills every enemy on screen
                // Original zeroes every enemy's hp and sets hit flag bit 2;
                // FUN_2e350 detonates/scores/drops them later this frame.
                for e in self.enemies.iter_mut() {
                    e.hp = 0;
                    e.hit = true;
                }
            }
            _ => {}
        }
        false
    }

    /// Original FUN_2c5bc axis adjustment in 1/16-px fixed-point units.
    /// `strength` follows DAT_4ae1c: positive for speed-up, negative for slow.
    fn adjust_ball_axis(value: f32, strength: i32, is_vx: bool) -> f32 {
        let mut u = value * 16.0;
        let limit = if is_vx { 32.0 } else { 40.0 };
        if is_vx {
            if u < 1.0 {
                // Original vx path only adjusts when u < 0; u == 0 stays 0.
                if u < 0.0 {
                    u = (u - strength as f32 * 4.0).clamp(-limit, -4.0);
                }
            } else {
                u = (u + strength as f32 * 4.0).clamp(4.0, limit);
            }
        } else if u < 1.0 {
            u = (u - strength as f32 * 4.0).clamp(-limit, -4.0);
        } else {
            u = (u + strength as f32 * 4.0).clamp(4.0, limit);
        }
        u / 16.0
    }

    fn adjust_ball_speed(b: &mut Ball, strength: i32) {
        b.vx = Self::adjust_ball_axis(b.vx, strength, true);
        b.vy = Self::adjust_ball_axis(b.vy, strength, false);
    }

    fn update_temp_respawns(&mut self) {
        let mut i = 0;
        while i < self.temp_respawns.len() {
            self.temp_respawns[i].timer -= 1;
            if self.temp_respawns[i].timer < 1 {
                let r = self.temp_respawns[i];
                let hp = [2u8, 2, 3, 3, 4, 4][(r.btype - 0xfa) as usize];
                self.cells[r.cell].btype = r.btype;
                self.cells[r.cell].flags = (self.cells[r.cell].flags & 3) | (hp << 2);
                self.temp_respawns.remove(i);
            } else {
                i += 1;
            }
        }
    }

    fn check_extra_life(&mut self) {
        // FUN_000228c4: every frame if score > threshold, add one life and
        // raise the threshold by 2000 (starting threshold 1999 -> first at 2000).
        if self.next_extra_life < self.score {
            self.next_extra_life = self.next_extra_life.saturating_add(2000);
            self.lives += 1;
            self.sfx(35); // KERAKBIR
        }
    }

    fn enemy_center(&self, i: usize) -> (f32, f32) {
        // Original FUN_2e350 explosion center from the full sprite box:
        // ((left+right)>>1, (bottom+top+10)>>1) with integer coordinates.
        let e = &self.enemies[i];
        let left = e.x.floor() as i32 + e.dx as i32;
        let top = e.y.floor() as i32 + e.dy as i32;
        let right = left + e.w as i32 - 2;
        let bottom = top + e.h as i32 - 2;
        (((left + right) >> 1) as f32, ((top + bottom + 10) >> 1) as f32)
    }

    // ------------------------------------------------------------ horde
    fn start_horde(&mut self, _assets: &Assets, ordinal: usize) {
        self.phase = Phase::Horde;
        self.intro_stage = 0;
        self.intro_frame = 0;
        self.horde_ordinal = ordinal;
        self.horde_total = [15usize, 20, 25, 30, 35, 45][ordinal.saturating_sub(1).min(5)];
        // Original DAT_4adf2 = remaining horde count (decremented on kills only).
        self.horde_remaining = self.horde_total;
        self.horde_spawn_timer = [120,110,100,90,80,70][ordinal.saturating_sub(1).min(5)];
        self.cells.iter_mut().for_each(|c| { c.btype = 0; c.flags = 0; });
        self.temp_respawns.clear();
        self.breakable = 0;
        self.balls.clear();
        self.shots.clear();
        self.pickups.clear();
        self.enemies.clear();
        self.effects.clear();
        self.racket_cx = 0x90 as f32;
        self.racket_cy = 0xbc as f32;
        self.racket_prev_x = self.racket_cx;
        self.racket_prev2_x = self.racket_cx;
        self.racket_size = 3;
        self.racket_target_size = 3;
        self.racket_size_timer = 3;
        self.racket_size_anim = false;
        self.racket_spawn_anim = true;
        self.racket_spawn_step = 0;
        self.racket_spawn_timer = 4;
        self.death_anim = false;
        self.death_complete = false;
        self.death_step = 0;
        self.death_timer = 4;
        self.idle_timer_ms = 0.0;
        self.shield_anim_frame = 0;
        self.shield_anim_timer = 3;
        self.score_exp = 0;
        self.shields = 1;
        self.invert_timer = 0; self.cage_timer = 0; self.glue_active = false; self.glue_anim_timer = 0;
        // horde init sets racket rocket-motor flag but not Reactor flight bounds
        self.reactor = false;
        self.spectre = false;
        self.cag_timer = 0; self.bulb_timer = 0; self.transpa_timer = 0; self.power_active = false;
        self.weapon = Some(Weapon { kind: 0, cooldown_total: 2, cooldown: 4, max_shots: 10, speed: 5.0 });
        self.bg_cycle = (self.level_index + 7) % 41;
        self.sfx(35); // KERAKBIR
    }

    // ------------------------------------------------------------ boss
    fn start_boss(&mut self, _assets: &Assets, boss_id: usize) {
        self.phase = Phase::Boss;
        self.intro_stage = 0;
        self.intro_frame = 0;
        self.racket_spawn_anim = false;
        self.death_anim = false;
        self.death_complete = false;
        self.effects.clear();
        self.temp_respawns.clear();
        self.boss_id = boss_id.clamp(1, 6);
        // Exact table 0x48bda entries for bosses 1..6
        let idx = self.boss_id;
        let max_hp = [0, 200, 250, 275, 300, 325, 350][idx];
        let shot_dmg = [0, 4, 8, 10, 11, 12, 13][idx];
        let burst_shots = [0, 3, 3, 4, 4, 5, 5][idx];
        let cycle = [0, 150, 100, 95, 90, 85, 75][idx];
        self.boss_max_hp = max_hp;
        self.boss_hp = max_hp;
        self.player_hp = 100; // DAT_4b366
        self.boss_bullets.clear();
        self.boss_player_x = 4.0;
        self.boss_player_y = 82.0; // original initial pos 0x52
        self.boss_recoil = 0;
        self.boss_fire_cool = false;
        self.boss_shot_damage = shot_dmg;
        self.boss_mouth_timer = 0;
        self.boss_spacing_timer = 7;
        self.boss_bursts_left = 15;
        self.boss_burst_count = burst_shots;
        self.boss_burst_shots_left = burst_shots;
        self.boss_cycle_timer = cycle;
        self.boss_head_sprite = 28;
        self.boss_prev_player_hp = 100;
        self.boss_prev_boss_hp = max_hp;
        self.boss_end_timer = 3800.0; // original boss-screen init sets 0xed8
        self.boss_explode_timer = 0.0;
        self.boss_end_state = 0;
        self.boss_flash = 0;
        self.boss_flash_draw = 0;
        self.boss_fade = 0.0;
        self.balls.clear();
        self.shots.clear();
        self.pickups.clear();
        self.enemies.clear();
        self.racket_cx = 160.0;
        self.racket_cy = 178.0;
        self.racket_prev_x = self.racket_cx;
        self.racket_prev2_x = self.racket_cx;
        self.racket_size = 3;
        self.racket_target_size = 3;
        self.racket_size_timer = 3;
        self.racket_size_anim = false;
        self.score_exp = 0;
        self.shields = 0;
        self.invert_timer = 0; self.cage_timer = 0; self.glue_active = false; self.glue_anim_timer = 0;
        self.reactor = false; self.spectre = false; self.cag_timer = 0;
        self.bulb_timer = 0; self.transpa_timer = 0; self.power_active = false; self.weapon = None;
    }

    fn spawn_boss_bullet(&mut self, owner: u8, damage: i32, x: f32, y: f32, vx: f32, vy: f32) {
        if self.boss_bullets.len() >= 24 { return; }
        self.boss_bullets.push(BossBullet {
            // Original FUN_2a678 starts timer=0; the first FUN_21270 update
            // sets the first script duration (4 frames). +1 gives the same
            // 4-frame display span with this decrement-after-move update.
            x, y, vx, vy, owner, damage, frame: 0, timer: 5,
        });
    }

    fn boss_bullet_rect(b: &BossBullet, assets: &Assets) -> Rect {
        let sidx = if b.owner == 0 {
            if b.frame % 2 == 0 { 23 } else { 24 }
        } else {
            22
        };
        let sp = assets.monst.get(sidx).unwrap();
        // Original boss bullets use fixed-point 1/16 px coordinates and are
        // converted with >>4 for collision/draw; FUN_2153c uses the full sprite
        // width/height (not w-2) plus the supplied margins.
        let x1 = b.x.floor() + sp.dx as f32;
        let y1 = b.y.floor() + sp.dy as f32;
        Rect { x1, y1, x2: x1 + sp.w as f32, y2: y1 + sp.h as f32 }
    }

    /// Owner-1 (boss projectile) vs player-ship collision in FUN_2a2c8 adds 8
    /// to the bullet x before calling FUN_2153c (`add edx,8` at 0x2a51e):
    /// the ship test box is therefore the normal full sprite rect shifted +8.
    fn boss_bullet_ship_rect(b: &BossBullet, assets: &Assets) -> Rect {
        let mut r = Self::boss_bullet_rect(b, assets);
        r.x1 += 8.0;
        r.x2 += 8.0;
        r
    }

    fn spawn_boss_explosion(&mut self, x: f32, y: f32, vx: f32, vy: f32) {
        self.spawn_effect(EffectKind::BossExplosion, x, y, vx, vy);
    }

    fn update_boss(&mut self, assets: &Assets, inp: &GameInput) -> GameStatus {
        let dt = self.frame_dt_ms;

        // Original boss screen initialization (routine at 0x29800, missed by
        // the decompiler) installs pointer bounds via
        // 1e81c(4, 16, 4, 149): x is locked to 4 and y is bounded 16..149,
        // with initial position 1e854(4, 82). The ship therefore only moves
        // vertically. While the player is dead FUN_29da0 freezes the pointer.
        self.boss_player_x = 4.0;
        if self.player_hp > 0 && inp.mouse_valid {
            self.boss_player_y = inp.mouse_y.round().clamp(16.0, 149.0);
        }

        // 1. Boss head state machine / firing (FUN_2a6ec). New boss bullets
        // enter the projectile array before FUN_2a2c8 moves them this frame.
        self.update_boss_head();

        // 2. All projectiles move / collide / animate (FUN_2a2c8).
        self.update_boss_bullets(assets);

        // 3. Player ship movement / recoil / firing (FUN_2a018). Player
        // bullets spawned here do not move until the next frame.
        self.update_boss_player(inp);

        // 4. Explosion effects update (FUN_2dfc0).
        self.update_effects();

        // 5. Boss win/lose transition detection (FUN_299b8). It checks the
        // previous HUD hp values before FUN_29da0 updates them.
        if self.boss_end_state == 0 {
            if self.player_hp < 1 && self.boss_prev_player_hp > 0 {
                self.boss_end_state = 2;
                self.boss_end_timer = 3800.0; // 0xed8 ms
                self.boss_explode_timer = 0.0;
                self.sfx(34); // 0x22 KERAKDET
            } else if self.boss_hp < 1 && self.boss_prev_boss_hp > 0 {
                self.boss_end_state = 1;
                self.boss_end_timer = 2500.0; // 0x9c4 ms
                self.boss_explode_timer = 0.0;
                self.sfx(32); // 0x20 KESPLDYN
                self.boss_fade = 1.0; // original palette fade-in from black (1dfd0,2)
            }
        }

        // 6. FUN_29da0: clamp hp, update bars/flash/sfx/feedback, decay flash.
        self.boss_hud_feedback();

        // 7. End sequence timers/explosions (milliseconds, using real dt).
        if self.boss_end_state != 0 {
            if self.boss_end_state == 1 && self.boss_fade > 0.0 {
                // Original palette fade step is 2/255 per frame.
                self.boss_fade = (self.boss_fade - 2.0 / 255.0).max(0.0);
            }
            self.boss_explode_timer -= dt;
            self.boss_end_timer -= dt;
            if self.boss_explode_timer < 1.0 {
                if self.boss_hp < 1 {
                    // Two explosions near the monster's mouth: 262/86 +/-30.
                    for _ in 0..2 {
                        let yj = (self.rand_range(61) as i32 - 30) as f32;
                        let xj = (self.rand_range(61) as i32 - 30) as f32;
                        self.spawn_boss_explosion(262.0 + xj, 86.0 + yj, 0.0, 0.0);
                    }
                    self.boss_explode_timer = 66.0; // 0x42 ms
                } else {
                    // Player ship death explosion: pointer_x+4, pointer_y+8
                    // with +/-16 jitter; original draws y jitter first.
                    let yj = (self.rand_range(33) as i32 - 16) as f32;
                    let xj = (self.rand_range(33) as i32 - 16) as f32;
                    let x = 4.0 + 4.0 + xj;
                    let y = self.boss_player_y.round() + 8.0 + yj;
                    self.spawn_boss_explosion(x, y, 0.0, 0.0);
                    self.boss_explode_timer = 500.0; // 0x1f4 ms
                }
            }
            if self.boss_end_timer < 1.0 {
                if self.boss_hp < 1 {
                    // Win: (5000/100)*remaining_player_hp + 5000.
                    let bonus = (5000 / 100) * self.player_hp.max(0) as u32 + 5000;
                    self.score = self.score.wrapping_add(bonus);
                    if self.score > self.highscore {
                        self.highscore = self.score;
                    }
                    // FUN_00013fec uses level_counter/10: after a normal boss
                    // this equals the boss ordinal; on the hidden checkpoint-6
                    // bonus boss the counter is clamped to 59, so it yields 5.
                    let cp_group = ((self.level_index + 1) / 10).min(6);
                    self.checkpoint = cp_group;
                    self.generated_code = Some(Self::checkpoint_code(self.lives, cp_group * 10));
                    return self.advance_after_clear(assets);
                } else {
                    // Player died and boss survived the end sequence.
                    return GameStatus::GameOver;
                }
            }
        }
        // Original FUN_299b8 checks win (`b340 < 1 && boss_hp < 1`) before
        // Escape; Escape during the fight/end sequence returns failure only
        // while the end timer has not fallen below -1.
        if inp.escape_pressed && self.boss_end_timer > -1.0 {
            return GameStatus::GameOver;
        }
        GameStatus::Continue
    }

    fn update_boss_head(&mut self) {
        if self.boss_hp < 1 {
            self.boss_head_sprite = 28;
            return;
        }
        // FUN_2a6ec decrements mouth timer every frame; <=0 opens the mouth
        // (head sprite 28, spacing/burst counter updates).
        self.boss_mouth_timer -= 1;
        if self.boss_mouth_timer < 1 {
            self.boss_head_sprite = 28;
            self.boss_spacing_timer -= 1;
            if self.boss_spacing_timer < 1 {
                self.boss_spacing_timer = 7;
                // Pointer x is bounded to 4..4 by the boss screen's 1e81c call.
                let px = 4i32;
                let py = self.boss_player_y.round() as i32;
                let jitter = self.rand_range(61) as i32 - 30;
                let vx_units = ((px - 246) * 16) / 40;
                let vy_units = ((py - 86 + jitter) * 16) / 40;
                let vx = vx_units as f32 / 16.0;
                let vy = vy_units as f32 / 16.0;
                self.spawn_boss_bullet(1, self.boss_shot_damage, 246.0, 86.0, vx, vy);
                if self.player_hp > 0 {
                    self.sfx(44); // 0x2c
                }
                self.boss_burst_shots_left -= 1;
                if self.boss_burst_shots_left < 1 {
                    self.boss_cycle_timer -= 2;
                    self.boss_mouth_timer = self.boss_cycle_timer;
                    self.boss_bursts_left -= 1;
                    self.boss_burst_shots_left = self.boss_burst_count;
                    if self.boss_bursts_left < 1 {
                        self.boss_bursts_left = 15;
                        self.boss_burst_count += 1;
                    }
                }
            }
        } else {
            // Closed-mouth selection: sprite 27 if mouth < 15 or
            // mouth > cycle-20, otherwise sprite 26.
            self.boss_head_sprite = if self.boss_mouth_timer < 15
                || self.boss_cycle_timer - 20 < self.boss_mouth_timer { 27 } else { 26 };
        }
    }

    fn update_boss_player(&mut self, inp: &GameInput) {
        if self.boss_recoil < 0 {
            self.boss_recoil += 1;
        }
        if self.player_hp <= 0 {
            return;
        }
        // Only up/down arrows adjust the remaining pointer coordinate.
        if inp.up_arrow { self.boss_player_y -= 4.0; }
        if inp.down_arrow { self.boss_player_y += 4.0; }
        self.boss_player_x = 4.0;
        self.boss_player_y = self.boss_player_y.round().clamp(16.0, 149.0);

        if self.boss_fire_cool {
            self.boss_fire_cool = false;
            return;
        }
        let heavy = inp.left_pressed || inp.space_pressed;
        let light = inp.right_pressed || inp.ctrl_pressed;
        if heavy {
            let px = 4.0;
            let py = self.boss_player_y;
            self.spawn_boss_bullet(0, 4, px, py, 4.0, 0.0);
            self.boss_recoil = -7;
            self.boss_fire_cool = true;
            self.sfx(42); // 0x2a KEFIRCAN
        } else if light {
            let px = 4.0;
            let py = self.boss_player_y;
            self.spawn_boss_bullet(0, 1, px, py, 6.0, 1.5);
            self.spawn_boss_bullet(0, 1, px, py, 6.0, -1.5);
            self.boss_recoil = -4;
            self.boss_fire_cool = true;
            self.sfx(42);
        }
    }

    fn update_boss_bullets(&mut self, assets: &Assets) {
        let mut i = 0;
        while i < self.boss_bullets.len() {
            let mut b = self.boss_bullets[i].clone();
            // Original moves in fixed-point 1/16 px by vx/vy units.
            b.x += b.vx;
            b.y += b.vy;
            if b.timer > 0 {
                b.timer -= 1;
                if b.timer <= 0 {
                    if b.owner == 0 {
                        b.frame = (b.frame + 1) % 2;
                    }
                    b.timer = 4;
                }
            }
            // Bounds: original tests (x>>4) in -16..336 and (y>>4) in -16..216
            // inclusive; out-of-bounds projectiles are removed silently.
            let px = b.x.floor() as i32;
            let py = b.y.floor() as i32;
            if px < -16 || px > 336 || py < -16 || py > 216 {
                self.boss_bullets.remove(i);
                continue;
            }
            let br = Self::boss_bullet_rect(&b, assets);
            if b.owner == 0 {
                // Boss weak point (FUN_2153c on head sprite26 at 246,70 with
                // margins 10,0,10,0): effective rect x 256..272, y 70..100.
                let head = Rect { x1: 256.0, y1: 70.0, x2: 272.0, y2: 100.0 };
                if Self::rects_overlap(&br, &head) {
                    self.boss_hp -= b.damage;
                    let evx = ((b.vx * 16.0) as i32 >> 6) as f32;
                    let evy = ((b.vy * 16.0) as i32 >> 6) as f32;
                    self.spawn_boss_explosion(b.x.floor(), b.y.floor(), evx, evy);
                    self.boss_bullets.remove(i);
                    continue;
                }
                // Monster body blocks (no damage): if bullet x+5 exceeds the
                // left body curve at its y, play SFX 0x20 and explode/remove.
                if py >= 0 {
                    // The original curve table has 166 rows; rows >=166 read
                    // as 0 in the following sprite/pointer data, so shots near
                    // the bottom explode against the curve just the same.
                    let curve = if py < 166 {
                        BOSS_BODY_CURVE[py as usize] as i32
                    } else {
                        0
                    };
                    if (b.x.floor() as i32) + 5 > curve {
                        self.sfx(32); // 0x20
                        // Body hits spawn the explosion with zero velocity.
                        self.spawn_boss_explosion(b.x.floor(), b.y.floor(), 0.0, 0.0);
                        self.boss_bullets.remove(i);
                        continue;
                    }
                }
            } else {
                // Player ship hitbox at pointer (4,y) with margins 4,4,4,4:
                // x1=8, x2=16, y1=pointer_y-12, y2=pointer_y+13.
                let px = 4.0;
                let py = self.boss_player_y.round();
                let ship = Rect {
                    x1: px + 4.0,
                    y1: py - 12.0,
                    x2: px + 12.0,
                    y2: py + 13.0,
                };
                let ship_br = Self::boss_bullet_ship_rect(&b, assets);
                if Self::rects_overlap(&ship_br, &ship) {
                    if self.player_hp > 0 {
                        self.player_hp -= b.damage;
                    }
                    self.spawn_boss_explosion(b.x.floor(), b.y.floor(), 0.0, 0.0);
                    self.boss_bullets.remove(i);
                    continue;
                }
            }
            self.boss_bullets[i] = b;
            i += 1;
        }
    }

    fn boss_hud_feedback(&mut self) {
        // FUN_29da0: clamp player hp to 0 and freeze pointer when dead.
        if self.player_hp < 1 {
            self.player_hp = 0;
        }
        // Player energy changed: bar refresh + SFX 0x2d + effect 0x11 +
        // palette brightness + flash counter 1.
        if self.player_hp != self.boss_prev_player_hp {
            self.boss_prev_player_hp = self.player_hp;
            self.boss_flash = 1;
            self.sfx(45); // 0x2d
        }
        // Boss energy changed: clamp negative, set mouth timer 5000, update
        // bar + SFX 0x29 + effect 0x15 + flash += 12.
        if self.boss_hp != self.boss_prev_boss_hp {
            if self.boss_hp < 0 {
                self.boss_hp = 0;
                self.boss_mouth_timer = 5000;
            }
            self.boss_prev_boss_hp = self.boss_hp;
            self.boss_flash += 12;
            self.sfx(41); // 0x29
        }
        // Palette pulse applies while both are alive; original applies
        // FUN_210f8 with the current counter, then decrements it. Store the
        // applied value for this frame's draw_boss.
        if self.boss_hp > 0 && self.player_hp > 0 && self.boss_flash > 0 {
            self.boss_flash_draw = self.boss_flash;
            self.boss_flash -= 1;
        } else {
            self.boss_flash_draw = 0;
        }
    }

    // ------------------------------------------------------------ level progression
    fn advance_after_clear(&mut self, assets: &Assets) -> GameStatus {
        let completed_num = self.level_index + 1; // 1-based normal level just finished
        // If we just finished a boss/horde, next normal level:
        if self.phase != Phase::Normal {
            let next = self.level_index + 1;
            if next >= 60 {
                return self.finish_game();
            }
            self.phase = Phase::Normal;
            self.load_level(assets, next);
            return GameStatus::Continue;
        }
        // FUN_22c54 sets the end-of-game flag as soon as the counter reaches
        // 60, before either the boss or horde checks; there is no boss 6 in
        // normal progression (boss 6 is only reachable via checkpoint code 6).
        if completed_num >= 60 {
            return self.finish_game();
        }
        // Boss after multiples of 10
        if completed_num % 10 == 0 && !self.boss_disabled {
            self.start_boss(assets, completed_num / 10);
            return GameStatus::Continue;
        }
        // Horde after multiples of 5 (but not the boss levels)
        if completed_num % 5 == 0 && !self.horde_disabled {
            let ordinal = ((completed_num / 5) + 1) / 2;
            self.start_horde(assets, ordinal);
            return GameStatus::Continue;
        }
        let next = self.level_index + 1;
        self.phase = Phase::Normal;
        self.load_level(assets, next);
        GameStatus::Continue
    }

    /// Exact checkpoint/access-code encoder from FUN_00013fec (KE.EXE).
    /// Bits: lives (6), (level/10)&7 (3), parity (1), checksum (6), XOR 0xa4f9,
    /// then rotate the 16-bit word right by 4 bits for the 4 hex digits.
    pub fn checkpoint_code(lives: i32, level: usize) -> String {
        let a = (lives & 0x3f) as u32;
        let b = ((level / 10) & 7) as u32;
        let parity = ((b >> 1) ^ (a >> 1) ^ (a >> 3) ^ b) & 1;
        let checksum = (!((!(b + 2) << 2) ^ a)) & 0x3f;
        let word = ((checksum << 10) | (parity << 9) | (b << 6) | a) & 0xffff;
        let x = word ^ 0xa4f9;
        let out = (((x & 0xfff) << 4) | (x >> 12)) & 0xffff;
        format!("{:04X}", out)
    }

    /// Exact decoder from FUN_00013ea0. Returns (lives, level_index_10s) on
    /// success, or None for an invalid code. Special codes 0000/DADA/D0D0 are
    /// handled by the menu, not here.
    pub fn decode_checkpoint_code(code: u16) -> Option<(i32, usize)> {
        let v = ((code >> 4) | ((code & 0xf) << 12)) ^ 0xa4f9;
        let a = (v & 0x3f) as u32;
        let b = ((v >> 6) & 7) as u32;
        let parity = ((b >> 1) ^ (a >> 1) ^ (a >> 3) ^ b) & 1;
        let checksum = (!((!(b + 2) << 2) ^ a)) & 0x3f;
        if (u32::from((v >> 10) & 0x3f) != checksum) || (u32::from((v >> 9) & 1) != parity) {
            return None;
        }
        let mut lvl = b as usize;
        if b * 10 > 60 { lvl = 6; }
        Some((a as i32, lvl))
    }

    fn finish_game(&mut self) -> GameStatus {
        // Completing all 60 levels enters the original ending sequence
        // (five thank-you pages + KE_END.DIG music), keeping the final score.
        GameStatus::Victory
    }

    /// Original FUN_2b8cc: start the racket death animation. It does not
    /// clear balls/shots/pickups and does not decrement lives; those effects
    /// occur when the animation completes (`FUN_21edc`).
    fn start_death(&mut self) {
        if self.death_anim {
            return;
        }
        self.sfx(34); // KERAKDET (0x22)
        self.death_anim = true;
        self.death_complete = false;
        self.death_step = (13 - self.racket_size.clamp(0, 12)).max(1) as u16;
        self.death_timer = 4;
    }

    fn complete_death_respawn(&mut self, assets: &Assets) {
        match self.phase {
            Phase::Normal => {
                let current_level = self.level_index;
                self.reset_ball_state();
                self.load_level_preserve_grid(current_level);
                self.spawn_glued_ball(assets);
                self.sfx(35); // KERAKBIR
            }
            Phase::Horde => {
                // Original FUN_22d38 on horde loss: reset racket/flags/balls/
                // enemies/pickups/effects and re-equip the horde weapon+shield,
                // but KEEP DAT_4adf2 (remaining horde count) and continue.
                self.reset_ball_state();
                self.phase = Phase::Horde;
                self.horde_spawn_timer = [120,110,100,90,80,70][self.horde_ordinal.saturating_sub(1).min(5)];
                self.spawn_cycle = 0;
                self.shields = 1;
                self.shield_anim_frame = 0;
                self.shield_anim_timer = 3;
                self.weapon = Some(Weapon { kind: 0, cooldown_total: 2, cooldown: 4, max_shots: 10, speed: 5.0 });
                self.sfx(35); // KERAKBIR
            }
            Phase::Boss => {}
        }
    }

    fn load_level_preserve_grid(&mut self, _idx: usize) {
        // Reset only counters/effects already done by reset_ball_state; grid stays.
        self.spawn_timer = self.spawn_interval;
        self.spawn_cycle = 0;
        self.pickups.clear();
        self.enemies.clear();
        self.shots.clear();
        // temporary broken bricks keep their queued respawn timers
    }

    // ------------------------------------------------------------ drawing
    fn bulb_dim_factor(&self) -> u16 {
        // Original FUN_2da4c calls FUN_210f8(pal, 0xffffff40, 7): the signed
        // -192 becomes 63 after adding 255, i.e. brightness factor 63/256
        // while the timer is >= 0x80. During the final 0x80 frames FUN_2ae30
        // calls palette fade with -(timer), giving factor (255 - timer)/256;
        // expiry (timer < 1) restores the full palette.
        if self.bulb_timer <= 0 {
            256
        } else if self.bulb_timer < 0x80 {
            (255 - self.bulb_timer).clamp(1, 255) as u16
        } else {
            63
        }
    }

    pub fn draw(&self, canvas: &mut Canvas, assets: &Assets) {
        canvas.dim = self.bulb_dim_factor();
        if self.intro_stage > 0 {
            self.draw_intro(canvas, assets);
            canvas.dim = 256;
            return;
        }
        if self.phase == Phase::Boss {
            self.draw_boss(canvas, assets);
            canvas.dim = 256;
            return;
        }
        self.draw_playfield_bg(canvas, assets);
        self.draw_hud(canvas, assets);
        self.draw_bricks(canvas, assets);
        if self.phase == Phase::Normal || self.phase == Phase::Horde {
            self.draw_racket(canvas, assets);
        }
        self.draw_balls(canvas, assets);
        self.draw_shots(canvas, assets);
        // Pickups (including the horde's falling knives at (160,32) and the
        // per-enemy horde drops) are drawn in both normal and horde play.
        // Original FUN_2d470 appends them to the sprite queue every frame,
        // independently of DAT_4ae2c.
        if self.phase == Phase::Normal || self.phase == Phase::Horde {
            self.draw_pickups(canvas, assets);
        }
        self.draw_effects(canvas, assets);
        self.draw_enemies(canvas, assets);
        if self.paused {
            canvas.dim = 256;
            // draw PAUSE big word sprite 59 from KE_FONT.BOB centered
            if let Some(sp) = assets.font.get(59) {
                let x = (W as i32 - sp.w as i32) / 2;
                let y = (H as i32 - sp.h as i32) / 2;
                canvas.draw_sprite_raw(&assets.font, 59, x, y, &assets.pal_play);
            }
        }
        canvas.dim = 256;
    }

    fn intro_pos(a: i16, b: i16, dur: u16, frame: u16) -> i32 {
        if dur == 0 { return b as i32; }
        let v = (b as i32 - a as i32) / dur as i32;
        if frame < dur {
            a as i32 + (frame as i32 - 1) * v
        } else {
            b as i32
        }
    }

    fn draw_intro(&self, canvas: &mut Canvas, assets: &Assets) {
        canvas.clear(0);
        // Background tile + bricks are already present during the intro.
        let tile_num = 7 + (self.bg_cycle % 41);
        if let Some(sp) = assets.fill.get(tile_num) {
            let tw = sp.w as i32;
            let th = sp.h as i32;
            let mut y = 16i32;
            while y < H as i32 {
                let mut x = 0i32;
                while x < W as i32 {
                    canvas.draw_sprite(&assets.fill, tile_num, x, y, &assets.pal_play);
                    x += tw.max(1);
                }
                y += th.max(1);
            }
        }
        if self.intro_stage == 1 {
            let f = self.intro_frame.max(1);
            // Table 0x47268: borders, HUD panels and top beam slide in (46 frames).
            let b1x = Self::intro_pos(5120, 0, 46, f) >> 4;
            let b2x = Self::intro_pos(-256, 4864, 46, f) >> 4;
            let h1x = Self::intro_pos(5120, 0, 46, f) >> 4;
            let h1y = Self::intro_pos(-256, 0, 46, f) >> 4;
            let h2x = Self::intro_pos(1856, 1856, 46, f) >> 4;
            let h2y = Self::intro_pos(-256, 0, 46, f) >> 4;
            let h3x = Self::intro_pos(0, 2880, 46, f) >> 4;
            let h3y = Self::intro_pos(-256, 0, 46, f) >> 4;
            let beam_y = Self::intro_pos(3200, 256, 46, f) >> 4;
            canvas.draw_sprite(&assets.bord, 1, b1x, 24, &assets.pal_play);
            canvas.draw_sprite(&assets.bord, 2, b2x, 24, &assets.pal_play);
            canvas.draw_sprite(&assets.fill, 1, h1x, h1y, &assets.pal_play);
            canvas.draw_sprite(&assets.fill, 2, h2x, h2y, &assets.pal_play);
            canvas.draw_sprite(&assets.fill, 3, h3x, h3y, &assets.pal_play);
            canvas.draw_sprite(&assets.fill, 6, 0, beam_y, &assets.pal_play);
            self.draw_bricks(canvas, assets);
        } else {
            self.draw_playfield_bg(canvas, assets);
            self.draw_bricks(canvas, assets);
            self.draw_hud_digits(canvas, assets, 0, 0, 0);
            if self.intro_stage == 2 || self.intro_stage == 3 {
                let f = self.intro_frame.max(1);
                let level_num = (self.level_index + 1).min(60);
                let tens_spr = 48 + (level_num / 10) as usize;
                let ones_spr = 48 + (level_num % 10) as usize;
                let (lx, ly, tx, ty, ox, oy) = if self.intro_stage == 2 {
                    (
                        Self::intro_pos(-1792, 2560, 50, f) >> 4,
                        Self::intro_pos(1600, 1600, 50, f) >> 4,
                        Self::intro_pos(-640, 1920, 50, f) >> 4,
                        Self::intro_pos(3840, 1600, 50, f) >> 4,
                        Self::intro_pos(5120, 2560, 50, f) >> 4,
                        Self::intro_pos(3840, 1600, 50, f) >> 4,
                    )
                } else {
                    (
                        Self::intro_pos(2560, 6912, 50, f) >> 4,
                        Self::intro_pos(1600, 1600, 50, f) >> 4,
                        Self::intro_pos(1920, 5120, 50, f) >> 4,
                        Self::intro_pos(1600, -640, 50, f) >> 4,
                        Self::intro_pos(2560, -640, 50, f) >> 4,
                        Self::intro_pos(1600, -640, 50, f) >> 4,
                    )
                };
                canvas.draw_sprite(&assets.font, 58, lx, ly, &assets.pal_play);
                canvas.draw_sprite(&assets.font, tens_spr, tx, ty, &assets.pal_play);
                canvas.draw_sprite(&assets.font, ones_spr, ox, oy, &assets.pal_play);
            }
            if self.intro_stage == 4 {
                let alpha = ((21 - self.intro_frame as u32) * 255 / 20).min(255);
                canvas.blend_white(alpha);
            }
        }
    }

    fn draw_playfield_bg(&self, canvas: &mut Canvas, assets: &Assets) {
        // tiled background from KE_FILL sprites 7..47
        let tile_num = 7 + (self.bg_cycle % 41);
        if let Some(sp) = assets.fill.get(tile_num) {
            let tw = sp.w as i32;
            let th = sp.h as i32;
            let mut y = 16i32;
            while y < H as i32 {
                let mut x = 0i32;
                while x < W as i32 {
                    canvas.draw_sprite(&assets.fill, tile_num, x, y, &assets.pal_play);
                    x += tw.max(1);
                }
                y += th.max(1);
            }
        }
        // borders
        canvas.draw_sprite(&assets.bord, 1, 0, 24, &assets.pal_play);
        canvas.draw_sprite(&assets.bord, 2, 304, 24, &assets.pal_play);
        // HUD panels
        canvas.draw_sprite(&assets.fill, 1, 0, 0, &assets.pal_play);
        canvas.draw_sprite(&assets.fill, 2, 116, 0, &assets.pal_play);
        canvas.draw_sprite(&assets.fill, 3, 180, 0, &assets.pal_play);
        // top wooden beam
        canvas.draw_sprite(&assets.fill, 6, 0, 16, &assets.pal_play);
    }

    fn draw_hud_digits(&self, canvas: &mut Canvas, assets: &Assets, score: u32, lives: i32, highscore: u32) {
        let digits_score = format!("{:06}", score % 1_000_000);
        let digits_lives = format!("{:02}", lives.max(0).min(99));
        let digits_hs = format!("{:06}", highscore % 1_000_000);
        let pos_score = [56, 64, 72, 80, 88, 96];
        let pos_lives = [37, 45];
        let pos_hs = [84, 92, 100, 108, 116, 124];
        for (i, ch) in digits_score.bytes().enumerate() {
            let g = crate::render::hud_digit_glyph(ch);
            canvas.fill_rect(pos_score[i], 4, 7, 8, 0x000000);
            canvas.draw_sprite_raw(&assets.font, g, pos_score[i], 4, &assets.pal_play);
        }
        for (i, ch) in digits_lives.bytes().enumerate() {
            let g = crate::render::hud_digit_glyph(ch);
            canvas.fill_rect(116 + pos_lives[i], 4, 7, 8, 0x000000);
            canvas.draw_sprite_raw(&assets.font, g, 116 + pos_lives[i], 4, &assets.pal_play);
        }
        for (i, ch) in digits_hs.bytes().enumerate() {
            let g = crate::render::hud_digit_glyph(ch);
            canvas.fill_rect(180 + pos_hs[i], 4, 7, 8, 0x000000);
            canvas.draw_sprite_raw(&assets.font, g, 180 + pos_hs[i], 4, &assets.pal_play);
        }
    }

    fn draw_hud(&self, canvas: &mut Canvas, assets: &Assets) {
        // At the start of a normal level the original rolls the HUD values up
        // from zero during the racket materialization animation.
        if self.racket_spawn_anim && self.phase == Phase::Normal {
            let total = (self.racket_size.max(0) + 8).max(1) as f32;
            let p = (self.racket_spawn_step as f32 / total).clamp(0.0, 1.0);
            let hs = self.highscore.max(self.score);
            let d_score = (self.score as f32 * p) as u32;
            let d_lives = (self.lives.max(0) as f32 * p) as i32;
            let d_hs = (hs as f32 * p) as u32;
            self.draw_hud_digits(canvas, assets, d_score, d_lives, d_hs);
        } else {
            let hs = self.highscore.max(self.score);
            self.draw_hud_digits(canvas, assets, self.score, self.lives, hs);
        }
    }

    fn draw_bricks(&self, canvas: &mut Canvas, assets: &Assets) {
        for idx in 0..288 {
            let btype = self.cells[idx].btype;
            if btype == 0 { continue; }
            let col = idx % 18;
            let row = idx / 18;
            let x = 16 + col as i32 * 16;
            let y = 24 + row as i32 * 8;
            canvas.draw_sprite(&assets.brick, btype as usize, x, y, &assets.pal_play);
        }
    }

    fn draw_pickups(&self, canvas: &mut Canvas, assets: &Assets) {
        for p in &self.pickups {
            let (sidx, _) = SPELL_ICONS[p.spell][p.frame];
            // Pickups use sprite-queue coordinates; draw_sprite applies dx/dy.
            canvas.draw_sprite(&assets.spell, sidx as usize, p.x.floor() as i32, p.y.floor() as i32, &assets.pal_play);
        }
    }

    fn draw_enemies(&self, canvas: &mut Canvas, assets: &Assets) {
        for e in &self.enemies {
            let (sidx, _) = ENEMY_ANIMS[e.etype][e.frame];
            canvas.draw_sprite(&assets.nmy, sidx as usize, e.x.round() as i32, e.y.round() as i32, &assets.pal_play);
        }
    }

    fn draw_effects(&self, canvas: &mut Canvas, assets: &Assets) {
        for eff in &self.effects {
            if !eff.started { continue; }
            let script = Self::effect_script(eff.kind);
            if eff.frame >= script.len() { continue; }
            let (sidx, _) = script[eff.frame];
            let bank = match eff.kind {
                EffectKind::EnemyExplosion | EffectKind::DoorRocket | EffectKind::DoorRocketBoss => &assets.nmy,
                EffectKind::WallSpark | EffectKind::BrickSpark => &assets.spell,
                EffectKind::BossExplosion => &assets.monst,
            };
            canvas.draw_sprite(bank, sidx as usize, eff.x.round() as i32, eff.y.round() as i32, &assets.pal_play);
        }
    }

    fn draw_shots(&self, canvas: &mut Canvas, assets: &Assets) {
        for s in &self.shots {
            let spr_num = Self::shot_sprite_idx(s.kind);
            canvas.draw_sprite(&assets.spell, spr_num, s.x.floor() as i32, s.y.floor() as i32, &assets.pal_play);
        }
    }

    fn draw_balls(&self, canvas: &mut Canvas, assets: &Assets) {
        for b in &self.balls {
            // Original draws the ball sprite at its queue coordinates
            // (ball.x>>4, ball.y>>4); draw_sprite applies sprite dx/dy.
            let spr_num = self.ball_sprite_idx(b);
            canvas.draw_sprite(&assets.spell, spr_num, b.x.floor() as i32, b.y.floor() as i32, &assets.pal_play);
        }
    }

    fn draw_racket(&self, canvas: &mut Canvas, assets: &Assets) {
        // Original racket[0]/[2] are the sprite queue coordinates; draw_sprite
        // applies the sprite's dx/dy alignment.
        let ax = self.racket_cx.round() as i32;
        let ay = self.racket_cy.round() as i32;
        // Ghost paddle (original racket flag byte1 0x2) is drawn first, at the
        // x position frozen when the Spectre spell was caught and current y.
        if self.spectre {
            canvas.draw_sprite(&assets.rack, 49, self.spectre_x.round() as i32, ay, &assets.pal_play);
        }
        if self.death_anim {
            if self.death_step <= 11 {
                let sz = (12i32 - self.death_step as i32).clamp(0, 12) as usize;
                canvas.draw_sprite(&assets.rack, self.racket_sprite_at_size(sz), ax, ay, &assets.pal_play);
            } else {
                let idx = (self.death_step - 12).min(5) as usize;
                let spn = 6 - idx; // original 0x48eec table: 6,5,4,3,2,1
                canvas.draw_sprite(&assets.rack, spn, ax, ay, &assets.pal_play);
            }
            return;
        }
        // C.A.G. (flag 0x8) blinks the racket away during its last 0x8c frames:
        // original sets low flag 0x4 whenever (timer >> 3) & 1.
        let blink = if self.cag_timer > 0 {
            self.cag_timer < 0x8c && ((self.cag_timer >> 3) & 1) == 1
        } else if self.invert_timer > 0 {
            // Original Bier/invert flickers flag 0x4 every 4 frames during its
            // final 32 frames.
            self.invert_timer < 0x20 && ((self.invert_timer >> 2) & 1) == 1
        } else {
            false
        };
        if !blink {
            if self.racket_spawn_anim {
                if self.racket_spawn_step < 8 {
                    let spn = RACKET_SPAWN_SPARKLES[self.racket_spawn_step as usize] as usize;
                    canvas.draw_sprite(&assets.rack, spn, ax, ay, &assets.pal_play);
                } else {
                    let sz = (self.racket_spawn_step - 8).min(12) as usize;
                    canvas.draw_sprite(&assets.rack, self.racket_sprite_at_size(sz), ax, ay, &assets.pal_play);
                }
            } else {
                let num = self.racket_sprite_at_size(self.racket_size.clamp(0, 12) as usize);
                canvas.draw_sprite(&assets.rack, num, ax, ay, &assets.pal_play);
            }
            // Glue overlay (original low flag 0x40, table 0x48e98, rack sprites
            // 36..48 indexed by racket size).
            if self.glue_active && !self.racket_spawn_anim {
                let sz = self.racket_size.clamp(0, 12) as usize;
                canvas.draw_sprite(&assets.rack, 36 + sz, ax, ay, &assets.pal_play);
            }
            // Rocket-motor flame: original racket flag byte1 bit2 (0x400),
            // set by Reactor and horde init; KE_SPELL sprites 30/31 alternate
            // every 4 frames at the racket anchor.
            if self.reactor || self.phase == Phase::Horde {
                let flame = if (self.frame / 4) % 2 == 0 { 30 } else { 31 };
                canvas.draw_sprite(&assets.spell, flame, ax, ay, &assets.pal_play);
            }
            // Shield / C.A.G. stars: red when exactly one shield, blue otherwise
            // (including C.A.G. while shields == 0). Original condition
            // (shields > 0 || flag & 8) && !death.
            if (self.shields > 0 || self.cag_timer > 0) && !self.racket_spawn_anim {
                let script = if self.shields == 1 { SHIELD_RED_ANIM } else { SHIELD_BLUE_ANIM };
                let (sidx, _) = script[self.shield_anim_frame % script.len()];
                let num = (9 + self.racket_size.clamp(0, 12)) as usize;
                let rsp = assets.rack.get(num).unwrap();
                let sx = ax - ((rsp.w as i32 - 2) >> 1) + 4;
                canvas.draw_sprite(&assets.spell, sidx as usize, sx, ay, &assets.pal_play);
            }
        }
        // Cage overlay (original racket flag byte1 bit0 / low flag 0x100, table
        // 0x48e44, rack sprites 29,29,30,30..35 indexed by racket size).
        if self.cage_timer > 0 && !self.racket_spawn_anim {
            let sz = self.racket_size.clamp(0, 12) as usize;
            canvas.draw_sprite(&assets.rack, 29 + sz / 2, ax, ay, &assets.pal_play);
        }
        // Growing glue animation (overlay sprites 25..29, 10 frames each,
        // following the racket position; finishes into the 0x40 glue flag).
        if self.glue_anim_timer > 0 {
            let frame = ((50 - self.glue_anim_timer) / 10).clamp(0, 4) as usize;
            canvas.draw_sprite(&assets.spell, 25 + frame, ax, ay, &assets.pal_play);
        }
    }

    fn draw_boss(&self, canvas: &mut Canvas, assets: &Assets) {
        canvas.clear(0);
        canvas.draw_screen_top(&assets.scr_monst);
        // boss head at (246, 70), sprite 26/27/28 from KE_MONST.BOB
        canvas.draw_sprite(&assets.monst, self.boss_head_sprite, 246, 70, &assets.pal_monst);
        // projectiles
        for b in &self.boss_bullets {
            // Original FUN_2a2c8 queues survives before FUN_2a018 spawns new
            // player shots, so a player shot is first drawn on its next frame.
            if !Self::boss_bullet_drawn(b) { continue; }
            let sidx = if b.owner == 0 {
                if b.frame % 2 == 0 { 23 } else { 24 }
            } else {
                22
            };
            canvas.draw_sprite(&assets.monst, sidx, b.x.floor() as i32, b.y.floor() as i32, &assets.pal_monst);
        }
        // player ship sprite25 at (pointer_x + recoil, pointer_y)
        let px = 4 + self.boss_recoil as i32;
        let py = self.boss_player_y.round() as i32;
        canvas.draw_sprite(&assets.monst, 25, px, py, &assets.pal_monst);
        // explosion particles (script 0x48b38, sprites 1..21)
        for eff in &self.effects {
            if !eff.started { continue; }
            if eff.kind == EffectKind::BossExplosion {
                let script = Self::effect_script(eff.kind);
                if eff.frame < script.len() {
                    let (sidx, _) = script[eff.frame];
                    canvas.draw_sprite(&assets.monst, sidx as usize, eff.x.round() as i32, eff.y.round() as i32, &assets.pal_monst);
                }
            }
        }
        // energy bars: background gradient stays; original paints the empty
        // part black using inclusive rects (left player x28..139, right boss x180..291, y179..185)
        let p = self.player_hp.max(0).min(100);
        let p_left = 28 + (p * 111) / 100;
        if p_left <= 139 { canvas.fill_rect(p_left, 179, 140 - p_left, 7, 0x000000); }
        let bmax = self.boss_max_hp.max(1);
        let b = self.boss_hp.max(0).min(bmax);
        let b_left = 180 + (b * 111) / bmax;
        if b_left <= 291 { canvas.fill_rect(b_left, 179, 292 - b_left, 7, 0x000000); }
        // Palette fade-in after boss defeat (1dfd0 step 2) and palette pulse
        // on player/boss hp changes (210f8, only while both are alive).
        let fade = (1.0 - self.boss_fade).clamp(0.0, 1.0);
        let flash = if self.boss_hp > 0 && self.player_hp > 0 && self.boss_flash_draw > 0 {
            (1.0 - self.boss_flash_draw as f32 / 256.0).clamp(0.0, 1.0)
        } else {
            1.0
        };
        canvas.scale_pixels(fade * flash);
    }

    fn boss_bullet_drawn(b: &BossBullet) -> bool {
        // Timer starts at 5 in spawn_boss_bullet; owner-0 bullets are spawned
        // by update_boss_player after update_boss_bullets, so timer == 5 means
        // it was created this frame and was not in the original draw queue.
        !(b.owner == 0 && b.timer == 5)
    }

}

impl Game {
    pub fn debug_start_horde(&mut self, assets: &Assets, ordinal: usize) {
        self.start_horde(assets, ordinal);
    }
    pub fn debug_start_boss(&mut self, assets: &Assets, id: usize) {
        self.start_boss(assets, id);
    }

    #[cfg(test)]
    pub fn test_boss_id_if_boss(&self) -> Option<usize> {
        if self.phase == Phase::Boss { Some(self.boss_id) } else { None }
    }

    #[cfg(test)]
    pub fn test_level_index(&self) -> usize {
        self.level_index
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::Assets;

    #[test]
    fn brick_rules_and_spells() {
        let assets = Assets::test_assets();
        let mut g = Game::new(&assets, 0, 5000);
        // find a 1-hit brick (type 1..=0x10)
        let idx = g.cells.iter().position(|c| (1..=0x10).contains(&c.btype)).unwrap();
        let before = g.breakable;
        let destroyed = g.hit_brick(&assets, idx, false);
        assert!(destroyed);
        assert_eq!(g.cells[idx].btype, 0);
        assert_eq!(g.breakable, before - 1);

        // decrement stage brick
        g.cells[idx].btype = 0x25;
        assert!(!g.hit_brick(&assets, idx, false));
        assert_eq!(g.cells[idx].btype, 0x15);

        // spell brick spawns a pickup
        g.cells[idx].btype = 0x32;
        g.cells[idx].flags = (3 << 2) | 1; // spell 3 (0-based 2), strength 2
        let n_pick = g.pickups.len();
        assert!(g.hit_brick(&assets, idx, false));
        assert_eq!(g.pickups.len(), n_pick + 1);

        // indestructible
        g.cells[idx].btype = 0x95;
        assert!(!g.hit_brick(&assets, idx, false));
        assert_eq!(g.cells[idx].btype, 0x95);
        assert!(g.hit_brick(&assets, idx, true));
        assert_eq!(g.cells[idx].btype, 0);

        // temporary brick
        g.cells[idx].btype = 0xfa;
        g.cells[idx].flags = 2 << 2;
        assert!(!g.hit_brick(&assets, idx, false));
        assert_eq!(g.cells[idx].flags >> 2, 1);
        assert!(g.hit_brick(&assets, idx, false));
        assert_eq!(g.cells[idx].btype, 0);

        // all spells should be safe to apply
        for s in 0..28usize {
            g.shields = 2;
            g.balls.clear();
            g.apply_spell(&assets, s, 1);
        }
        // knife kills when no shields and C.A.G. is not active (original check
        // `(flags & 8) == 0 || shields > 0`)
        g.shields = 0;
        g.cag_timer = 0;
        assert!(g.apply_spell(&assets, 1, 1));

        // draw without panicking
        let mut c = Canvas::new(320, 200);
        g.draw(&mut c, &assets);
    }

    #[test]
    fn phases_run() {
        let assets = Assets::test_assets();
        let mut g = Game::new(&assets, 0, 5000);
        g.debug_start_horde(&assets, 1);
        let mut inp = GameInput::default();
        for _ in 0..200 {
            inp.right_pressed = true;
            let st = g.update(&assets, &inp);
            assert!(matches!(st, GameStatus::Continue | GameStatus::GameOver | GameStatus::Victory));
            let mut c = Canvas::new(320, 200);
            g.draw(&mut c, &assets);
        }
        let mut g2 = Game::new(&assets, 0, 5000);
        g2.debug_start_boss(&assets, 1);
        let mut inp = GameInput::default();
        inp.mouse_valid = true;
        inp.mouse_x = 160.0;
        for _ in 0..200 {
            inp.left_pressed = true;
            let st = g2.update(&assets, &inp);
            assert!(matches!(st, GameStatus::Continue | GameStatus::GameOver | GameStatus::Victory));
            let mut c = Canvas::new(320, 200);
            g2.draw(&mut c, &assets);
        }
    }

    #[test]
    fn spell_effects() {
        let assets = Assets::test_assets();
        let mut g = Game::new(&assets, 0, 5000);
        g.racket_size = 3;
        g.racket_target_size = 3;
        g.racket_size_anim = false;
        g.apply_spell(&assets, 0, 2); assert_eq!(g.racket_target_size, 5);
        for _ in 0..50 { g.update_spell_animations(); }
        assert_eq!(g.racket_size, 5);
        g.apply_spell(&assets, 22, 2); assert_eq!(g.racket_target_size, 3);
        for _ in 0..50 { g.update_spell_animations(); }
        assert_eq!(g.racket_size, 3);
        g.apply_spell(&assets, 22, 10); assert_eq!(g.racket_target_size, 0);
        for _ in 0..50 { g.update_spell_animations(); }
        assert_eq!(g.racket_size, 0);
        g.shields = 0;
        g.apply_spell(&assets, 15, 2); assert_eq!(g.shields, 2);
        assert!(!g.apply_spell(&assets, 1, 1)); assert_eq!(g.shields, 1);
        assert!(!g.apply_spell(&assets, 1, 1)); assert_eq!(g.shields, 0);
        assert!(g.apply_spell(&assets, 1, 1));
        let lives = g.lives;
        g.apply_spell(&assets, 6, 3); assert_eq!(g.lives, lives + 3);
        let nballs = g.balls.len();
        g.apply_spell(&assets, 7, 1); assert_eq!(g.balls.len(), nballs + 1);
        g.score_exp = 0;
        g.apply_spell(&assets, 2, 2); assert_eq!(g.score_exp, 2);
        assert_eq!(g.balls[0].size, 0);
        g.apply_spell(&assets, 8, 3); assert_eq!(g.balls[0].size, 3);
        g.apply_spell(&assets, 4, 2); assert_eq!(g.balls[0].size, 1);
        g.apply_spell(&assets, 4, 9); assert_eq!(g.balls[0].size, 0);
        g.balls[0].vx = 1.0; g.balls[0].vy = -1.0;
        g.apply_spell(&assets, 10, 1); assert!(g.balls[0].vx > 1.0);
        g.apply_spell(&assets, 11, 1); assert!(g.balls[0].vx <= 1.0);
        g.apply_spell(&assets, 3, 1); assert!(g.invert_timer > 0);
        g.apply_spell(&assets, 14, 1); assert!(g.cage_timer > 0);
        g.apply_spell(&assets, 12, 1); assert!(g.cag_timer > 0);
        g.apply_spell(&assets, 9, 1); assert!(g.bulb_timer > 0);
        g.apply_spell(&assets, 17, 1); assert!(g.power_active);
        assert!(g.transpa_timer == 0);
        g.apply_spell(&assets, 18, 1); assert!(g.transpa_timer > 0);
        assert!(g.balls.iter().any(|b| b.transpa));
        g.apply_spell(&assets, 5, 1); assert!(g.glue_anim_timer > 0);
        for _ in 0..50 { g.update_spell_animations(); }
        assert!(g.glue_active);
        g.apply_spell(&assets, 13, 1); assert!(g.reactor);
        g.apply_spell(&assets, 19, 1); assert!(g.spectre);
        g.apply_spell(&assets, 23, 1); assert!(matches!(g.weapon.as_ref(), Some(w) if w.kind == 0 && w.max_shots == 1));
        g.apply_spell(&assets, 24, 1); assert!(matches!(g.weapon.as_ref(), Some(w) if w.kind == 1 && w.max_shots == 1));
        g.apply_spell(&assets, 25, 1); assert!(matches!(g.weapon.as_ref(), Some(w) if w.kind == 0 && w.max_shots == 5));
        g.apply_spell(&assets, 26, 1); assert!(matches!(g.weapon.as_ref(), Some(w) if w.kind == 1 && w.max_shots == 3));
        g.apply_spell(&assets, 16, 1); assert!(matches!(g.weapon.as_ref(), Some(w) if w.kind == 2 && w.max_shots == 1));
        g.apply_spell(&assets, 20, 1); assert!(matches!(g.weapon.as_ref(), Some(w) if w.kind == 2 && w.max_shots == 5));
        g.enemies.clear();
        g.spawn_enemy(&assets, 0, 160.0, 40.0);
        g.spawn_interval = 999; g.spawn_timer = 999;
        g.apply_spell(&assets, 27, 1);
        assert_eq!(g.enemies.len(), 1);
        assert!(g.enemies[0].hit && g.enemies[0].hp == 0,
            "Dynamite marks enemies hit/hp=0 for FUN_2e350 to detonate later");
        g.update_enemies(&assets);
        assert!(g.enemies.is_empty(), "FUN_2e350 detonates Dynamite-hit enemies");
        // interrogation should not panic
        g.apply_spell(&assets, 21, 1);
        // death brick shrinks racket by one via the target-size animation
        g.racket_size = 3;
        g.racket_target_size = 3;
        g.racket_size_anim = false;
        let idx = g.cells.iter().position(|c| c.btype != 0).unwrap();
        g.cells[idx].btype = 0xf5;
        assert!(!g.hit_brick(&assets, idx, false));
        assert_eq!(g.racket_target_size, 2);
        for _ in 0..10 { g.update_spell_animations(); }
        assert_eq!(g.racket_size, 2);

        // Checkpoint code samples derived from FUN_00013fec (lives=4, cp 1..6)
        assert_eq!(Game::checkpoint_code(4, 10), "ABD8");
        assert_eq!(Game::checkpoint_code(4, 20), "A7DF");
        assert_eq!(Game::checkpoint_code(4, 30), "83DE");
        assert_eq!(Game::checkpoint_code(4, 40), "9FDD");
        assert_eq!(Game::checkpoint_code(4, 50), "BBDC");
        assert_eq!(Game::checkpoint_code(4, 60), "B7D3");
        for (lives, cp) in [(4, 10usize), (1, 20), (7, 30), (63, 40), (0, 50), (12, 60)] {
            let code = Game::checkpoint_code(lives, cp);
            let n = u16::from_str_radix(&code, 16).unwrap();
            let dec = Game::decode_checkpoint_code(n).unwrap();
            assert_eq!(dec.0, lives & 0x3f);
            assert_eq!(dec.1, ((cp / 10) & 7).min(6));
        }
        assert!(Game::decode_checkpoint_code(0x1234).is_none());
    }

    #[test]
    fn temp_respawn_extra_life_and_loss_wait() {
        let assets = Assets::test_assets();
        // Temporary brick 0xfa on level 2 (load sets HP 2).
        let mut g = Game::new(&assets, 2, 0);
        let idx = g.cells.iter().position(|c| c.btype == 0xfa).unwrap();
        assert_eq!(g.cells[idx].flags >> 2, 2);
        assert!(!g.hit_brick(&assets, idx, false)); // 2 -> 1 HP
        assert_eq!(g.cells[idx].btype, 0xfa);
        assert_eq!(g.cells[idx].flags >> 2, 1);
        assert!(g.hit_brick(&assets, idx, false)); // destroyed for a while
        assert_eq!(g.cells[idx].btype, 0);
        assert_eq!(g.temp_respawns.len(), 1);
        assert_eq!(g.temp_respawns[0].timer, 350);
        for _ in 0..349 { g.update_temp_respawns(); }
        assert_eq!(g.cells[idx].btype, 0);
        assert_eq!(g.temp_respawns.len(), 1);
        g.update_temp_respawns(); // timer reaches 0
        assert_eq!(g.cells[idx].btype, 0xfa);
        assert_eq!(g.cells[idx].flags >> 2, 2);
        assert!(g.temp_respawns.is_empty());

        // Extra life every 2000 points: threshold starts at 1999 (first at 2000).
        let mut g = Game::new(&assets, 0, 0);
        assert_eq!(g.next_extra_life, 1999);
        g.score = 2000;
        g.check_extra_life();
        assert_eq!(g.lives, 5);
        assert_eq!(g.next_extra_life, 3999);
        g.score = 8000;
        for _ in 0..4 { g.check_extra_life(); }
        assert_eq!(g.lives, 8);
        assert_eq!(g.next_extra_life, 9999);

        // Losing all balls waits until pickups are gone before starting the
        // racket death animation; the life is only deducted when that
        // animation completes (FUN_21edc line 41/59).
        let mut g = Game::new(&assets, 0, 0);
        g.lives = 0;
        g.racket_spawn_anim = false;
        g.balls.clear();
        g.spawn_pickup(&assets, 5, 1, 160.0, 30.0);
        let before_lives = g.lives;
        let inp = GameInput::default();
        let _ = g.update(&assets, &inp);
        assert_eq!(g.lives, before_lives, "pickup still in play: no life lost");
        assert!(!g.death_anim);
        g.pickups.clear();
        let _ = g.update(&assets, &inp);
        assert_eq!(g.lives, before_lives, "life is deferred until death animation completes");
        assert!(g.death_anim);
        let mut game_over = false;
        for _ in 0..64 {
            let st = g.update(&assets, &inp);
            if g.lives != before_lives {
                assert_eq!(g.lives, before_lives - 1);
                assert_eq!(st, GameStatus::GameOver);
                game_over = true;
                break;
            }
        }
        assert!(game_over, "death animation must complete and deduct a life");
        assert!(!g.death_anim);
    }

    #[test]
    fn horde_progress_preserved_on_loss() {
        let assets = Assets::test_assets();
        let mut g = Game::new(&assets, 4, 0);
        g.debug_start_horde(&assets, 1);
        g.horde_remaining = 10;
        g.complete_death_respawn(&assets);
        assert_eq!(g.phase as i32, Phase::Horde as i32);
        assert_eq!(g.horde_remaining, 10);
        assert_eq!(g.shields, 1);
        assert!(matches!(g.weapon.as_ref(), Some(w) if w.kind == 0 && w.max_shots == 10));
        assert!(g.enemies.is_empty() && g.pickups.is_empty());
        assert!(g.racket_spawn_anim);
        assert_eq!(g.horde_spawn_timer, 120);
    }

    #[test]
    fn power_ball_cuts_through_brick_wall() {
        let assets = Assets::test_assets();
        let mut g = Game::new(&assets, 4, 0);
        g.racket_spawn_anim = false;
        g.balls.clear();
        g.enemies.clear();
        g.shots.clear();
        g.cells.iter_mut().for_each(|c| { c.btype = 0; c.flags = 0; });
        g.breakable = 0;
        // Four stacked indestructible bricks form a wall in column 6.
        for row in 3..=6usize {
            g.cells[row * 18 + 6] = Cell { flags: 0, btype: 0x9d };
        }
        let bx = 16.0 + 6.0 * 16.0;
        g.power_active = true;
        g.balls.push(Ball {
            x: bx + 8.0, y: 82.0, vx: 0.0, vy: -1.25,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        });
        let inp = GameInput::default();
        for _ in 0..30 { g.update_balls(&assets, &inp); }
        for row in 3..=6usize {
            assert_eq!(g.cells[row * 18 + 6].btype, 0, "wall brick row {row} destroyed");
        }
        assert_eq!(g.balls.len(), 1, "lead ball remains in play");
        assert_eq!(g.balls[0].vy, -1.25, "lead ball must not bounce off the wall");
        assert!(g.balls[0].y < 60.0, "lead ball must pass through the wall");
    }

    #[test]
    fn multihit_and_glue_contact() {
        let assets = Assets::test_assets();
        // Multi-hit brick: type 0x30 in level 4 (row 3 col 6) needs three hits.
        let mut g = Game::new(&assets, 4, 0);
        g.racket_spawn_anim = false;
        g.balls.clear();
        g.power_active = false;
        let idx = g.cells.iter().position(|c| c.btype == 0x30).unwrap();
        let bx = 16.0 + (idx % 18) as f32 * 16.0;
        let by = 24.0 + (idx / 18) as f32 * 8.0;
        let mk_ball = || Ball {
            x: bx + 8.0, y: by + 8.0 + 2.0,
            vx: 0.0, vy: -1.0 / 16.0,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        };
        let inp = GameInput::default();
        g.balls.push(mk_ball());
        g.update_balls(&assets, &inp);
        assert_eq!(g.cells[idx].btype, 0x20, "first hit should only degrade 0x30->0x20");
        for _ in 0..3 { g.update_balls(&assets, &inp); }
        assert_eq!(g.cells[idx].btype, 0x20, "ball must not re-hit while leaving the brick");
        g.balls[0] = mk_ball();
        g.update_balls(&assets, &inp);
        assert_eq!(g.cells[idx].btype, 0x10, "second hit should degrade 0x20->0x10");
        g.balls[0] = mk_ball();
        g.update_balls(&assets, &inp);
        assert_eq!(g.cells[idx].btype, 0, "third hit should destroy 0x10");

        // Glue contact offset: catching at x=140 on racket x=144 preserves -4
        // relative offset while the racket moves; y snaps to racket.y.
        let mut g = Game::new(&assets, 4, 0);
        g.racket_spawn_anim = false;
        g.balls.clear();
        g.glue_active = true;
        g.cag_timer = 0;
        g.racket_cx = 144.0;
        g.racket_cy = 0xbc as f32;
        g.racket_prev_x = g.racket_cx;
        g.racket_prev2_x = g.racket_cx;
        let p = g.paddle_rect(&assets);
        assert!(p.y1 >= 189.0, "paddle collision top should be ~190");
        g.balls.push(Ball {
            x: 140.0, y: p.y1 + 1.0, vx: 0.0, vy: 0.5,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        });
        // Make sure the ball box actually overlaps the paddle.
        let (_, top, _, bottom) = g.ball_box(&assets, &g.balls[0]);
        assert!(top < 0xbf && p.y1 <= bottom as f32 && top as f32 <= p.y2);
        g.update_balls(&assets, &inp);
        assert!(g.balls[0].glued, "ball should be caught by glue");
        assert!((g.balls[0].glue_dx - (140.0 - 144.0)).abs() < 0.01);
        g.racket_cx = 154.0;
        g.update_balls(&assets, &inp);
        assert!((g.balls[0].x - (154.0 - 4.0)).abs() < 0.01);
        assert!((g.balls[0].y - 0xbc as f32).abs() < 0.01);

        // A ball whose sprite box is still above the paddle collision top
        // must not bounce early.
        let mut g = Game::new(&assets, 4, 0);
        g.racket_spawn_anim = false;
        g.balls.clear();
        g.racket_cx = 144.0;
        g.racket_cy = 0xbc as f32;
        let p = g.paddle_rect(&assets);
        g.balls.push(Ball {
            x: 144.0, y: p.y1 - 6.0, vx: 0.0, vy: 0.5,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        });
        let before_vy = g.balls[0].vy;
        g.update_balls(&assets, &inp);
        assert!(g.balls[0].vy > 0.0 && g.balls[0].vy == before_vy);
    }

    #[test]
    fn power_and_transpa_ball_flags() {
        let assets = Assets::test_assets();
        let mut g = Game::new(&assets, 4, 0);
        g.racket_spawn_anim = false;
        g.balls.clear();
        g.enemies.clear();
        g.shots.clear();
        let inp = GameInput::default();
        // Level 4 cell index 60 (col 6 row 3): x=112..128, y=48..56.
        let idx = 60usize;
        let bx = 16.0 + (idx % 18) as f32 * 16.0;
        let by = 24.0 + (idx / 18) as f32 * 8.0;
        let mk_up = || Ball {
            x: bx + 8.0, y: by + 8.0 + 2.0,
            vx: 0.0, vy: -1.0 / 16.0,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        };

        // Power Ball destroys an indestructible brick (0x9d) on first hit.
        g.cells[idx].btype = 0x9d;
        g.cells[idx].flags = 0;
        g.power_active = true;
        g.balls.push(mk_up());
        let before_score = g.score;
        let before_y = g.balls[0].y;
        g.update_balls(&assets, &inp);
        assert_eq!(g.cells[idx].btype, 0, "lead ball must destroy high bricks");
        assert!(g.score > before_score);
        assert_eq!(g.balls[0].vx, 0.0, "lead ball must not reflect off high brick");
        assert_eq!(g.balls[0].vy, -1.0 / 16.0, "lead ball keeps its velocity through high brick");
        assert!(g.balls[0].y < before_y, "lead ball must continue moving through the brick");

        // Normal ball on a multi-hit brick still degrades once (0x30->0x20).
        g.power_active = false;
        g.cells[idx].btype = 0x30;
        g.cells[idx].flags = 0;
        g.balls[0] = mk_up();
        g.update_balls(&assets, &inp);
        assert_eq!(g.cells[idx].btype, 0x20);

        // Transpa Ball passes through bricks without modifying them.
        g.transpa_timer = 512;
        let mut tb = mk_up();
        tb.transpa = true;
        g.balls[0] = tb;
        g.update_balls(&assets, &inp);
        assert_eq!(g.cells[idx].btype, 0x20, "Transpa Ball must not break bricks");

        // Power Ball passes through an enemy without reflecting the ball.
        g.transpa_timer = 0;
        g.balls.clear();
        g.enemies.clear();
        g.cells.iter_mut().for_each(|c| { c.btype = 0; c.flags = 0; });
        g.breakable = 0;
        g.power_active = true;
        g.spawn_enemy(&assets, 0, 160.0, 80.0);
        let er = g.enemy_hit_rect(&assets, 0);
        let cx = (er.x1 + er.x2) * 0.5;
        let cy = (er.y1 + er.y2) * 0.5;
        g.balls.push(Ball {
            x: cx, y: cy, vx: 0.3, vy: 0.2,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        });
        g.spawn_interval = 999; g.spawn_timer = 999;
        g.update_balls(&assets, &inp);
        assert!(g.enemies[0].hit && g.enemies[0].hp == 0,
            "ball marks enemy hit/hp=0; FUN_2e350 detonates it later");
        assert!((g.balls[0].vx - 0.3).abs() < 1e-6 && (g.balls[0].vy - 0.2).abs() < 1e-6,
            "lead ball must pass through enemy without bouncing");
        g.update_enemies(&assets);
        assert!(g.enemies.is_empty(), "lead ball kills enemy in FUN_2e350");

        // Compare: non-Power ball reflects off a second enemy.
        g.power_active = false;
        g.balls.clear();
        g.spawn_enemy(&assets, 0, 160.0, 80.0);
        let er = g.enemy_hit_rect(&assets, 0);
        let cx = (er.x1 + er.x2) * 0.5;
        let cy = (er.y1 + er.y2) * 0.5;
        g.balls.push(Ball {
            x: cx, y: cy, vx: 0.3, vy: 0.2,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        });
        g.spawn_interval = 999; g.spawn_timer = 999;
        g.update_balls(&assets, &inp);
        assert!(g.enemies[0].hit && g.enemies[0].hp == 0);
        assert!(g.balls[0].vx < 0.0 || g.balls[0].vy < 0.0, "normal ball reflects off enemy");
        g.update_enemies(&assets);
        assert!(g.enemies.is_empty());
    }

    #[test]
    fn progression_and_bot() {
        let assets = Assets::test_assets();
        // every level loads and draws
        for lvl in 0..60usize {
            let mut g = Game::new(&assets, lvl, 0);
            let mut c = Canvas::new(320, 200);
            g.draw(&mut c, &assets);
            let mut inp = GameInput::default();
            inp.p_pressed = true;
            let _ = g.update(&assets, &inp);
        }

        let mut g = Game::new(&assets, 0, 5000);
        // clear 5 normal levels to trigger horde
        for n in 0..5 {
            g.level_index = n;
            g.load_level(&assets, n);
            g.breakable = 0;
            g.cells.iter_mut().for_each(|c| { c.btype = 0; c.flags = 0; });
            g.pickups.clear();
            // ensure update triggers clear: phase normal, no balls needed? update() will lose life if empty before clear?
            // Keep a glued ball so outer empty check does not fire
            g.balls.clear();
            g.spawn_glued_ball(&assets);
            let inp = GameInput::default();
            let st = g.update(&assets, &inp);
            assert!(matches!(st, GameStatus::Continue));
            if n < 4 {
                assert_eq!(g.level_index, n + 1);
                assert_eq!(g.phase as i32, Phase::Normal as i32);
            } else {
                assert_eq!(g.phase as i32, Phase::Horde as i32);
                assert_eq!(g.horde_total, 15);
            }
        }
        // finish horde artificially
        g.horde_remaining = 0;
        g.enemies.clear();
        g.pickups.clear();
        let inp = GameInput::default();
        let _ = g.update(&assets, &inp);
        assert_eq!(g.phase as i32, Phase::Normal as i32);
        assert_eq!(g.level_index, 5);

        // clear level index 9 to trigger boss
        g.level_index = 9;
        g.load_level(&assets, 9);
        g.cells.iter_mut().for_each(|c| { c.btype = 0; c.flags = 0; });
        g.breakable = 0;
        g.pickups.clear();
        g.balls.clear();
        g.spawn_glued_ball(&assets);
        let _ = g.update(&assets, &inp);
        assert_eq!(g.phase as i32, Phase::Boss as i32);
        assert_eq!(g.boss_id, 1);

        // shoot the boss head with a player heavy shot to finish it
        g.boss_hp = 1;
        g.boss_prev_boss_hp = 1;
        g.boss_bullets.clear();
        g.boss_bullets.push(BossBullet {
            x: 246.0, y: 85.0, vx: 4.0, vy: 0.0, owner: 0, damage: 4, frame: 0, timer: 4,
        });
        let mut done = false;
        for _ in 0..260 {
            let _ = g.update(&assets, &inp);
            if g.phase as i32 == Phase::Normal as i32 { done = true; break; }
        }
        assert!(done);
        assert_eq!(g.level_index, 10);
        assert_eq!(g.checkpoint, 1);
        assert_eq!(g.generated_code.as_deref(), Some("ABD8"));

        // bot plays level 0 for a while
        let mut g = Game::new(&assets, 0, 5000);
        let mut inp = GameInput::default();
        inp.mouse_valid = true;
        inp.mouse_y = 190.0;
        for step in 0..1200 {
            // release glued ball first
            if step == 60 { inp.space_pressed = true; } else { inp.space_pressed = false; }
            inp.left_pressed = false;
            inp.mouse_x = if let Some(b) = g.balls.iter().max_by(|a, b| a.y.partial_cmp(&b.y).unwrap()) {
                b.x.clamp(20.0, 300.0)
            } else { 160.0 };
            let st = g.update(&assets, &inp);
            if matches!(st, GameStatus::GameOver) { break; }
            let mut c = Canvas::new(320, 200);
            g.draw(&mut c, &assets);
        }
        assert!(g.score > 0);
    }

    fn isolated_level(assets: &Assets) -> Game {
        let mut g = Game::new(assets, 4, 0);
        g.racket_spawn_anim = false;
        g.balls.clear();
        g.enemies.clear();
        g.shots.clear();
        g.pickups.clear();
        g.effects.clear();
        g.cells.iter_mut().for_each(|c| { c.btype = 0; c.flags = 0; });
        g.breakable = 0;
        g.racket_cx = 160.0;
        g.racket_cy = 0xbc as f32;
        g.racket_prev_x = g.racket_cx;
        g.racket_prev2_x = g.racket_cx;
        g
    }

    #[test]
    fn original_probe_bounce_on_vertical_brick_face() {
        let assets = Assets::test_assets();
        let mut g = isolated_level(&assets);
        // One indestructible brick at col 6, row 4: x=112..127, y=56..63.
        // Test spell sprite is 7x7 with dx=-2,dy=-4, so its box is
        // [floor(x)-2, floor(y)-4] .. +5,+5.
        let idx = 4 * 18 + 6;
        g.cells[idx].btype = 0x9d;
        // Pre-move ball at (108,61): box x=106..111 (outside brick column),
        // y=57..62 (inside row 4). After +1 px x it touches the brick face at
        // x=112 with box y still fully inside row 4.
        g.balls.push(Ball {
            x: 108.0, y: 61.0, vx: 1.0, vy: 0.0,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        });
        let inp = GameInput::default();
        g.update_balls(&assets, &inp);
        assert_eq!(g.cells[idx].btype, 0x9d, "indestructible brick stays");
        assert_eq!(g.balls[0].vx, -1.0, "vertical brick face flips vx only");
        assert_eq!(g.balls[0].vy, 0.0, "vertical brick face must not flip vy");
        assert_eq!(g.balls[0].x, 109.0, "original FUN_2baf0 never snaps position");
        // Next frame the ball moves back to x=108 so its box ends at 111 and
        // the trailing probe points are outside the brick: no double bounce.
        g.update_balls(&assets, &inp);
        assert_eq!(g.balls[0].vx, -1.0, "ball leaves the face without re-bouncing");
        assert_eq!(g.balls[0].vy, 0.0);
        assert_eq!(g.balls[0].x, 108.0);
    }

    #[test]
    fn probe_corner_hit_on_vertical_wall_flips_vx_per_corner_flags() {
        let assets = Assets::test_assets();
        let mut g = isolated_level(&assets);
        // Vertical wall column 6 rows 3..=6.
        for row in 3..=6usize { g.cells[row * 18 + 6].btype = 0x9d; }
        // Ball moving up-right; after movement its box is x=107..112,
        // y=64..69.  Active probes: TL(107,64) empty, TR(112,64) inside the
        // wall (corner flag 3, returns axis 1), BR(112,69) inside the same
        // brick (corner flag 2, cached returns axis 2).
        // FUN_2baf0's flip loop uses the corner flags (not the return axes):
        // TR has flag 3 with two nonzero probes -> flip vx; BR has flag 2 ->
        // flip vx.  So only vx negates; vy stays -1 (the old port wrongly
        // also flipped vy from the TR return value 1).
        g.balls.push(Ball {
            x: 108.0, y: 69.0, vx: 1.0, vy: -1.0,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        });
        let inp = GameInput::default();
        g.update_balls(&assets, &inp);
        assert_eq!(g.balls[0].vx, -1.0);
        assert_eq!(g.balls[0].vy, -1.0, "corner flags flip vx only here");
    }

    #[test]
    fn single_leading_corner_uses_corner_flag_not_return_axis() {
        let assets = Assets::test_assets();
        let mut g = isolated_level(&assets);
        // Indestructible brick at col 6, row 5: x=112..127, y=64..71.
        let idx = 5 * 18 + 6;
        g.cells[idx].btype = 0x9d;
        // Ball moving up-right; after movement its box is x=126..131,
        // y=67..72.  Only active probe in a brick is TL(126,67) (corner flag
        // 1 = leading in y).  FUN_2c6a0 returns 2 there (dx=1 < dy=6, closer
        // to the vertical side), but the original flip loop uses the flag:
        // flag 1 -> flip vy only.  The old port used the return value and
        // flipped vx instead, sending the ball back into the wall.
        g.balls.push(Ball {
            x: 127.0, y: 72.0, vx: 1.0, vy: -1.0,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        });
        let inp = GameInput::default();
        g.update_balls(&assets, &inp);
        assert_eq!(g.cells[idx].btype, 0x9d, "indestructible brick stays");
        assert_eq!(g.balls[0].vx, 1.0, "flag 1 must not flip vx");
        assert_eq!(g.balls[0].vy, 1.0, "flag 1 flips vy");
    }

    #[test]
    fn flat_brick_face_with_two_probes_does_not_flip_horizontal_velocity() {
        let assets = Assets::test_assets();
        let mut g = isolated_level(&assets);
        // Indestructible brick at col 6, row 4: x=112..127, y=56..63.
        let idx = 4 * 18 + 6;
        g.cells[idx].btype = 0x9d;
        // Ball moving up-right; after movement its box is x=116..121,
        // y=63..68.  TL(116,63) (flag 1) and TR(121,63) (flag 3) both lie on
        // the brick's bottom row; BR(121,68) is below the brick (empty).
        // Original FUN_2baf0: TL flips vy; TR with nonzero_count == 2
        // contributes nothing.  So vx stays +1 (not reversed).
        g.balls.push(Ball {
            x: 117.0, y: 68.0, vx: 1.0, vy: -1.0,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        });
        let inp = GameInput::default();
        g.update_balls(&assets, &inp);
        assert_eq!(g.cells[idx].btype, 0x9d, "indestructible brick stays");
        assert_eq!(g.balls[0].vx, 1.0, "flat face bounce must keep vx");
        assert_eq!(g.balls[0].vy, 1.0, "flat face bounce flips vy");
    }

    #[test]
    fn horde_knife_pickups_spawn_and_render_in_horde_phase() {
        let mut assets = Assets::test_assets();
        // Make pickup sprite 68 (Knife, group 1) a visible green 4x4 block.
        let mut pal = [0u32; 256];
        pal[1] = 0x00ff00;
        assets.pal_play = crate::assets::Palette::from_colors(pal);
        let sp = &mut assets.spell.sprites[67];
        sp.w = 4; sp.h = 4; sp.dx = 0; sp.dy = 0; sp.pix.fill(1);

        let mut g = isolated_level(&assets);
        g.debug_start_horde(&assets, 1);
        g.enemies.clear();
        g.pickups.clear();
        g.effects.clear();
        g.racket_spawn_anim = false;

        // Enemy timer expiry in horde (FUN_2e350) moves first, then drops a
        // knife at the enemy's current (post-movement) coordinates.
        g.spawn_interval = 999; g.spawn_timer = 999;
        g.spawn_enemy(&assets, 0, 100.0, 40.0);
        g.enemies[0].move_timer = 1;
        g.enemies[0].x = 100.0;
        g.enemies[0].y = 40.0;
        g.enemies[0].vx = 2.0;
        g.enemies[0].vy = 3.0;
        g.frame = 0; // no frame-bit velocity flip on this check
        g.update_enemies(&assets);
        assert_eq!(g.pickups.len(), 1);
        assert_eq!(g.pickups[0].spell, 1);
        assert_eq!((g.pickups[0].x, g.pickups[0].y), (102.0, 43.0));

        // Horde pickup handler uses 2 px/frame, and draw() must render the
        // falling knife even though the phase is Horde, not Normal.
        g.pickups.clear();
        g.spawn_pickup(&assets, 1, 1, 160.0, 32.0);
        assert_eq!(g.pickups.len(), 1);
        let mut c = Canvas::new(320, 200);
        g.draw(&mut c, &assets);
        assert_eq!(c.pix[32 * 320 + 160], 0x00ff00, "falling knife pickup must be visible in horde");

        // Regression guard: the same pickup in a non-horde phase still draws.
        g.phase = Phase::Normal;
        let mut c2 = Canvas::new(320, 200);
        g.draw(&mut c2, &assets);
        assert_eq!(c2.pix[32 * 320 + 160], 0x00ff00);
    }

    #[test]
    fn weapon_cooldown_and_shot_collision_follow_fun_2cb00() {
        let assets = Assets::test_assets();
        let mut g = isolated_level(&assets);
        g.apply_spell(&assets, 23, 1); // Rapid Shoot: kind 0, cooldown 4/4, max 1, speed 5
        assert_eq!(g.weapon.as_ref().unwrap().cooldown, 4);
        let mut inp = GameInput::default();
        inp.right_pressed = true;
        // Original FUN_2cb00 decrements while cooldown != 0 and only fires
        // on a later frame when cooldown == 0.
        for expected in [3, 2, 1, 0] {
            g.update_weapon(&assets, &inp);
            assert!(g.shots.is_empty(), "must not fire while decrementing");
            assert_eq!(g.weapon.as_ref().unwrap().cooldown, expected);
        }
        g.update_weapon(&assets, &inp);
        assert_eq!(g.shots.len(), 1, "fires on the frame after reaching zero");
        assert_eq!(g.shots[0].kind, 0);
        assert_eq!(g.shots[0].y, 0xbc as f32, "FUN_2d38c uses racket queue x/y");
        assert_eq!(g.shots[0].vy, -5.0);
        assert_eq!(g.weapon.as_ref().unwrap().cooldown, 4);
        // With max_shots=1, cooldown reaches 0 and stays 0 while the bullet
        // is still alive; no second bullet can spawn.
        for _ in 0..10 { g.update_weapon(&assets, &inp); }
        assert_eq!(g.shots.len(), 1);
        assert_eq!(g.weapon.as_ref().unwrap().cooldown, 0);

        // Shot brick collision uses the shot's centre row and x-span columns,
        // not its full sprite rectangle: touching a row-4 brick from below
        // with centre still in row 3 must not consume the shot.
        g.shots.clear();
        let idx = 4 * 18 + 6;
        g.cells[idx].btype = 0x9d;
        g.shots.push(Shot { x: 120.0, y: 57.0, vx: 0.0, vy: 0.0, kind: 0 });
        let r = g.shot_rect(&assets, &g.shots[0]);
        let cy = ((r.y1 + r.y2) * 0.5) as i32;
        assert!(r.y2 > 56.0 && cy < 56, "box touches row 4 while centre stays in row 3");
        g.update_shots(&assets);
        assert_eq!(g.cells[idx].btype, 0x9d);
        assert_eq!(g.shots.len(), 1, "centre-row miss leaves the shot alive");
        // Centre now row 4: the shot hits and is consumed.
        g.shots[0].y = 60.0;
        g.update_shots(&assets);
        assert_eq!(g.shots.len(), 0, "non-heavy shot is consumed on a brick");
    }

    #[test]
    fn boss_head_aim_uses_pointer_y_and_locked_x() {
        let assets = Assets::test_assets();
        let mut g = Game::new(&assets, 0, 5000);
        g.debug_start_boss(&assets, 1);
        g.boss_bullets.clear();
        // Boss screen pointer bounds lock x to 4..4; even a stray x value
        // must not change the aimed x velocity.
        g.boss_player_x = 100.0;
        g.boss_player_y = 50.0;
        g.boss_mouth_timer = 0;
        g.boss_spacing_timer = 1;
        g.boss_burst_shots_left = g.boss_burst_count; // not the last burst shot
        g.update_boss_head();
        assert_eq!(g.boss_head_sprite, 28, "open-mouth frame");
        assert_eq!(g.boss_bullets.len(), 1);
        let b = &g.boss_bullets[0];
        assert_eq!(b.owner, 1);
        assert_eq!(b.damage, g.boss_shot_damage);
        assert_eq!((b.x, b.y), (246.0, 86.0));
        // ((4-246)*16)/40 = -3872/40 = -96 (truncation toward zero);
        // stored velocity units are 1/16 px/frame (-6 px/frame).
        assert_eq!(b.vx, -96.0 / 16.0);
        let base_units = ((50 - 86) * 16) / 40;
        let lo = ((50 - 86 - 30) * 16) / 40;
        let hi = ((50 - 86 + 30) * 16) / 40;
        let vy_units = (b.vy * 16.0).round() as i32;
        assert!(vy_units >= lo && vy_units <= hi,
            "vy units {vy_units} outside jitter range {lo}..{hi} (base {base_units})");
    }

    #[test]
    fn boss_player_position_fire_order_and_hitbox() {
        let assets = Assets::test_assets();
        let mut g = Game::new(&assets, 0, 5000);
        g.debug_start_boss(&assets, 1);
        g.boss_mouth_timer = 200; // keep head closed/no boss shots
        g.boss_spacing_timer = 7;
        g.boss_bullets.clear();
        g.boss_fire_cool = false;
        g.boss_recoil = 0;
        let mut inp = GameInput::default();
        inp.mouse_valid = true;
        inp.mouse_x = 123.0;
        inp.mouse_y = 77.0;
        inp.left_pressed = true;
        let st = g.update(&assets, &inp);
        assert_eq!(st, GameStatus::Continue);
        assert_eq!(g.boss_player_x, 4.0, "boss pointer x is bounded to 4..4");
        assert_eq!(g.boss_player_y, 77.0);
        assert_eq!(g.boss_recoil, -7);
        assert_eq!(g.boss_bullets.len(), 1);
        let b = &g.boss_bullets[0];
        assert_eq!((b.owner, b.damage), (0, 4));
        assert_eq!((b.x, b.y), (4.0, 77.0), "heavy shot spawns at pointer (4, y), no recoil");
        assert_eq!((b.vx, b.vy), (4.0, 0.0));
        assert_eq!(g.boss_fire_cool, true);
        assert_eq!(b.timer, 5);
        assert!(!Game::boss_bullet_drawn(b),
            "new player shot waits one frame before entering original draw queue");

        // Next frame: old player bullet moves (player fires after the
        // projectile update), cooldown clears without firing because the
        // previous frame's shot left DAT_48d5e set.
        inp.left_pressed = false;
        inp.right_pressed = false;
        g.boss_mouth_timer = 200;
        let _ = g.update(&assets, &inp);
        assert_eq!(g.boss_bullets.len(), 1);
        assert_eq!(g.boss_bullets[0].x, 8.0, "player shot moves only on later frames");
        assert_eq!(g.boss_bullets[0].timer, 4);
        assert!(Game::boss_bullet_drawn(&g.boss_bullets[0]));
        assert!(!g.boss_fire_cool);

        // Light double shot: damage 1, vx 6, vy +1.5 / -1.5, recoil -4.
        g.boss_bullets.clear();
        g.boss_recoil = 0;
        g.boss_fire_cool = false;
        g.boss_player_x = 200.0;
        g.boss_player_y = 100.0;
        inp.mouse_valid = false;
        inp.right_pressed = true;
        g.update_boss_player(&inp);
        assert_eq!(g.boss_bullets.len(), 2);
        assert_eq!(g.boss_recoil, -4);
        for (idx, vy) in [(0usize, 1.5f32), (1, -1.5)] {
            let bb = &g.boss_bullets[idx];
            assert_eq!((bb.owner, bb.damage), (0, 1));
            assert_eq!((bb.x, bb.y), (4.0, 100.0));
            assert_eq!(bb.vx, 6.0);
            assert_eq!(bb.vy, vy);
        }

        // Boss ship collision in FUN_2a2c8 shifts bullet x by +8 before
        // FUN_2153c. With the test monster sprites (w=16, dx=-8), the ship
        // test box is x = bullet_x+8-8 .. +16, against ship x 8..16.
        let mk = |x: f32| BossBullet {
            x, y: 80.0, vx: 0.0, vy: 0.0, owner: 1, damage: 10, frame: 0, timer: 4,
        };
        g.boss_bullets.clear();
        g.boss_player_x = 200.0; // ignored: pointer x is locked to 4
        g.boss_player_y = 80.0;
        g.player_hp = 100;
        g.boss_bullets.push(mk(10.0));
        g.update_boss_bullets(&assets);
        assert_eq!(g.player_hp, 90, "bullet x=10 overlaps ship after +8 shift");
        assert!(g.boss_bullets.is_empty());
        assert!(!g.effects.is_empty());
        // x=-4: shifted rect -4..12 hits ship; unshifted rect -12..4 misses.
        g.player_hp = 100;
        g.boss_bullets.push(mk(-4.0));
        g.update_boss_bullets(&assets);
        assert_eq!(g.player_hp, 90, "shifted rect -4..12 overlaps ship 8..16");
        assert!(g.boss_bullets.is_empty());
        // x=20: shifted rect 20..36 misses ship; unshifted rect 12..28 would hit.
        g.player_hp = 100;
        g.boss_bullets.push(mk(20.0));
        g.update_boss_bullets(&assets);
        assert_eq!(g.player_hp, 100, "bullet x=20 misses after original +8 shift");
        assert_eq!(g.boss_bullets.len(), 1);
    }

    #[test]
    fn boss_timers_explosions_and_feedback() {
        let assets = Assets::test_assets();
        let mut g = Game::new(&assets, 0, 5000);
        g.level_index = 9; // boss 1 follows completed level index 9
        g.debug_start_boss(&assets, 1);
        g.boss_bullets.clear();
        g.boss_hp = 0;
        g.boss_prev_boss_hp = g.boss_max_hp;
        g.boss_prev_player_hp = 100;
        g.player_hp = 100;
        let inp = GameInput::default();
        let _ = g.update(&assets, &inp);
        assert_eq!(g.boss_end_state, 1);
        assert_eq!(g.boss_head_sprite, 28);
        // 2500 ms end timer minus one default frame (~14.2857 ms).
        assert!((g.boss_end_timer - (2500.0 - 1000.0 / 70.0)).abs() < 0.01);
        assert_eq!(g.boss_explode_timer, 66.0);
        assert_eq!(g.effects.len(), 2, "two boss mouth explosions spawned");
        for eff in &g.effects {
            assert_eq!(eff.kind, EffectKind::BossExplosion);
            assert!(eff.x >= 232.0 && eff.x <= 292.0);
            assert!(eff.y >= 56.0 && eff.y <= 116.0);
        }
        let sfx = g.drain_sfx();
        assert!(sfx.iter().any(|&id| id == 0x20));
        assert!(sfx.iter().any(|&id| id == 0x29));
        // Original FUN_29da0 only applies/decrements the palette pulse while
        // BOTH hp values are > 0; with boss hp == 0 the counter stays at 12
        // and no fade is applied on the death frame.
        assert_eq!(g.boss_flash, 12);
        assert_eq!(g.boss_flash_draw, 0);
        assert!(g.boss_fade > 0.0, "palette fade-in starts from black");

        // 66 ms later two more mouth explosions appear and the timer resets.
        let _ = g.update_with_dt(&assets, &inp, 66.0);
        assert_eq!(g.effects.len(), 4);
        assert_eq!(g.boss_explode_timer, 66.0);
        assert!(g.boss_end_timer < 2500.0);

        // Wait out the 2500 ms end timer; boss is dead so it wins and awards
        // (5000/100)*player_hp + 5000 = 10000 points and checkpoint code.
        let score_before = g.score;
        let mut won = false;
        for _ in 0..4 {
            let st = g.update_with_dt(&assets, &inp, 1000.0);
            if g.phase as i32 == Phase::Normal as i32 {
                assert_eq!(st, GameStatus::Continue);
                won = true;
                break;
            }
        }
        assert!(won, "boss death timer must finish and advance the level");
        assert_eq!(g.score.wrapping_sub(score_before), 10000);
        assert_eq!(g.checkpoint, 1);
        assert_eq!(g.generated_code.as_deref(), Some("ABD8"));

        // Player death transition: 3800 ms timer, one ship explosion at
        // pointer_x+4, pointer_y+8 +/-16, 500 ms cadence, sfx 0x22 + 0x2d.
        let mut g2 = Game::new(&assets, 0, 5000);
        g2.debug_start_boss(&assets, 1);
        g2.boss_bullets.clear();
        g2.boss_player_x = 100.0; // ignored: pointer x is locked to 4
        g2.boss_player_y = 60.0;
        g2.player_hp = 0;
        g2.boss_prev_player_hp = 100;
        g2.boss_prev_boss_hp = g2.boss_max_hp;
        let inp2 = GameInput::default();
        let _ = g2.update(&assets, &inp2);
        assert_eq!(g2.boss_end_state, 2);
        assert_eq!(g2.player_hp, 0);
        assert_eq!(g2.boss_explode_timer, 500.0);
        assert!((g2.boss_end_timer - (3800.0 - 1000.0 / 70.0)).abs() < 0.01);
        assert_eq!(g2.effects.len(), 1);
        let eff = &g2.effects[0];
        assert_eq!(eff.kind, EffectKind::BossExplosion);
        assert!(eff.x >= 4.0 + 4.0 - 16.0 && eff.x <= 4.0 + 4.0 + 16.0);
        assert!(eff.y >= 60.0 + 8.0 - 16.0 && eff.y <= 60.0 + 8.0 + 16.0);
        let sfx = g2.drain_sfx();
        assert!(sfx.iter().any(|&id| id == 0x22));
        assert!(sfx.iter().any(|&id| id == 0x2d));
        let mut lost = false;
        for _ in 0..5 {
            let st = g2.update_with_dt(&assets, &inp2, 1000.0);
            if st == GameStatus::GameOver {
                lost = true;
                break;
            }
        }
        assert!(lost, "player death timer expires with boss alive -> game over");
    }

    #[test]
    fn death_animation_keeps_entities_updating_and_defers_life_loss() {
        let assets = Assets::test_assets();
        let mut g = isolated_level(&assets);
        g.spawn_interval = 99999;
        g.spawn_timer = 99999;
        g.breakable = 1; // keep clear check false even though cells are empty
        g.lives = 2;
        g.balls.push(Ball {
            x: 100.0, y: 50.0, vx: 1.0, vy: 0.0,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        });
        g.shots.push(Shot { x: 120.0, y: 100.0, vx: 0.0, vy: -5.0, kind: 0 });
        g.spawn_pickup(&assets, 5, 1, 100.0, 60.0);
        g.start_death();
        assert!(g.death_anim);
        assert_eq!(g.lives, 2, "start_death does not decrement lives");
        assert_eq!(g.balls.len(), 1, "start_death does not clear balls");
        assert_eq!(g.shots.len(), 1, "start_death does not clear shots");
        assert_eq!(g.pickups.len(), 1, "start_death does not clear pickups");
        let bx = g.balls[0].x;
        let sy = g.shots[0].y;
        let py = g.pickups[0].y;
        let inp = GameInput::default();
        let _ = g.update(&assets, &inp);
        assert!(g.balls[0].x > bx, "balls keep moving during the death animation");
        assert!(g.shots[0].y < sy, "shots keep updating during the death animation");
        assert!(g.pickups[0].y > py, "pickups keep falling during the death animation");
        assert_eq!(g.lives, 2);
        assert!(g.death_anim);
        assert_eq!(g.balls.len(), 1);
        assert_eq!(g.shots.len(), 1);
        assert_eq!(g.pickups.len(), 1);

        // Death animation completes after 8 * 4-frame steps (size 3).
        let mut deducted = false;
        for _ in 0..64 {
            let st = g.update(&assets, &inp);
            if g.lives < 2 {
                assert_eq!(g.lives, 1);
                assert_eq!(st, GameStatus::Continue);
                assert!(!g.death_anim);
                assert!(g.racket_spawn_anim, "respawn materializes the racket");
                deducted = true;
                break;
            }
            assert_eq!(g.lives, 2);
        }
        assert!(deducted, "life must be deducted only when the animation ends");
    }

    #[test]
    fn idle_auto_death_uses_frame_dt() {
        let assets = Assets::test_assets();
        let mut g = isolated_level(&assets);
        g.spawn_interval = 99999;
        g.spawn_timer = 99999;
        g.breakable = 1;
        g.lives = 3;
        g.balls.push(Ball {
            x: 100.0, y: 50.0, vx: 0.0, vy: 0.0,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        });
        g.idle_timer_ms = 0.0;
        g.racket_cx = 160.0;
        g.racket_prev_x = 160.0;
        g.racket_prev2_x = 160.0;
        let inp = GameInput::default();
        let _ = g.update_with_dt(&assets, &inp, 100.0);
        assert!((g.idle_timer_ms - 100.0).abs() < 0.01, "dt accumulates when x unchanged");
        assert_eq!(g.lives, 3);

        // Movement since the previous frame resets the timer.
        g.racket_prev_x = g.racket_cx - 10.0;
        let _ = g.update_with_dt(&assets, &inp, 100.0);
        assert_eq!(g.idle_timer_ms, 0.0);

        // Above 900000 ms sets lives=0 and starts death (FUN_2b8cc).
        g.idle_timer_ms = 900_000.0;
        g.racket_prev_x = g.racket_cx;
        let _ = g.update_with_dt(&assets, &inp, 100.0);
        assert_eq!(g.lives, 0);
        assert!(g.death_anim);
        assert_eq!(g.balls.len(), 1, "start_death leaves balls intact");
    }

    #[test]
    fn enemy_shot_knockback_and_deferred_removal() {
        let assets = Assets::test_assets();
        let mut g = isolated_level(&assets);
        g.spawn_interval = 99999;
        g.spawn_timer = 99999;
        g.spawn_enemy(&assets, 0, 160.0, 60.0);
        g.enemies[0].hp = 1;
        g.enemies[0].hit = false;
        g.enemies[0].move_timer = 500;
        g.enemies[0].vx = 0.0;
        g.enemies[0].vy = 1.0;
        g.enemies[0].x = 160.0;
        g.enemies[0].y = 60.0;
        g.frame = 0;
        let er = g.enemy_hit_rect(&assets, 0);
        let cx = (er.x1 + er.x2) * 0.5;
        let cy = (er.y1 + er.y2) * 0.5;
        let probe = Shot { x: 0.0, y: 0.0, vx: 0.0, vy: 0.0, kind: 0 };
        let sr0 = g.shot_rect(&assets, &probe);
        let smx = (sr0.x1 + sr0.x2) * 0.5;
        let smy = (sr0.y1 + sr0.y2) * 0.5;
        // Shot moves y by vy=-5 before collision, so start 5 px lower.
        g.shots.push(Shot { x: cx - smx, y: cy + 5.0 - smy, vx: 0.0, vy: -5.0, kind: 0 });
        let score_before = g.score;
        let effects_before = g.effects.len();
        g.update_shots(&assets);
        assert_eq!(g.enemies.len(), 1, "shot does not remove enemy immediately");
        assert!(g.enemies[0].hit);
        assert_eq!(g.enemies[0].hp, 0);
        assert_eq!(g.enemies[0].vy, 1.0 + ((-5i32) >> 1) as f32,
            "enemy vy gets shot.vy >> 1 (arithmetic shift) when hp < 1");
        assert_eq!(g.shots.len(), 0, "non-heavy shot consumed by enemy");
        assert_eq!(g.score, score_before, "score/drop deferred to FUN_2e350");
        assert!(g.effects.len() > effects_before, "shot impact effect spawned");
        assert!(!g.effects.last().unwrap().started, "new effect processed next 2dfc0");
        g.update_enemies(&assets);
        assert!(g.enemies.is_empty(), "FUN_2e350 detonates hit/hp<=0 enemy");
        assert!(g.score > score_before, "score awarded on enemy detonation");

        // Heavy shot (kind 2) sets hp=0, pierces all enemies and keeps flying.
        let mut g2 = isolated_level(&assets);
        g2.spawn_interval = 99999;
        g2.spawn_timer = 99999;
        g2.spawn_enemy(&assets, 0, 160.0, 60.0);
        g2.spawn_enemy(&assets, 0, 160.0, 60.0);
        let er = g2.enemy_hit_rect(&assets, 0);
        let cx = (er.x1 + er.x2) * 0.5;
        let cy = (er.y1 + er.y2) * 0.5;
        let probe = Shot { x: 0.0, y: 0.0, vx: 0.0, vy: 0.0, kind: 2 };
        let sr0 = g2.shot_rect(&assets, &probe);
        let smx = (sr0.x1 + sr0.x2) * 0.5;
        let smy = (sr0.y1 + sr0.y2) * 0.5;
        g2.shots.push(Shot { x: cx - smx, y: cy + 2.0 - smy, vx: 0.0, vy: -2.0, kind: 2 });
        g2.update_shots(&assets);
        assert_eq!(g2.enemies.len(), 2);
        for e in &g2.enemies {
            assert!(e.hit && e.hp == 0, "heavy shot kills every overlapping enemy");
        }
        assert_eq!(g2.shots.len(), 1, "heavy shot pierces enemies and survives");
        g2.update_enemies(&assets);
        assert!(g2.enemies.is_empty());
        assert_eq!(g2.shots.len(), 1);
    }

    #[test]
    fn spell_sound_ids_and_semantics() {
        let assets = Assets::test_assets();
        // Corrected original SPELL_SFX IDs (0-based spell indices).
        assert_eq!(SPELL_SFX[4], 27);  // Deflater 0x1b
        assert_eq!(SPELL_SFX[8], 28);  // Pumper 0x1c
        assert_eq!(SPELL_SFX[10], 28); // Speed Ball 0x1c
        assert_eq!(SPELL_SFX[11], 27); // Slow Ball 0x1b
        assert_eq!(SPELL_SFX[22], 27); // Shrinker 0x1b

        // Pickup spawn plays SFX 0x1d.
        let mut g = isolated_level(&assets);
        let _ = g.drain_sfx();
        g.spawn_pickup(&assets, 5, 1, 160.0, 100.0);
        assert!(g.drain_sfx().iter().any(|&id| id == 0x1d));

        // Multiplier exponent is not clamped; score shifts use (exp & 0x1f).
        let mut g = isolated_level(&assets);
        g.score_exp = 0;
        g.apply_spell(&assets, 2, 20);
        assert_eq!(g.score_exp, 20);
        g.score = 0;
        g.add_score(1);
        assert_eq!(g.score, 1u32 << 20);
        g.score_exp = 31;
        g.score = 0;
        g.add_score(1);
        assert_eq!(g.score, 1u32 << 31);
        g.score_exp = 32;
        g.score = 0;
        g.add_score(1);
        assert_eq!(g.score, 1u32, "exponent is masked to 5 bits");
        g.score_exp = 0;
        g.apply_spell(&assets, 2, 40); // wraps short as in original
        assert_eq!(g.score_exp, (40i16) as i32);

        // Speed/Slow zero-vy behavior: Speed with vy=0 turns it negative
        // (-4 units/frame); Slow with vy=0 turns it positive (+4 units/frame).
        let mut g = isolated_level(&assets);
        g.balls.push(Ball {
            x: 100.0, y: 100.0, vx: 1.0, vy: 0.0,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        });
        g.apply_spell(&assets, 10, 1);
        assert_eq!(g.balls[0].vx, 1.25);
        assert_eq!(g.balls[0].vy, -0.25);
        g.balls[0].vx = 1.0; g.balls[0].vy = 0.0;
        g.apply_spell(&assets, 11, 1);
        assert_eq!(g.balls[0].vx, 0.75);
        // The original vy<1 path clamps to [-40,-4], so +4 is clamped to -4.
        assert_eq!(g.balls[0].vy, -0.25);

        // Glue effect timing: 5 records * 10 frames; activation on frame 50.
        let mut g = isolated_level(&assets);
        g.apply_spell(&assets, 5, 1);
        assert_eq!(g.glue_anim_timer, 50);
        assert!(!g.glue_active);
        for _ in 0..49 {
            g.advance_glue_timer();
            assert!(!g.glue_active);
        }
        assert_eq!(g.glue_anim_timer, 1);
        g.advance_glue_timer();
        assert_eq!(g.glue_anim_timer, 0);
        assert!(g.glue_active);
    }

    #[test]
    fn bier_cag_and_reactor_fidelity() {
        let assets = Assets::test_assets();
        let mut g = isolated_level(&assets);
        let sp3 = assets.rack.get(g.racket_sprite_at_size(3)).unwrap();
        let half = ((sp3.w as i32 - 2).max(0) >> 1) as f32;
        let min_x = LEFT + half;
        let max_x = RIGHT - half;

        // Bier first activation immediately re-seats the racket mirrored
        // around the racket bounds: x=(min_x+max_x)-pointer_x, y=pointer_y.
        g.pointer_valid = true;
        g.pointer_x = 140.0;
        g.pointer_y = 100.0;
        g.invert_timer = 0;
        g.apply_spell(&assets, 3, 1);
        assert_eq!(g.invert_timer, 64);
        assert_eq!(g.racket_cx, (min_x + max_x - 140.0).clamp(min_x, max_x).round());
        assert_eq!(g.racket_cy, 188.0, "normal y is clamped to 188");
        // Re-catching while active only adds timer, no re-seat.
        g.pointer_x = 120.0;
        let rx = g.racket_cx;
        g.apply_spell(&assets, 3, 1);
        assert_eq!(g.invert_timer, 128);
        assert_eq!(g.racket_cx, rx);

        // Expiry frame still places racket at mirrored pointer; next frame
        // normal pointer following resumes.
        g.pointer_x = 150.0;
        g.invert_timer = 1;
        let inp = GameInput {
            mouse_valid: true, mouse_x: 150.0, mouse_y: 100.0,
            ..GameInput::default()
        };
        g.racket_spawn_anim = false;
        g.update_racket(&assets, &inp);
        assert_eq!(g.invert_timer, 0);
        assert_eq!(g.racket_cx, (min_x + max_x - 150.0).clamp(min_x, max_x).round());
        assert_eq!(g.racket_cy, 188.0);
        g.update_racket(&assets, &inp);
        assert_eq!(g.racket_cx, 150.0f32.clamp(min_x, max_x).round());

        // C.A.G. activation clears Bier and re-seats at the mirrored pointer
        // position with clamped pointer y; clears cage timer.
        let mut g = isolated_level(&assets);
        g.pointer_valid = true;
        g.pointer_x = 140.0;
        g.pointer_y = 100.0;
        g.invert_timer = 100;
        g.cage_timer = 50;
        g.apply_spell(&assets, 12, 1);
        assert_eq!(g.cag_timer, 1024);
        assert_eq!(g.invert_timer, 0);
        assert_eq!(g.cage_timer, 0);
        assert_eq!(g.racket_cx, (min_x + max_x - 140.0).clamp(min_x, max_x).round());
        assert_eq!(g.racket_cy, 188.0);

        // C.A.G. targets the lowest non-glued ball or allowed pickup (skipping
        // spells {1,3,4,9,11,14,18,22}) and moves x by up to 8 px/frame.
        g.balls.clear();
        g.pickups.clear();
        g.enemies.clear();
        // Pickup scanning in FUN_2ae30 requires the first ball to move up;
        // keep a high ball with vy < 0 so the lower pickup wins the target.
        g.balls.push(Ball {
            x: 160.0, y: 50.0, vx: 0.0, vy: -1.0,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        });
        g.racket_cx = 160.0;
        g.racket_cy = 188.0;
        g.racket_prev_x = 160.0;
        g.racket_prev2_x = 160.0;
        g.cag_timer = 100;
        g.spawn_pickup(&assets, 5, 1, 100.0, 120.0); // allowed
        g.spawn_pickup(&assets, 1, 1, 220.0, 170.0); // excluded Knife
        let inp = GameInput::default();
        g.update_racket(&assets, &inp);
        assert_eq!(g.cag_timer, 99);
        assert_eq!(g.racket_cx, 152.0, "CAG chases allowed pickup, ignoring Knife");
        // Excluded-only pickup is ignored (racket does not chase it).
        g.pickups.clear();
        g.spawn_pickup(&assets, 1, 1, 220.0, 170.0);
        g.balls[0].x = 160.0;
        g.balls[0].vy = -1.0;
        g.cag_timer = 100;
        g.racket_cx = 160.0;
        g.racket_prev_x = 160.0;
        g.update_racket(&assets, &inp);
        assert_eq!(g.racket_cx, 160.0);
        // CAG still tracks on the frame its timer hits zero.
        g.pickups.clear();
        g.balls.clear();
        g.balls.push(Ball {
            x: 140.0, y: 100.0, vx: 0.0, vy: 0.0,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        });
        g.cag_timer = 1;
        g.racket_cx = 160.0;
        g.racket_prev_x = 160.0;
        g.update_racket(&assets, &inp);
        assert_eq!(g.cag_timer, 0);
        assert_eq!(g.racket_cx, 152.0);

        // Reactor: first activation moves y to home 188 and sets flag; repeat
        // activation does not reset y after the player has flown up.
        let mut g = isolated_level(&assets);
        g.reactor = false;
        g.racket_cy = 120.0;
        g.apply_spell(&assets, 13, 1);
        assert!(g.reactor);
        assert_eq!(g.racket_cy, 188.0);
        g.racket_spawn_anim = false;
        g.racket_prev_x = g.racket_cx;
        g.racket_prev2_x = g.racket_cx;
        let inp = GameInput {
            mouse_valid: true, mouse_x: g.racket_cx, mouse_y: 100.0,
            ..GameInput::default()
        };
        g.update_racket(&assets, &inp);
        assert_eq!(g.racket_cy, 100.0, "Reactor allows vertical pointer movement");
        g.apply_spell(&assets, 13, 1);
        assert_eq!(g.racket_cy, 100.0, "re-catching Reactor must not reset y");
    }

    #[test]
    fn boss_hud_hit_feedback_flash_and_sfx() {
        let assets = Assets::test_assets();
        let mut g = Game::new(&assets, 0, 5000);
        g.debug_start_boss(&assets, 1);
        g.boss_prev_boss_hp = 100;
        g.boss_prev_player_hp = 100;
        g.boss_hp = 100;
        g.player_hp = 100;
        g.boss_flash = 0;
        g.drain_sfx();
        // Boss energy change: clamp/update + flash +=12 + SFX 0x29.
        g.boss_hp = 96;
        g.boss_hud_feedback();
        let sfx = g.drain_sfx();
        assert!(sfx.iter().any(|&id| id == 0x29));
        assert_eq!(g.boss_prev_boss_hp, 96);
        assert_eq!(g.boss_flash_draw, 12, "pulse applied this frame");
        assert_eq!(g.boss_flash, 11, "counter decays by one per frame");
        // Next frame with no hp change applies the decremented value.
        g.boss_hud_feedback();
        assert_eq!(g.boss_flash_draw, 11);
        assert_eq!(g.boss_flash, 10);
        // Player energy change: flash is reset to 1 + SFX 0x2d.
        g.player_hp = 90;
        g.boss_hud_feedback();
        let sfx2 = g.drain_sfx();
        assert!(sfx2.iter().any(|&id| id == 0x2d));
        assert_eq!(g.boss_prev_player_hp, 90);
        assert_eq!(g.boss_flash_draw, 1);
        assert_eq!(g.boss_flash, 0);
        // Negative boss hp is clamped to 0 and mouth timer set to 5000.
        g.boss_hp = -3;
        g.boss_hud_feedback();
        assert_eq!(g.boss_hp, 0);
        assert_eq!(g.boss_mouth_timer, 5000);
    }

    #[test]
    fn escape_immediately_costs_life_without_death_animation() {
        let assets = Assets::test_assets();
        let mut g = isolated_level(&assets);
        g.spawn_interval = 99999;
        g.spawn_timer = 99999;
        g.breakable = 1;
        g.lives = 2;
        g.balls.push(Ball {
            x: 100.0, y: 50.0, vx: 0.0, vy: 0.0,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        });
        let mut inp = GameInput::default();
        inp.escape_pressed = true;
        let st = g.update(&assets, &inp);
        assert_eq!(st, GameStatus::Continue);
        assert_eq!(g.lives, 1);
        assert!(!g.death_anim, "Escape goes straight to cleanup, not animation");
        assert!(g.racket_spawn_anim, "level resets/respawns immediately");
        assert!(g.balls.len() == 1 && g.balls[0].glued);

        g.lives = 0;
        let st2 = g.update(&assets, &inp);
        assert_eq!(st2, GameStatus::GameOver);
        assert_eq!(g.lives, -1);
        assert!(!g.death_anim);
    }

    #[test]
    fn pause_key_semantics_match_original() {
        let assets = Assets::test_assets();
        let mut g = isolated_level(&assets);
        g.breakable = 1;
        g.balls.push(Ball {
            x: 100.0, y: 50.0, vx: 0.0, vy: 0.0,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        });
        // Space is the glued-ball release key, not a pause key.
        let mut inp = GameInput::default();
        inp.space_pressed = true;
        let _ = g.update(&assets, &inp);
        assert!(!g.paused, "Space must not pause normal gameplay");
        // P pauses.
        inp = GameInput::default();
        inp.p_pressed = true;
        let _ = g.update(&assets, &inp);
        assert!(g.paused);
        // Pause screen resumes on any of the original resume inputs.
        inp = GameInput::default();
        inp.space_pressed = true;
        let _ = g.update(&assets, &inp);
        assert!(!g.paused, "Space resumes the pause screen");
        inp = GameInput::default();
        inp.p_pressed = true;
        let _ = g.update(&assets, &inp);
        assert!(g.paused);
        inp = GameInput::default();
        inp.left_pressed = true;
        let _ = g.update(&assets, &inp);
        assert!(!g.paused, "left mouse click resumes the pause screen");
    }

    #[test]
    fn cag_pickup_scan_requires_first_ball_moving_up() {
        let assets = Assets::test_assets();
        let mut g = isolated_level(&assets);
        g.cag_timer = 100;
        g.balls.push(Ball {
            x: 40.0, y: 100.0, vx: 0.0, vy: 1.0,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        });
        // Allowed pickup (Extender) is lower than the ball. With first ball
        // vy >= 0 the original skips the pickup scan and targets the ball.
        g.spawn_pickup(&assets, 0, 1, 280.0, 110.0);
        let inp = GameInput::default();
        g.update_racket(&assets, &inp);
        assert_eq!(g.racket_cx, 152.0, "targeted ball at x=40, not pickup at x=280");
        // First ball moving up enables the pickup scan; pickup y=110 wins.
        g.racket_cx = 160.0;
        g.balls[0].vy = -1.0;
        g.update_racket(&assets, &inp);
        assert_eq!(g.racket_cx, 168.0, "pickup below the ball is targeted when vy < 0");
    }

    #[test]
    fn bulb_palette_fade_matches_original_factor_ramp() {
        let assets = Assets::test_assets();
        let mut g = isolated_level(&assets);
        assert_eq!(g.bulb_dim_factor(), 256);
        g.apply_spell(&assets, 9, 1);
        assert_eq!(g.bulb_timer, 128);
        assert_eq!(g.bulb_dim_factor(), 63, "activation dims to 63/256");
        g.bulb_timer = 127;
        assert_eq!(g.bulb_dim_factor(), 128, "fade starts at 128/256");
        g.bulb_timer = 1;
        assert_eq!(g.bulb_dim_factor(), 254);
        g.bulb_timer = 0;
        assert_eq!(g.bulb_dim_factor(), 256);

        let mut c = Canvas::new(2, 1);
        assert_eq!(c.dim, 256);
        c.dim = 63;
        c.set(0, 0, 0xffffff);
        assert_eq!(c.pix[0], 0x3e3e3e);
        c.dim = 128;
        c.set(1, 0, 0xffffff);
        assert_eq!(c.pix[1], 0x7f7f7f);
    }

    #[test]
    fn pickup_handler_score_order_and_dynamic_collect_flags() {
        let assets = Assets::test_assets();
        let mut g = isolated_level(&assets);
        g.breakable = 1;
        let r = g.racket_full_rect(&assets);
        let cx = (r.x1 + r.x2) * 0.5;
        let cy = (r.y1 + r.y2) * 0.5;

        // Interrogation (21) selects spell index 2 (Multiplier) when
        // (frame >> 2) & 31 == 2. The original scores the pickup after the
        // handler runs, so the 2 points use the new exponent (2 << 1 = 4).
        g.frame = 8;
        g.score = 0;
        g.highscore = 0;
        g.score_exp = 0;
        g.spawn_pickup(&assets, 21, 1, cx, cy - 1.0);
        let inp = GameInput::default();
        g.update_pickups(&assets, &inp);
        assert!(g.pickups.is_empty());
        assert_eq!(g.score_exp, 1);
        assert_eq!(g.score, 4, "pickup score uses exponent after spell handler");

        // Original checks the racket death/spawn flags for each pickup in the
        // loop. A fatal Knife first must prevent collecting an overlapping
        // second pickup in the same frame.
        g.score = 0;
        g.highscore = 0;
        g.score_exp = 0;
        g.shields = 0;
        g.cag_timer = 0;
        g.death_anim = false;
        g.racket_spawn_anim = false;
        g.pickups.clear();
        g.spawn_pickup(&assets, 1, 1, cx, cy - 1.0);
        g.spawn_pickup(&assets, 2, 1, cx, cy - 1.0);
        g.update_pickups(&assets, &inp);
        assert!(g.death_anim, "fatal Knife starts death animation");
        assert_eq!(g.pickups.len(), 1, "second pickup stays uncollected");
        assert_eq!(g.score_exp, 0, "second pickup's spell was not applied");
        assert_eq!(g.score, 2, "only the Knife pickup scored 2 points");
    }

    #[test]
    fn level_60_ends_without_boss6_and_checkpoint6_starts_hidden_boss6() {
        let assets = Assets::test_assets();

        // Finishing level index 59 (level 60) goes straight to the ending:
        // FUN_22c54 sets the end flag at counter 60 before boss/horde checks.
        let mut g = isolated_level(&assets);
        g.level_index = 59;
        g.load_level(&assets, 59);
        g.cells.iter_mut().for_each(|c| { c.btype = 0; c.flags = 0; });
        g.breakable = 0;
        g.pickups.clear();
        g.balls.clear();
        g.spawn_glued_ball(&assets);
        g.racket_spawn_anim = false;
        g.death_anim = false;
        g.intro_stage = 0;
        g.intro_enabled = false;
        let inp = GameInput::default();
        let st = g.update(&assets, &inp);
        assert_eq!(st, GameStatus::Victory);
        assert_eq!(g.phase as i32, Phase::Normal as i32);
        assert_eq!(g.boss_id, 0, "no boss 6 is scheduled after level 60");
        assert!(g.generated_code.is_none());

        // Checkpoint group 6 starts hidden boss 6; FUN_22c54 clamps the level
        // counter 60 to 59 and after boss 6's defeat FUN_00013fec generates
        // group 5 (59/10), then the final normal level 59 is loaded.
        let mut h = Game::new_with_lives(&assets, 59, 4, 5000);
        h.level_index = 58;
        h.debug_start_boss(&assets, 6);
        assert_eq!(h.phase as i32, Phase::Boss as i32);
        assert_eq!(h.boss_id, 6);
        h.boss_hp = 0;
        h.boss_prev_boss_hp = h.boss_max_hp;
        h.boss_prev_player_hp = 100;
        h.player_hp = 100;
        h.boss_end_state = 1;
        h.boss_end_timer = 0.5;
        h.boss_explode_timer = 1000.0;
        h.boss_fade = 0.0;
        let st = h.update_with_dt(&assets, &inp, 100.0);
        assert_eq!(st, GameStatus::Continue);
        assert_eq!(h.phase as i32, Phase::Normal as i32);
        assert_eq!(h.level_index, 59, "boss 6 leads into the final normal level");
        assert_eq!(h.checkpoint, 5, "13fec computes 59/10 = 5");
        assert_eq!(h.generated_code.as_deref(), Some("BBDC"));
    }

    #[test]
    fn non_heavy_shot_hits_all_covered_brick_columns() {
        let assets = Assets::test_assets();
        let mut g = isolated_level(&assets);
        g.breakable = 2;
        // Row 9 bricks are at y=96..103. Test shot sprite is 7x7 with dx=-2,
        // dy=-4: full rect for (30,100) is x 28..33, y 96..101, covering
        // columns 0 (x16..31) and 1 (x32..47) while centred on row 9.
        let row = 9usize;
        let idx0 = row * 18;
        let idx1 = idx0 + 1;
        g.cells[idx0].btype = 1;
        g.cells[idx1].btype = 1;
        g.score = 0;
        g.highscore = 0;
        g.score_exp = 0;
        g.shots.push(Shot { x: 30.0, y: 100.0, vx: 0.0, vy: 0.0, kind: 0 });
        g.update_shots(&assets);
        assert_eq!(g.cells[idx0].btype, 0, "first covered column destroyed");
        assert_eq!(g.cells[idx1].btype, 0, "second covered column also destroyed");
        assert_eq!(g.score, 2);
        assert_eq!(g.breakable, 0);
        assert!(g.shots.is_empty(), "non-heavy shot removed after scanning all columns");
    }

    #[test]
    fn cag_multiball_selection_matches_original_mixed_unit_compare() {
        let assets = Assets::test_assets();
        let mut g = isolated_level(&assets);
        g.racket_cx = 160.0;
        g.racket_cy = 188.0;
        g.racket_prev_x = 160.0;
        g.racket_prev2_x = 160.0;
        g.cag_timer = 100;
        // Original compares the next ball's fixed-point y against the previous
        // selected pixel y (`cmp dx, di`): ball 1 selects y=100 px; ball 2's
        // fixed y=90*16=1440 > 100, so ball 2 (x=280, higher on screen) wins.
        g.balls.push(Ball {
            x: 40.0, y: 100.0, vx: 0.0, vy: 0.0,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        });
        g.balls.push(Ball {
            x: 280.0, y: 90.0, vx: 0.0, vy: 0.0,
            size: 0, glued: false, glue_dx: 0.0, transpa: false, hit_count: 0, transpa_draw: false,
        });
        g.update_racket(&assets, &GameInput::default());
        assert_eq!(g.racket_cx, 168.0,
            "mixed-unit compare selects the second ball at x=280, not lowest x=40");
    }

    #[test]
    fn knife_sfx_only_plays_inside_original_guard() {
        let assets = Assets::test_assets();
        let mut g = isolated_level(&assets);
        g.cag_timer = 100;
        g.shields = 0;
        g.death_anim = false;
        g.drain_sfx();
        g.apply_spell(&assets, 1, 1);
        assert!(g.drain_sfx().is_empty(), "CAG-active blocked Knife must be silent");
        assert_eq!(g.shields, 0);
        assert!(!g.death_anim);

        g.cag_timer = 0;
        g.shields = 1;
        g.apply_spell(&assets, 1, 1);
        assert!(g.drain_sfx().iter().any(|&id| id == 27), "guarded Knife plays SFX 0x1b");
        assert_eq!(g.shields, 0);
        assert!(!g.death_anim);
    }

    #[test]
    fn boss_escape_checked_after_frame_and_win_takes_priority() {
        let assets = Assets::test_assets();
        // Boss dies and its end timer expires on the same frame Escape is
        // pressed: original checks win before Escape, so the win resolves.
        let mut g = Game::new(&assets, 0, 5000);
        g.level_index = 9;
        g.debug_start_boss(&assets, 1);
        g.boss_bullets.clear();
        g.boss_hp = 0;
        g.boss_prev_boss_hp = g.boss_max_hp;
        g.boss_prev_player_hp = 100;
        g.player_hp = 100;
        g.boss_end_state = 1;
        g.boss_end_timer = 0.5;
        g.boss_explode_timer = 1000.0;
        g.boss_fade = 0.0;
        let mut inp = GameInput::default();
        inp.escape_pressed = true;
        let st = g.update_with_dt(&assets, &inp, 100.0);
        assert_eq!(st, GameStatus::Continue, "win beats Escape on final timer frame");
        assert_eq!(g.phase as i32, Phase::Normal as i32);
        assert_eq!(g.level_index, 10);
        assert_eq!(g.generated_code.as_deref(), Some("ABD8"));

        // Escape during the fight returns failure after the frame updates.
        let mut g2 = Game::new(&assets, 0, 5000);
        g2.debug_start_boss(&assets, 1);
        g2.boss_bullets.clear();
        g2.boss_spacing_timer = 7;
        let mut inp2 = GameInput::default();
        inp2.escape_pressed = true;
        let st2 = g2.update_with_dt(&assets, &inp2, 10.0);
        assert_eq!(st2, GameStatus::GameOver);
        assert!((g2.boss_end_timer - 3800.0).abs() < 0.01,
            "no end state: original 3800 ms init timer untouched by Escape check");
    }

    #[test]
    fn transpa_cutoff_checked_before_ball_movement() {
        let assets = Assets::test_assets();
        let mut g = isolated_level(&assets);
        g.transpa_timer = 0;
        g.balls.push(Ball {
            x: 100.0, y: 151.5, vx: 0.0, vy: 1.0,
            size: 0, glued: false, glue_dx: 0.0, transpa: true, hit_count: 0, transpa_draw: false,
        });
        let inp = GameInput::default();
        g.update_balls(&assets, &inp);
        assert_eq!(g.balls[0].y, 152.5);
        assert!(g.balls[0].transpa,
            "pre-move y<=152 keeps transpa flag for this frame");
        assert_eq!(g.ball_sprite_idx(&g.balls[0]), 13);
        g.update_balls(&assets, &inp);
        assert_eq!(g.balls[0].y, 153.5);
        assert!(!g.balls[0].transpa, "pre-move y>152 clears flag before moving");
        assert!(g.balls[0].transpa_draw,
            "cutoff frame keeps the already-selected transpa sprite");
        assert_eq!(g.ball_sprite_idx(&g.balls[0]), 13);
        g.update_balls(&assets, &inp);
        assert_eq!(g.balls[0].y, 154.5);
        assert!(!g.balls[0].transpa_draw);
        assert_eq!(g.ball_sprite_idx(&g.balls[0]), 1,
            "next frame uses normal ball sprite");
    }
}
