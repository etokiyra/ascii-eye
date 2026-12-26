//! Core ASCII Eye engine: palette, procedural veins, layout, simulation, render.
//!
//! This is a direct port of the original pygame-ce Python eye.  Rendering writes
//! 0x00RRGGBB pixels into a plain `u32` framebuffer, which is then shared by the
//! SDL2 window (GPU streaming texture) and the Hyprland wallpaper (shared memory).

use std::f32::consts::PI;
use std::sync::OnceLock;

use crate::font::{ColoredTile, MonoFont};

pub const TITLE: &str = "ASCII EYE // IT SEES YOU";
pub const DEFAULT_WIDTH: u32 = 1120;
pub const DEFAULT_HEIGHT: u32 = 720;
pub const FPS_LIMIT: u32 = 60;

pub const EYE_ASPECT: f32 = 1.90;
pub const B_HALF: f32 = 1.0 / EYE_ASPECT;
pub const LID_EXP: f32 = 1.32;
pub const IRIS_RADIUS: f32 = 0.36;
pub const GAZE_X: f32 = 0.36;
pub const GAZE_Y: f32 = 0.20;
pub const WIDE_OPEN: f32 = 1.21;
pub const MAX_OPEN: f32 = 1.23;
pub const CLOSED_OPEN: f32 = 0.03;

pub const CLICK_CLOSE: f32 = 0.085;
pub const CLICK_SHUT: f32 = 0.14;
pub const CLICK_OPEN: f32 = 0.26;
pub const CLICK_SETTLE: f32 = 0.65;
pub const STARE_DELAY: f32 = 2.7;
pub const BLOOD_TAU: f32 = 3.2;

pub const ALL_CHARS: &[u8; 16] = b" .:-=+*#%@~|/\\_^";
pub const CH_COLON: usize = 2;
pub const CH_DASH: usize = 3;
pub const CH_EQ: usize = 4;
pub const CH_PLUS: usize = 5;
pub const CH_STAR: usize = 6;
pub const CH_HASH: usize = 7;
pub const CH_PCT: usize = 8;
pub const CH_AT: usize = 9;
pub const CH_TILDE: usize = 10;

pub const SCL_PAL_MAP: [usize; 10] = [0, 0, 1, 2, 2, 3, 4, 4, 5, 5];

#[inline]
pub fn ch(index: usize) -> char {
    ALL_CHARS[index.min(ALL_CHARS.len() - 1)] as char
}

pub fn blend_rgb(a: (u8, u8, u8), b: (u8, u8, u8), t: f32) -> (u8, u8, u8) {
    (
        (a.0 as f32 + (b.0 as f32 - a.0 as f32) * t).round() as u8,
        (a.1 as f32 + (b.1 as f32 - a.1 as f32) * t).round() as u8,
        (a.2 as f32 + (b.2 as f32 - a.2 as f32) * t).round() as u8,
    )
}

#[inline]
fn rgb_u32(rgb: (u8, u8, u8)) -> u32 {
    ((rgb.0 as u32) << 16) | ((rgb.1 as u32) << 8) | rgb.2 as u32
}

#[derive(Clone)]
pub struct Palette {
    pub colors: Vec<u32>,
    pub sclera: [[usize; 6]; 6],
    pub vein: [usize; 4],
    pub iris: [usize; 10],
    pub spec_warm: usize,
    pub spec_wet: usize,
    pub pupil_rim: usize,
    pub lid: [usize; 3],
    pub lid_rim: usize,
}

impl Palette {
    pub fn eye() -> Self {
        let mut colors: Vec<u32> = Vec::new();
        let mut add = |rgb: (u8, u8, u8)| -> usize {
            colors.push(rgb_u32(rgb));
            colors.len() - 1
        };
        let normal = [
            (58, 64, 59),
            (96, 101, 91),
            (142, 146, 130),
            (184, 185, 166),
            (218, 216, 199),
            (240, 238, 225),
        ];
        let blood = [
            (86, 32, 44),
            (146, 58, 74),
            (196, 100, 116),
            (225, 150, 158),
            (242, 190, 193),
            (253, 225, 227),
        ];
        let mut sclera = [[0usize; 6]; 6];
        for stage in 0..6 {
            let t = stage as f32 / 5.0;
            for j in 0..6 {
                sclera[stage][j] = add(blend_rgb(normal[j], blood[j], t));
            }
        }
        let vein = [
            add((82, 4, 12)),
            add((134, 6, 16)),
            add((196, 10, 24)),
            add((250, 36, 46)),
        ];
        let iris_colors = [
            (22, 0, 6),
            (46, 0, 9),
            (78, 1, 13),
            (112, 2, 18),
            (148, 4, 22),
            (184, 6, 25),
            (214, 10, 28),
            (236, 22, 36),
            (248, 44, 56),
            (255, 86, 92),
        ];
        let mut iris = [0usize; 10];
        for i in 0..10 {
            iris[i] = add(iris_colors[i]);
        }
        let spec_warm = add((255, 226, 222));
        let spec_wet = add((232, 252, 250));
        let pupil_rim = add((28, 1, 6));
        let lid = [add((92, 34, 38)), add((146, 60, 64)), add((198, 100, 102))];
        let lid_rim = add((124, 20, 32));
        Self {
            colors,
            sclera,
            vein,
            iris,
            spec_warm,
            spec_wet,
            pupil_rim,
            lid,
            lid_rim,
        }
    }
}

pub struct GlyphAtlas {
    pub tiles: Vec<Vec<ColoredTile>>,
}

impl GlyphAtlas {
    pub fn new(font: &MonoFont, palette: &Palette) -> Self {
        let mut tiles = Vec::with_capacity(palette.colors.len());
        for &color in &palette.colors {
            let mut row = Vec::with_capacity(ALL_CHARS.len());
            for i in 0..ALL_CHARS.len() {
                row.push(font.render_cell(ch(i), color));
            }
            tiles.push(row);
        }
        Self { tiles }
    }

    #[inline]
    pub fn tile(&self, color_id: usize, char_index: usize) -> &ColoredTile {
        &self.tiles[color_id][char_index]
    }
}

// ---------------------------------------------------------------------------
// Deterministic RNG + noise
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }

    #[inline]
    pub fn f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) / 16777216.0
    }

    #[inline]
    pub fn uniform(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f32()
    }

    #[inline]
    pub fn chance(&mut self, p: f32) -> bool {
        self.f32() < p
    }
}

#[inline]
fn hash01(ix: i32, iy: i32, seed: u32) -> f32 {
    let mut h = (ix as i32).wrapping_mul(374761393) as u32;
    h = h.wrapping_add((iy as i32).wrapping_mul(668265263) as u32);
    h = h.wrapping_add(seed.wrapping_mul(1442695041));
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    h ^= h >> 16;
    (h & 0x00FF_FFFF) as f32 / 16777215.0
}

fn value_noise(x: f32, y: f32, seed: u32) -> f32 {
    let ix = x.floor();
    let iy = y.floor();
    let fx = x - ix;
    let fy = y - iy;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let xi = ix as i32;
    let yi = iy as i32;
    let a = hash01(xi, yi, seed);
    let b = hash01(xi + 1, yi, seed);
    let c = hash01(xi, yi + 1, seed);
    let d = hash01(xi + 1, yi + 1, seed);
    (a * (1.0 - ux) + b * ux) * (1.0 - uy) + (c * (1.0 - ux) + d * ux) * uy
}

fn fbm(x: f32, y: f32, seed: u32) -> f32 {
    0.55 * value_noise(x, y, seed)
        + 0.28 * value_noise(x * 2.03 + 5.1, y * 2.03 - 1.7, seed.wrapping_add(11))
        + 0.17 * value_noise(x * 4.10 - 2.3, y * 4.10 + 4.2, seed.wrapping_add(23))
}

// ---------------------------------------------------------------------------
// Procedural branching veins (generated once, rasterized per layout)
// ---------------------------------------------------------------------------

struct Vein {
    pts: Vec<(f32, f32, f32)>,
    thick: i32,
}

struct VeinGen {
    rng: Rng,
    veins: Vec<Vein>,
    burst: bool,
}

impl VeinGen {
    #[allow(clippy::too_many_arguments)]
    fn add_branch(
        &mut self,
        mut u: f32,
        mut v: f32,
        mut angle: f32,
        length: f32,
        depth: i32,
        strength: f32,
        thick: i32,
        branch_prob: f32,
        max_branches: i32,
        phase: f32,
    ) {
        let step = 0.009f32;
        let n = ((length / step) as i32).max(2);
        let mut pts = Vec::with_capacity(n as usize);
        let mut branches: Vec<(f32, f32, f32, f32, i32, f32, i32)> = Vec::new();
        for i in 0..n {
            let frac = i as f32 / (n - 1) as f32;
            let taper = 1.0 - 0.26 * frac * frac;
            pts.push((u, v, strength * taper));
            let base: f32 = if u < 0.0 { 0.0 } else { PI };
            let diff = (base - angle).sin().atan2((base - angle).cos());
            angle += 0.030 * diff
                + 0.125 * (i as f32 * 0.17 + phase).sin()
                + self.rng.uniform(-0.16, 0.16);
            let au = u.abs().min(0.985);
            let h = B_HALF * (1.0 - au * au).max(0.0).powf(LID_EXP);
            if v.abs() > h * 0.78 {
                angle += if v > 0.0 { -0.62 } else { 0.62 };
            } else if i > 2 && v.abs() > h * 0.60 {
                angle += if v > 0.0 { -0.11 } else { 0.11 };
            }
            u += angle.cos() * step;
            v += angle.sin() * step;
            if u.abs() > 0.992 || v.abs() > B_HALF * 1.04 {
                break;
            }
            if depth < 3
                && (branches.len() as i32) < max_branches
                && i > 3
                && i < n - 3
                && self.rng.chance(branch_prob)
            {
                let side = if self.rng.chance(0.5) { -1.0 } else { 1.0 };
                let ba = angle + side * self.rng.uniform(0.48, 1.05);
                let blen = (n - i) as f32 * step * self.rng.uniform(0.40, 0.68);
                if blen > 0.075 {
                    let bthick = if self.burst && thick > 1 && self.rng.chance(0.28) {
                        thick
                    } else {
                        1
                    };
                    branches.push((
                        u,
                        v,
                        ba,
                        blen,
                        depth + 1,
                        strength * self.rng.uniform(0.68, 0.84),
                        bthick,
                    ));
                }
            }
        }
        self.veins.push(Vein { pts, thick });
        let child_max = (max_branches - 1).max(1);
        let child_prob = branch_prob * 0.86;
        for (bu, bv, ba, blen, bd, bs, bt) in branches {
            let child_phase = phase + self.rng.uniform(0.5, 2.5);
            self.add_branch(
                bu,
                bv,
                ba,
                blen,
                bd,
                bs,
                bt,
                child_prob,
                child_max,
                child_phase,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn root(
        &mut self,
        u0: f32,
        v0: f32,
        angle0: f32,
        length: f32,
        strength: f32,
        thick: i32,
        prob: f32,
        max_branches: i32,
    ) {
        let phase = self.rng.uniform(0.0, 2.0 * PI);
        self.add_branch(
            u0,
            v0,
            angle0,
            length,
            0,
            strength,
            thick,
            prob,
            max_branches,
            phase,
        );
    }

    fn generate(mut self) -> Vec<Vein> {
        let burst = self.burst;
        if !burst {
            for side in [-1.0f32, 1.0] {
                let base = if side < 0.0 { 0.0 } else { PI };
                for k in 0..3 {
                    let u0 = side * self.rng.uniform(0.925, 0.972);
                    let h = B_HALF * (1.0 - u0 * u0).max(0.0).powf(LID_EXP);
                    let v0 = self.rng.uniform(-0.60, 0.60) * h;
                    let a0 = base + self.rng.uniform(-0.52, 0.52);
                    let len = self.rng.uniform(0.58, 0.90);
                    self.root(
                        u0,
                        v0,
                        a0,
                        len,
                        if k == 0 { 0.84 } else { 0.79 },
                        if k == 0 { 2 } else { 1 },
                        0.072,
                        2,
                    );
                }
            }
        } else {
            for side in [-1.0f32, 1.0] {
                let base = if side < 0.0 { 0.0 } else { PI };
                for k in 0..4 {
                    let u0 = side * self.rng.uniform(0.900, 0.975);
                    let h = B_HALF * (1.0 - u0 * u0).max(0.0).powf(LID_EXP);
                    let v0 = self.rng.uniform(-0.60, 0.60) * h;
                    let a0 = base + self.rng.uniform(-0.56, 0.56);
                    let len = self.rng.uniform(0.78, 1.12);
                    self.root(
                        u0,
                        v0,
                        a0,
                        len,
                        if k < 2 { 0.94 } else { 0.88 },
                        if k < 2 { 2 } else { 1 },
                        0.094,
                        3,
                    );
                }
                for k in 0..4 {
                    let u0 = side * self.rng.uniform(0.30, 0.82);
                    let h = B_HALF * (1.0 - u0 * u0).max(0.0).powf(LID_EXP);
                    let top = k % 2 == 0;
                    let v0 = if top { -h * 0.80 } else { h * 0.80 };
                    let toward_y: f32 = if top { 1.0 } else { -1.0 };
                    let a0 = toward_y.atan2(-0.55 * side);
                    let len = self.rng.uniform(0.24, 0.46);
                    let strength = self.rng.uniform(0.72, 0.84);
                    self.root(u0, v0, a0, len, strength, 1, 0.052, 2);
                }
            }
        }
        self.veins
    }
}

fn base_veins() -> &'static Vec<Vein> {
    static VEINS: OnceLock<Vec<Vein>> = OnceLock::new();
    VEINS.get_or_init(|| {
        VeinGen {
            rng: Rng::new(0xE7E1337),
            veins: Vec::new(),
            burst: false,
        }
        .generate()
    })
}

fn burst_veins() -> &'static Vec<Vein> {
    static VEINS: OnceLock<Vec<Vein>> = OnceLock::new();
    VEINS.get_or_init(|| {
        VeinGen {
            rng: Rng::new(0xB100D5),
            veins: Vec::new(),
            burst: true,
        }
        .generate()
    })
}

#[allow(clippy::too_many_arguments)]
fn rasterize_veins(
    veins: &[Vein],
    x0: f32,
    y0: f32,
    cell_w: f32,
    cell_h: f32,
    cx: f32,
    cy: f32,
    radius: f32,
    ncols: usize,
    nrows: usize,
) -> Vec<f32> {
    let mut field = vec![0.0f32; ncols * nrows];
    for vein in veins {
        for &(u, v, s) in &vein.pts {
            let px = cx + u * radius;
            let py = cy + v * radius;
            let col_f = ((px - x0) / cell_w).floor();
            let row_f = ((py - y0) / cell_h).floor();
            if col_f < 0.0 || row_f < 0.0 {
                continue;
            }
            let col = col_f as usize;
            let row = row_f as usize;
            if col >= ncols || row >= nrows {
                continue;
            }
            if s > field[row * ncols + col] {
                field[row * ncols + col] = s;
            }
            if vein.thick >= 2 {
                let hval = s * 0.55;
                let vval = s * 0.40;
                let mut put = |c: usize, r: usize, val: f32| {
                    let idx = r * ncols + c;
                    if val > field[idx] {
                        field[idx] = val;
                    }
                };
                if col > 0 {
                    put(col - 1, row, hval);
                }
                if col + 1 < ncols {
                    put(col + 1, row, hval);
                }
                if row > 0 {
                    put(col, row - 1, vval);
                }
                if row + 1 < nrows {
                    put(col, row + 1, vval);
                }
            }
        }
    }
    field
}

// ---------------------------------------------------------------------------
// Pre-baked sclera noise + iris fibre tables
// ---------------------------------------------------------------------------

const SCLERA_NX: usize = 112;
const SCLERA_NY: usize = 76;
const SCLERA_VMIN: f32 = -(B_HALF * MAX_OPEN + 0.06);
const SCLERA_VMAX: f32 = B_HALF * MAX_OPEN + 0.06;

fn sclera_lum_grid() -> &'static Vec<f32> {
    static GRID: OnceLock<Vec<f32>> = OnceLock::new();
    GRID.get_or_init(|| {
        let mut grid = vec![0.0f32; SCLERA_NX * SCLERA_NY];
        for iy in 0..SCLERA_NY {
            let v =
                SCLERA_VMIN + (SCLERA_VMAX - SCLERA_VMIN) * (iy as f32 + 0.5) / SCLERA_NY as f32;
            for ix in 0..SCLERA_NX {
                let u = -1.0 + 2.0 * (ix as f32 + 0.5) / SCLERA_NX as f32;
                let n1 = fbm(u * 7.3 + 2.1, v * 10.5 - 3.4, 101);
                let n2 = value_noise(u * 31.0, v * 47.0, 233);
                let mut lum = 0.835 + 0.19 * (n1 - 0.5) + 0.055 * (n2 - 0.5);
                lum -= 0.27 * (u * u * 0.74 + 0.10 * u.abs());
                grid[iy * SCLERA_NX + ix] = lum.clamp(0.26, 0.985);
            }
        }
        grid
    })
}

const IRIS_TEX_N: usize = 96;

fn iris_tex_grid() -> &'static Vec<f32> {
    static GRID: OnceLock<Vec<f32>> = OnceLock::new();
    GRID.get_or_init(|| {
        let n = IRIS_TEX_N;
        let mut tex = vec![0.0f32; n * n];
        for iy in 0..n {
            let ny = -1.0 + 2.0 * (iy as f32 + 0.5) / n as f32;
            for ix in 0..n {
                let nx = -1.0 + 2.0 * (ix as f32 + 0.5) / n as f32;
                let r2 = nx * nx + ny * ny;
                if r2 > 1.0 {
                    continue;
                }
                let r = r2.sqrt();
                let th = ny.atan2(nx);
                let s1 = (th * 17.0 + 2.4 * (th * 3.0 + 0.7).sin() + 7.2 * r).sin();
                let s2 = (th * 39.0 - 12.0 * r + 1.7 * (th * 5.0 + 1.1).sin()).sin();
                let s3 = (th * 7.0 + 3.4 * r + 1.3).sin();
                let fib = 0.5 + 0.27 * s1 + 0.14 * s2 + 0.10 * s3;
                let glow = (1.0 - r).max(0.0).powf(0.62);
                let hot = (-(((r - 0.26) * 5.0).powi(2))).exp();
                let mut b = 0.20 + 0.68 * glow + 0.20 * hot;
                b += (0.36 * fib - 0.18) * (0.48 + 0.52 * (1.0 - r));
                if r > 0.88 {
                    b *= 1.0 - 0.58 * ((r - 0.88) / 0.12);
                }
                tex[iy * n + ix] = b;
            }
        }
        tex
    })
}

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub struct Cell {
    pub x: i32,
    pub y: i32,
    pub u: f32,
    pub v: f32,
    pub av: f32,
    pub hb: f32,
    pub inv_hb: f32,
    pub lum: f32,
    pub base_vein: f32,
    pub burst_vein: f32,
}

#[derive(Clone, Copy)]
pub struct SeamCell {
    pub x: i32,
    pub y: i32,
    pub chi: usize,
    pub cid: usize,
}

pub struct EyeLayout {
    pub width: u32,
    pub height: u32,
    pub cx: f32,
    pub cy: f32,
    pub radius: f32,
    pub ncols: usize,
    pub nrows: usize,
    pub cells: Vec<Cell>,
    pub closed_cells: Vec<SeamCell>,
    pub font: MonoFont,
}

impl EyeLayout {
    pub fn new(width: u32, height: u32, density: f32, palette: &Palette) -> Self {
        let w = width.max(2);
        let h = height.max(2);
        let cx = w as f32 * 0.5;
        let cy = h as f32 * 0.485;
        let radius = (w as f32 * 0.42).min(h as f32 * 0.36 * EYE_ASPECT).max(1.0);
        let density = density.clamp(0.45, 1.0);
        let row_target = (h as f32 / (56.0 * density)).clamp(10.0, 52.0);
        let font = MonoFont::for_row_target(row_target);
        let cell_w = font.cell_w;
        let cell_h = font.cell_h;
        let cw = cell_w as f32;
        let ch = cell_h as f32;

        let x_min = cx + (-1.018) * radius;
        let x_max = cx + 1.018 * radius;
        let y_min = cy + (-B_HALF * MAX_OPEN - 0.018) * radius;
        let y_max = cy + (B_HALF * MAX_OPEN + 0.018) * radius;
        let col0 = (x_min / cw).floor() as i32;
        let row0 = (y_min / ch).floor() as i32;
        let x0 = col0 as f32 * cw;
        let y0 = row0 as f32 * ch;
        let ncols = (((x_max - x0) / cw).ceil() as usize).max(1);
        let nrows = (((y_max - y0) / ch).ceil() as usize).max(1);

        let base_field =
            rasterize_veins(base_veins(), x0, y0, cw, ch, cx, cy, radius, ncols, nrows);
        let burst_field =
            rasterize_veins(burst_veins(), x0, y0, cw, ch, cx, cy, radius, ncols, nrows);
        let lum_grid = sclera_lum_grid();
        let inv_r = 1.0 / radius;
        let inv_lvspan = (SCLERA_NY - 1) as f32 / (SCLERA_VMAX - SCLERA_VMIN);
        let half_lnx = (SCLERA_NX - 1) as f32 * 0.5;

        let mut cells = Vec::new();
        for row in 0..nrows {
            let py = y0 + row as f32 * ch;
            let v = (py + ch * 0.5 - cy) * inv_r;
            let av = v.abs();
            let gy = ((v - SCLERA_VMIN) * inv_lvspan).clamp(0.0, SCLERA_NY as f32 - 1.001);
            let ry = gy as usize;
            let ty = gy - ry as f32;
            let row0_idx = ry * SCLERA_NX;
            let row1_idx = (ry + 1) * SCLERA_NX;
            for col in 0..ncols {
                let px = x0 + col as f32 * cw;
                let u = (px + cw * 0.5 - cx) * inv_r;
                let au = u.abs();
                if au >= 0.999 {
                    continue;
                }
                let one_minus = 1.0 - u * u;
                if one_minus <= 0.0 {
                    continue;
                }
                let hb = B_HALF * one_minus.powf(LID_EXP);
                if av > hb * MAX_OPEN + 0.004 {
                    continue;
                }
                let gx_n = ((u + 1.0) * half_lnx).clamp(0.0, SCLERA_NX as f32 - 1.001);
                let rx = gx_n as usize;
                let tx = gx_n - rx as f32;
                let l0 = lum_grid[row0_idx + rx]
                    + (lum_grid[row0_idx + rx + 1] - lum_grid[row0_idx + rx]) * tx;
                let l1 = lum_grid[row1_idx + rx]
                    + (lum_grid[row1_idx + rx + 1] - lum_grid[row1_idx + rx]) * tx;
                let lum = l0 + (l1 - l0) * ty;
                cells.push(Cell {
                    x: px as i32,
                    y: py as i32,
                    u,
                    v,
                    av,
                    hb,
                    inv_hb: 1.0 / hb,
                    lum,
                    base_vein: base_field[row * ncols + col],
                    burst_vein: burst_field[row * ncols + col],
                });
            }
        }

        // Closed eyelid seam.
        let mut closed_cells = Vec::new();
        for col in 0..ncols {
            let px = x0 + col as f32 * cw;
            let u = (px + cw * 0.5 - cx) * inv_r;
            let au = u.abs();
            if au > 0.975 {
                continue;
            }
            let v_line = B_HALF * (0.050 + 0.105 * (1.0 - u * u));
            let target_y = cy + v_line * radius;
            let row = ((target_y - ch * 0.5 - y0) / ch).round() as i32;
            if row < 0 || row as usize >= nrows {
                continue;
            }
            let py = (y0 + row as f32 * ch) as i32;
            let jitter = hash01(col as i32, 31, 7);
            let jitter2 = hash01(col as i32, 57, 19);
            let jitter3 = hash01(col as i32, 83, 29);

            let (chi, cid) = if au > 0.86 {
                (
                    if jitter < 0.50 { CH_TILDE } else { CH_DASH },
                    palette.lid[0],
                )
            } else if au > 0.62 {
                (
                    if jitter < 0.50 {
                        CH_EQ
                    } else if jitter < 0.82 {
                        CH_PLUS
                    } else {
                        CH_STAR
                    },
                    if jitter < 0.60 {
                        palette.lid[1]
                    } else {
                        palette.lid[0]
                    },
                )
            } else if au > 0.30 {
                (
                    if jitter < 0.35 {
                        CH_EQ
                    } else if jitter < 0.65 {
                        CH_PLUS
                    } else if jitter < 0.90 {
                        CH_STAR
                    } else {
                        CH_HASH
                    },
                    if jitter < 0.45 {
                        palette.lid[1]
                    } else {
                        palette.lid[2]
                    },
                )
            } else {
                (
                    if jitter < 0.40 {
                        CH_HASH
                    } else if jitter < 0.68 {
                        CH_PCT
                    } else {
                        CH_STAR
                    },
                    if jitter < 0.72 {
                        palette.lid[2]
                    } else {
                        palette.lid[1]
                    },
                )
            };
            closed_cells.push(SeamCell {
                x: px as i32,
                y: py,
                chi,
                cid,
            });

            if au < 0.74 {
                let row2 = row + 1;
                if (row2 as usize) < nrows {
                    let (chi2, cid2) = if au < 0.24 {
                        (
                            if jitter2 < 0.50 {
                                CH_STAR
                            } else if jitter2 < 0.82 {
                                CH_EQ
                            } else {
                                CH_PLUS
                            },
                            if jitter2 < 0.38 {
                                palette.lid[2]
                            } else {
                                palette.lid[1]
                            },
                        )
                    } else if au < 0.50 {
                        (
                            if jitter2 < 0.55 {
                                CH_PLUS
                            } else if jitter2 < 0.85 {
                                CH_EQ
                            } else {
                                CH_STAR
                            },
                            if jitter2 < 0.70 {
                                palette.lid[1]
                            } else {
                                palette.lid[0]
                            },
                        )
                    } else {
                        (
                            if jitter2 < 0.55 { CH_EQ } else { CH_DASH },
                            if jitter2 < 0.65 {
                                palette.lid[0]
                            } else {
                                palette.lid[1]
                            },
                        )
                    };
                    if !(au > 0.64 && jitter2 < 0.40) {
                        closed_cells.push(SeamCell {
                            x: px as i32,
                            y: (y0 + row2 as f32 * ch) as i32,
                            chi: chi2,
                            cid: cid2,
                        });
                    }
                }
            }
            if au < 0.34 {
                let row3 = row + 2;
                if (row3 as usize) < nrows {
                    let chi3 = if jitter3 < 0.55 { CH_EQ } else { CH_DASH };
                    let cid3 = if jitter3 < 0.35 {
                        palette.lid[1]
                    } else {
                        palette.lid[0]
                    };
                    if !(au > 0.26 && jitter3 < 0.40) {
                        closed_cells.push(SeamCell {
                            x: px as i32,
                            y: (y0 + row3 as f32 * ch) as i32,
                            chi: chi3,
                            cid: cid3,
                        });
                    }
                }
            }
        }

        Self {
            width: w,
            height: h,
            cx,
            cy,
            radius,
            ncols,
            nrows,
            cells,
            closed_cells,
            font,
        }
    }

    #[inline]
    pub fn point_in_eye(&self, px: f32, py: f32) -> bool {
        let u = (px - self.cx) / self.radius;
        if u.abs() >= 1.0 {
            return false;
        }
        let hb = B_HALF * (1.0 - u * u).max(0.0).powf(LID_EXP);
        let v = (py - self.cy) / self.radius;
        v.abs() <= hb * 1.08
    }
}

// ---------------------------------------------------------------------------
// Simulation
// ---------------------------------------------------------------------------

pub struct EyeSim {
    rng: Rng,
    pub time: f32,
    pub gx: f32,
    pub gy: f32,
    gvx: f32,
    gvy: f32,
    twx: f32,
    twy: f32,
    pub dil: f32,
    pub blood: f32,
    pub click_t: Option<f32>,
    pub open_eff: f32,
    pub stare: f32,
    pub staring: bool,
    last_px: Option<f32>,
    last_py: Option<f32>,
    last_move_t: f32,
    pvx: f32,
    pvy: f32,
    blink_t0: Option<f32>,
    blink_durs: (f32, f32, f32),
    next_blink: f32,
    twitch_t0: Option<f32>,
    twitch_dur: f32,
    twitch_amp: f32,
    next_twitch: f32,
    next_gaze_twitch: f32,
}

impl EyeSim {
    pub fn new(seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let next_blink = rng.uniform(1.1, 2.6);
        let next_twitch = rng.uniform(0.8, 2.2);
        let next_gaze_twitch = rng.uniform(0.7, 2.2);
        Self {
            rng,
            time: 0.0,
            gx: 0.0,
            gy: 0.0,
            gvx: 0.0,
            gvy: 0.0,
            twx: 0.0,
            twy: 0.0,
            dil: 0.38,
            blood: 0.0,
            click_t: None,
            open_eff: 1.0,
            stare: 0.0,
            staring: false,
            last_px: None,
            last_py: None,
            last_move_t: 0.0,
            pvx: 0.0,
            pvy: 0.0,
            blink_t0: None,
            blink_durs: (0.07, 0.04, 0.17),
            next_blink,
            twitch_t0: None,
            twitch_dur: 0.1,
            twitch_amp: 0.15,
            next_twitch,
            next_gaze_twitch,
        }
    }

    pub fn click_eye(&mut self) {
        self.click_t = Some(0.0);
        self.blood = 1.0;
        self.blink_t0 = None;
        self.twitch_t0 = None;
        self.next_blink = self.next_blink.max(self.time + 2.0);
        self.next_twitch = self.next_twitch.max(self.time + 2.6);
        self.next_gaze_twitch = self.next_gaze_twitch.max(self.time + 0.6);
        self.gvx += self.rng.uniform(-0.8, 0.8);
        self.gvy += self.rng.uniform(-0.4, 0.4);
    }

    fn start_blink(&mut self) {
        let close = self.rng.uniform(0.055, 0.085);
        let hold = self.rng.uniform(0.025, 0.06);
        let reopen = self.rng.uniform(0.13, 0.21);
        self.blink_durs = (close, hold, reopen);
        self.blink_t0 = Some(self.time);
        let total = close + hold + reopen;
        let gap = if self.rng.chance(0.17) {
            self.rng.uniform(0.14, 0.24)
        } else {
            self.rng.uniform(1.5, 5.2)
        };
        self.next_blink = self.time + total + gap;
    }

    pub fn update(
        &mut self,
        dt_in: f32,
        px: f32,
        py: f32,
        has_pointer: bool,
        geom: (f32, f32, f32),
    ) {
        let dt = if dt_in <= 0.0 {
            1.0 / 60.0
        } else {
            dt_in.clamp(0.0, 0.05)
        };
        self.time += dt;
        let (cx, cy, radius) = geom;

        if has_pointer {
            let moved = match (self.last_px, self.last_py) {
                (Some(lx), Some(ly)) => (px - lx).abs() + (py - ly).abs() > 0.6,
                _ => true,
            };
            if moved {
                self.last_move_t = self.time;
            }
            if let (Some(lx), Some(ly)) = (self.last_px, self.last_py) {
                let mut ivx = (px - lx) / dt;
                let mut ivy = (py - ly) / dt;
                if ivx.abs() > 20000.0 || ivy.abs() > 20000.0 {
                    ivx = 0.0;
                    ivy = 0.0;
                }
                let kv = 1.0 - (-dt * 14.0).exp();
                self.pvx += (ivx - self.pvx) * kv;
                self.pvy += (ivy - self.pvy) * kv;
            }
            self.last_px = Some(px);
            self.last_py = Some(py);
        } else {
            let kd = (-dt * 9.0).exp();
            self.pvx *= kd;
            self.pvy *= kd;
        }

        let idle = (self.time - self.last_move_t) >= STARE_DELAY;
        self.staring = idle;
        let stare_target = if idle { 1.0 } else { 0.0 };
        let ks = 1.0 - (-dt * if idle { 1.6 } else { 7.0 }).exp();
        self.stare = (self.stare + (stare_target - self.stare) * ks).clamp(0.0, 1.0);

        let (dx, dy, dist) = if has_pointer {
            let dx = px - cx;
            let dy = py - cy;
            (dx, dy, (dx * dx + dy * dy).sqrt())
        } else {
            (0.0, 0.0, 0.0)
        };

        let (tx, ty) = if !idle && dist > 1e-4 {
            let mag = (dist / (0.55 * radius)).min(1.0);
            (dx / dist * mag, dy / dist * mag)
        } else {
            (0.0, 0.0)
        };

        if self.time >= self.next_gaze_twitch {
            self.next_gaze_twitch = self.time + self.rng.uniform(0.55, 2.7);
            if !idle {
                let mut amp = self.rng.uniform(0.045, 0.115);
                if self.rng.chance(0.14) {
                    amp *= 1.75;
                }
                let ang = self.rng.uniform(0.0, 2.0 * PI);
                self.twx += ang.cos() * amp;
                self.twy += ang.sin() * amp * 0.75;
            }
        }
        let decay = (-dt * 15.0).exp();
        self.twx *= decay;
        self.twy *= decay;

        let (omega, zeta, tw_scale) = if idle {
            (2.05, 0.92, 0.30)
        } else {
            (10.0, 0.80, 1.0)
        };
        let target_x = tx + self.twx * tw_scale;
        let target_y = ty + self.twy * tw_scale;
        let steps = if dt > 0.018 { 2 } else { 1 };
        let hdt = dt / steps as f32;
        for _ in 0..steps {
            let ax = omega * omega * (target_x - self.gx) - 2.0 * zeta * omega * self.gvx;
            let ay = omega * omega * (target_y - self.gy) - 2.0 * zeta * omega * self.gvy;
            self.gvx += ax * hdt;
            self.gvy += ay * hdt;
            self.gx += self.gvx * hdt;
            self.gy += self.gvy * hdt;
        }
        if self.gx > 1.12 {
            self.gx = 1.12;
            self.gvx *= 0.5;
        } else if self.gx < -1.12 {
            self.gx = -1.12;
            self.gvx *= 0.5;
        }
        if self.gy > 1.12 {
            self.gy = 1.12;
            self.gvy *= 0.5;
        } else if self.gy < -1.12 {
            self.gy = -1.12;
            self.gvy *= 0.5;
        }

        let prox = if dist > 1e-4 {
            1.0 / (1.0 + (dist / (0.85 * radius)).powi(2))
        } else {
            1.0
        };
        let mut dil_target = if idle {
            0.24 + 0.50 * prox
        } else {
            let radial = if dist > 1.0 {
                (dx * self.pvx + dy * self.pvy) / dist
            } else {
                0.0
            };
            let flee = (radial / (radius * 1.6)).clamp(-1.0, 1.0);
            0.10 + 0.82 * prox - 0.085 * flee
        };
        dil_target = dil_target.clamp(0.07, 0.97);

        let mut open_scale = 1.0f32;
        if let Some(ct) = self.click_t {
            let t = ct + dt;
            self.click_t = Some(t);
            let c1 = CLICK_CLOSE;
            let c2 = c1 + CLICK_SHUT;
            let c3 = c2 + CLICK_OPEN;
            let c4 = c3 + CLICK_SETTLE;
            if t < c1 {
                let p = t / c1;
                open_scale = 1.0 - p * p * p;
                dil_target = 0.22;
            } else if t < c2 {
                open_scale = 0.0;
                dil_target = 0.22;
            } else if t < c3 {
                let p = (t - c2) / CLICK_OPEN;
                open_scale = WIDE_OPEN * (1.0 - (1.0 - p).powi(3));
                let u = (t - c2) / (CLICK_OPEN + CLICK_SETTLE);
                dil_target = dil_target.max(0.95 - 0.35 * u);
            } else if t < c4 {
                let p = (t - c3) / CLICK_SETTLE;
                open_scale = 1.0 + (WIDE_OPEN - 1.0) * (1.0 - p).powi(2);
                let u = (t - c2) / (CLICK_OPEN + CLICK_SETTLE);
                dil_target = dil_target.max(0.95 - 0.35 * u);
            } else {
                self.click_t = None;
                open_scale = 1.0;
            }
        }
        self.dil += (dil_target - self.dil) * (1.0 - (-dt * 5.6).exp());
        self.dil = self.dil.clamp(0.06, 0.99);

        if self.blood > 0.0 {
            self.blood *= (-dt / BLOOD_TAU).exp();
            if self.blood < 0.004 {
                self.blood = 0.0;
            }
        }

        if self.click_t.is_some() {
            self.blink_t0 = None;
            self.twitch_t0 = None;
            self.open_eff = open_scale.clamp(0.0, MAX_OPEN);
            return;
        }

        if self.blink_t0.is_none() && self.time >= self.next_blink {
            self.start_blink();
        }
        let mut blink_closed = 0.0f32;
        if let Some(t0) = self.blink_t0 {
            let t = self.time - t0;
            let (c, h, o) = self.blink_durs;
            if t < c {
                let p = t / c;
                blink_closed = p * p * (3.0 - 2.0 * p);
            } else if t < c + h {
                blink_closed = 1.0;
            } else if t < c + h + o {
                let p = (t - c - h) / o;
                blink_closed = 1.0 - p * p * (3.0 - 2.0 * p);
            } else {
                blink_closed = 0.0;
                self.blink_t0 = None;
            }
        }

        if self.twitch_t0.is_none() && self.time >= self.next_twitch {
            self.twitch_t0 = Some(self.time);
            self.twitch_dur = self.rng.uniform(0.07, 0.14);
            self.twitch_amp = self.rng.uniform(0.10, 0.24);
            let next = self.time + self.twitch_dur + self.rng.uniform(0.7, 3.2);
            self.next_twitch = next;
        }
        let mut twitch_closed = 0.0f32;
        if let Some(t0) = self.twitch_t0 {
            let p = (self.time - t0) / self.twitch_dur;
            if p >= 1.0 {
                self.twitch_t0 = None;
            } else {
                twitch_closed = self.twitch_amp * (PI * p).sin().powi(2);
            }
        }
        let wide_bias = 0.028 * self.stare;
        self.open_eff = (1.0 + wide_bias) * (1.0 - blink_closed) * (1.0 - twitch_closed);
    }
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

#[inline]
fn blit_tile(
    buf: &mut [u32],
    stride: usize,
    buf_w: i32,
    buf_h: i32,
    tile: &ColoredTile,
    x: i32,
    y: i32,
) {
    let tw = tile.w as i32;
    let th = tile.h as i32;
    if x >= buf_w || y >= buf_h {
        return;
    }
    let x_start = (-x).max(0) as u32;
    let y_start = (-y).max(0) as u32;
    let x_end = (buf_w - x).min(tw) as u32;
    let y_end = (buf_h - y).min(th) as u32;
    if x_start >= x_end || y_start >= y_end {
        return;
    }
    for ty in y_start..y_end {
        let src_row = (ty * tile.w) as usize;
        let dst_row = (y + ty as i32) as usize * stride;
        for tx in x_start..x_end {
            let dst_x = (x + tx as i32) as usize;
            buf[dst_row + dst_x] = tile.pixels[src_row + tx as usize];
        }
    }
}

pub fn draw_eye(
    buf: &mut [u32],
    stride: usize,
    layout: &EyeLayout,
    atlas: &GlyphAtlas,
    palette: &Palette,
    sim: &EyeSim,
) {
    let buf_w = layout.width as i32;
    let buf_h = layout.height as i32;
    let time_now = sim.time;
    let open_eff = sim.open_eff;

    if open_eff <= CLOSED_OPEN {
        for seam in &layout.closed_cells {
            blit_tile(
                buf,
                stride,
                buf_w,
                buf_h,
                atlas.tile(seam.cid, seam.chi),
                seam.x,
                seam.y,
            );
        }
        return;
    }

    let inv_open = 1.0 / open_eff;
    let gx = sim.gx;
    let gy = sim.gy;
    let ox = gx * GAZE_X;
    let oy = gy * GAZE_Y;

    let gx_eff = gx.abs().min(1.08);
    let fs = (1.0 - 0.62 * gx_eff * gx_eff).max(0.30).sqrt();
    let inv_rx = 1.0 / (IRIS_RADIUS * fs);
    let inv_ry = 1.0 / IRIS_RADIUS;

    let dil = sim.dil;
    let inv_ph = 1.0 / (0.86 + 0.06 * dil);
    let hw0 = 0.03 + 0.70 * dil.powf(1.45);

    let blood = sim.blood;
    let blood_group: usize = if blood > 0.018 {
        ((blood * 5.999) as i32).clamp(0, 5) as usize
    } else {
        0
    };
    let pal0 = palette.sclera[blood_group];
    let pal1 = palette.sclera[(blood_group + 1).min(5)];
    let pal2 = palette.sclera[(blood_group + 2).min(5)];

    let [vein0, vein1, vein2, vein3] = palette.vein;
    let iris_pal = palette.iris;
    let spec_warm = palette.spec_warm;
    let spec_wet = palette.spec_wet;
    let pupil_rim = palette.pupil_rim;
    let lid_rim = palette.lid_rim;

    let iris_tex = iris_tex_grid();
    let blood_vein_boost = 0.42 * blood;
    let base_vein_boost = 0.16 * blood;
    let has_blood = blood > 0.004;
    let pulse = 0.022 * (time_now * 2.3).sin();

    for cell in &layout.cells {
        if cell.av > cell.hb * open_eff {
            continue;
        }
        let dx = cell.u - ox;
        let dy = cell.v - oy;
        let nx = dx * inv_rx;
        let ny = dy * inv_ry;
        let r2 = nx * nx + ny * ny;

        if r2 <= 1.0 {
            // Wet corneal highlight.
            let hx = nx + 0.34;
            let hy = ny + 0.37;
            let ex = 0.914 * hx + 0.406 * hy;
            let ey = -0.406 * hx + 0.914 * hy;
            let d_main = (ex * ex) / 0.081 + (ey * ey) / 0.017;
            let mut spec = 0.0f32;
            if d_main < 1.25 {
                spec = (-1.35 * d_main).exp();
            }
            let gx2 = nx - 0.30;
            let gy2 = ny - 0.32;
            let g2 = gx2 * gx2 + gy2 * gy2;
            if g2 < 0.0100 {
                spec += 0.62 * (-g2 / 0.0048).exp();
            }
            if spec > 0.0 {
                spec *= 0.94 + 0.06 * (time_now * 2.7 + nx * 5.0).sin();
                if spec > 0.56 {
                    let (cid, chi) = if spec > 0.84 {
                        (spec_wet, CH_AT)
                    } else {
                        (spec_warm, CH_PCT)
                    };
                    blit_tile(
                        buf,
                        stride,
                        buf_w,
                        buf_h,
                        atlas.tile(cid, chi),
                        cell.x,
                        cell.y,
                    );
                    continue;
                }
            }

            // Slit pupil.
            let yp = ny * inv_ph;
            let mut hw = 0.0f32;
            let mut an = 0.0f32;
            let mut in_pupil_band = false;
            if yp > -1.0 && yp < 1.0 {
                in_pupil_band = true;
                hw = hw0 * (1.0 - yp * yp).powf(0.72);
                an = nx.abs();
                if an < hw {
                    if an > hw * 0.86 {
                        blit_tile(
                            buf,
                            stride,
                            buf_w,
                            buf_h,
                            atlas.tile(pupil_rim, CH_COLON),
                            cell.x,
                            cell.y,
                        );
                    }
                    continue;
                }
            }

            // Textured iris.
            let tx =
                ((nx + 1.0) * IRIS_TEX_N as f32 * 0.5).clamp(0.0, (IRIS_TEX_N - 1) as f32) as usize;
            let ty =
                ((ny + 1.0) * IRIS_TEX_N as f32 * 0.5).clamp(0.0, (IRIS_TEX_N - 1) as f32) as usize;
            let mut b = iris_tex[ty * IRIS_TEX_N + tx];
            if spec > 0.20 {
                b += (spec - 0.20) * 0.50;
            }
            if in_pupil_band {
                let gap = an - hw;
                if gap < 0.28 {
                    let ruff = 1.0 - gap / 0.28;
                    b += 0.15 * ruff * ruff;
                }
            }
            b += pulse * (1.0 - r2);
            let b = b.clamp(0.015, 0.999);
            let mut idx = (b * 10.0) as usize;
            idx = idx.clamp(1, 9);
            blit_tile(
                buf,
                stride,
                buf_w,
                buf_h,
                atlas.tile(iris_pal[idx], idx),
                cell.x,
                cell.y,
            );
            continue;
        }

        // Sclera.
        let mut edge = cell.av * cell.inv_hb * inv_open;
        if edge > 1.15 {
            edge = 1.15;
        }
        if edge > 0.905 {
            blit_tile(
                buf,
                stride,
                buf_w,
                buf_h,
                atlas.tile(lid_rim, CH_EQ),
                cell.x,
                cell.y,
            );
            continue;
        }
        let mut lum = cell.lum * (1.0 - 0.40 * edge * edge * edge);
        if cell.v < 0.0 && edge > 0.32 {
            lum *= 1.0 - 0.30 * (edge - 0.32) / 0.68;
        }
        let lvl = ((lum * 8.35 + 0.35) as i32).clamp(1, 8) as usize;

        let mut vscore = cell.base_vein;
        if cell.base_vein > 0.0 {
            vscore = (cell.base_vein + base_vein_boost).min(1.0);
        }
        if has_blood {
            let bv = cell.burst_vein * blood;
            if bv > vscore {
                vscore = bv;
            }
        }
        if vscore > 0.27 {
            let heat = vscore * 0.78 + blood_vein_boost;
            let vc = if heat < 0.55 {
                vein0
            } else if heat < 0.82 {
                vein1
            } else if heat < 1.06 {
                vein2
            } else {
                vein3
            };
            let vl = ((3.0 + vscore * 5.8) as usize).min(9);
            blit_tile(
                buf,
                stride,
                buf_w,
                buf_h,
                atlas.tile(vc, vl),
                cell.x,
                cell.y,
            );
        } else {
            let sc = SCL_PAL_MAP[lvl];
            let blush_pal = if r2 < 1.26 {
                pal2
            } else if r2 < 1.56 {
                pal1
            } else {
                pal0
            };
            blit_tile(
                buf,
                stride,
                buf_w,
                buf_h,
                atlas.tile(blush_pal[sc], lvl),
                cell.x,
                cell.y,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// A small pure-logic smoke test entry, reused by `--selftest` and tests
// ---------------------------------------------------------------------------

pub fn self_test() -> Result<String, String> {
    let palette = Palette::eye();
    let mut reds: Vec<usize> = Vec::new();
    reds.extend(palette.iris);
    reds.extend(palette.vein);
    reds.extend(palette.lid);
    reds.push(palette.lid_rim);
    for cid in &reds {
        let c = palette.colors[*cid];
        let r = ((c >> 16) & 255) as f32;
        let g = ((c >> 8) & 255) as f32;
        let b = (c & 255) as f32;
        if !(r > g * 1.45 && r > b && b >= g) {
            return Err(format!("non-red-family colour: #{c:06x}"));
        }
    }
    let layout = EyeLayout::new(1120, 720, 1.0, &palette);
    let atlas = GlyphAtlas::new(&layout.font, &palette);
    if layout.cells.len() < 3000 || layout.closed_cells.len() < 200 {
        return Err("layout too small".into());
    }
    if atlas.tiles.len() != palette.colors.len() || atlas.tiles[0].len() != ALL_CHARS.len() {
        return Err("glyph atlas size mismatch".into());
    }
    let geom = (layout.cx, layout.cy, layout.radius);
    let (x, y) = (layout.cx, layout.cy);
    let mut buf = vec![0u32; layout.width as usize * layout.height as usize];

    // Render all lid states.
    let mut sim = EyeSim::new(11);
    for open in [0.0, 0.05, 0.4, 1.0, 1.21] {
        buf.fill(0);
        sim.open_eff = open;
        draw_eye(
            &mut buf,
            layout.width as usize,
            &layout,
            &atlas,
            &palette,
            &sim,
        );
        if !buf.iter().any(|p| *p != 0) {
            return Err("empty frame".into());
        }
    }

    let mut sim = EyeSim::new(1);
    for _ in 0..78 {
        sim.update(1.0 / 60.0, x, y, true, geom);
    }
    let near = sim.dil;
    for _ in 0..90 {
        sim.update(1.0 / 60.0, x + 2.0 * layout.radius, y, true, geom);
    }
    let far = sim.dil;
    if !(near > 0.85 && far < 0.35) {
        return Err(format!("pupil response out of range: {near} / {far}"));
    }

    let mut sim = EyeSim::new(2);
    let fx = x + 2.0 * layout.radius;
    for _ in 0..72 {
        sim.update(1.0 / 60.0, fx, y, true, geom);
    }
    let before = sim.gx;
    for _ in 0..288 {
        sim.update(1.0 / 60.0, fx, y, true, geom);
    }
    if !(before.abs() > 0.8 && sim.gx.abs() < 0.03 && sim.staring) {
        return Err(format!("idle stare failed: {before} -> {}", sim.gx));
    }

    let mut sim = EyeSim::new(3);
    for _ in 0..60 {
        sim.update(1.0 / 60.0, x, y, true, geom);
    }
    sim.click_eye();
    let mut closed = false;
    let mut max_open = 0.0f32;
    let mut reopened_bloodshot = false;
    let mut blood_after = 0.0f32;
    for i in 0..300 {
        sim.update(1.0 / 60.0, x, y, true, geom);
        closed |= sim.open_eff <= CLOSED_OPEN;
        max_open = max_open.max(sim.open_eff);
        if max_open > 1.15 && sim.blood > 0.7 {
            reopened_bloodshot = true;
        }
        if i == 150 {
            blood_after = sim.blood;
        }
    }
    if !(closed
        && max_open > 1.15
        && reopened_bloodshot
        && blood_after > 0.3
        && sim.click_t.is_none())
    {
        return Err("click sequence failed".into());
    }

    let mut sim = EyeSim::new(4);
    let mut full_blinks = 0;
    let mut was_closed = false;
    for _ in 0..2700 {
        sim.update(1.0 / 60.0, x, y, true, geom);
        let is_closed = sim.open_eff <= CLOSED_OPEN;
        if is_closed && !was_closed {
            full_blinks += 1;
        }
        was_closed = is_closed;
    }
    if full_blinks < 5 {
        return Err("not enough blinks".into());
    }

    Ok(format!(
        "OK palette={} colours, grid={}x{}, cells={}, closed={}, cached={}, near={:.2}, far={:.2}, blood_after={:.2}, blinks={}",
        palette.colors.len(),
        layout.ncols,
        layout.nrows,
        layout.cells.len(),
        layout.closed_cells.len(),
        palette.colors.len() * ALL_CHARS.len(),
        near,
        far,
        blood_after,
        full_blinks
    ))
}
