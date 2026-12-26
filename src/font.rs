//! Embedded font rasterization and glyph caches.
//!
//! Liberation Mono is used for the ASCII eye grid and Liberation Sans for the
//! small HUD.  Both fonts are embedded in the executable so there is no font
//! lookup or external asset at runtime.  Each glyph tile is pre-rendered on
//! black for a (character, colour) pair; drawing a cell is then a plain copy.

use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont};

pub const MONO_BYTES: &[u8] = include_bytes!("../assets/fonts/LiberationMono-Regular.ttf");
pub const SANS_BYTES: &[u8] = include_bytes!("../assets/fonts/LiberationSans-Regular.ttf");

#[derive(Clone)]
pub struct ColoredTile {
    pub w: u32,
    pub h: u32,
    pub pixels: Vec<u32>,
}

pub struct Raster {
    font: FontRef<'static>,
    scale: PxScale,
    ascent: f32,
    descent: f32,
    line_h: u32,
    advance_m: u32,
}

impl Raster {
    fn at_px(bytes: &'static [u8], px: f32) -> Self {
        let font = FontRef::try_from_slice(bytes).expect("embedded font is valid");
        let scale = PxScale::from(px);
        let scaled = font.as_scaled(scale);
        let ascent = scaled.ascent();
        let descent = scaled.descent();
        let line_h = (ascent - descent).round().max(1.0) as u32;
        let advance_m = scaled.h_advance(scaled.glyph_id('M')).round().max(1.0) as u32;
        Self {
            font,
            scale,
            ascent,
            descent,
            line_h,
            advance_m,
        }
    }

    pub fn line_h(&self) -> u32 {
        self.line_h
    }

    pub fn advance_m(&self) -> u32 {
        self.advance_m
    }

    pub fn text_width(&self, text: &str) -> u32 {
        let scaled = self.font.as_scaled(self.scale);
        text.chars()
            .map(|c| scaled.h_advance(scaled.glyph_id(c)))
            .sum::<f32>()
            .ceil()
            .max(1.0) as u32
    }

    fn draw_glyph(
        &self,
        ch: char,
        origin_x: f32,
        baseline_y: f32,
        tile_w: u32,
        tile_h: u32,
        rgb: u32,
        target: &mut [u32],
    ) {
        let scaled = self.font.as_scaled(self.scale);
        let gid: GlyphId = scaled.glyph_id(ch);
        let glyph = gid.with_scale_and_position(self.scale, ab_glyph::point(origin_x, baseline_y));
        let Some(outlined) = self.font.outline_glyph(glyph) else {
            return;
        };
        let bounds = outlined.px_bounds();
        let ox = bounds.min.x.floor() as i32;
        let oy = bounds.min.y.floor() as i32;
        let r = ((rgb >> 16) & 0xFF) as f32;
        let g = ((rgb >> 8) & 0xFF) as f32;
        let b = (rgb & 0xFF) as f32;
        outlined.draw(|x, y, coverage| {
            let tx = ox + x as i32;
            let ty = oy + y as i32;
            if tx < 0 || ty < 0 || tx >= tile_w as i32 || ty >= tile_h as i32 {
                return;
            }
            let a = coverage.clamp(0.0, 1.0);
            if a <= 0.0 {
                return;
            }
            let idx = (ty as u32 * tile_w + tx as u32) as usize;
            let dst = target[idx];
            let dr = ((dst >> 16) & 0xFF) as f32;
            let dg = ((dst >> 8) & 0xFF) as f32;
            let db = (dst & 0xFF) as f32;
            let rr = (r * a + dr * (1.0 - a)).round().clamp(0.0, 255.0) as u32;
            let gg = (g * a + dg * (1.0 - a)).round().clamp(0.0, 255.0) as u32;
            let bb = (b * a + db * (1.0 - a)).round().clamp(0.0, 255.0) as u32;
            target[idx] = (rr << 16) | (gg << 8) | bb;
        });
    }

    /// Rasterize a single line of text, already composited on black.
    pub fn render_text(&self, text: &str, rgb: u32) -> ColoredTile {
        let w = self.text_width(text).max(1);
        let h = self.line_h;
        let mut pixels = vec![0u32; (w * h) as usize];
        let scaled = self.font.as_scaled(self.scale);
        let baseline = self.ascent.round();
        let mut pen_x = 0.0f32;
        for ch in text.chars() {
            if ch != ' ' {
                self.draw_glyph(ch, pen_x, baseline, w, h, rgb, &mut pixels);
            }
            pen_x += scaled.h_advance(scaled.glyph_id(ch));
        }
        ColoredTile { w, h, pixels }
    }
}

pub struct MonoFont {
    pub raster: Raster,
    pub cell_w: u32,
    pub cell_h: u32,
    baseline: f32,
}

impl MonoFont {
    /// Pick the pixel size whose natural line height is closest to `row_target`.
    pub fn for_row_target(row_target: f32) -> Self {
        let mut best_px = 10.0f32;
        let mut best_diff = f32::MAX;
        for px in 8..=110 {
            let r = Raster::at_px(MONO_BYTES, px as f32);
            let diff = (r.line_h as f32 - row_target).abs();
            if diff < best_diff {
                best_diff = diff;
                best_px = px as f32;
            }
        }
        let raster = Raster::at_px(MONO_BYTES, best_px);
        let cell_w = raster.advance_m();
        let cell_h = raster.line_h();
        let baseline = raster
            .ascent
            .round()
            .clamp(1.0, (cell_h.saturating_sub(1)).max(1) as f32);
        let _ = raster.descent;
        Self {
            raster,
            cell_w,
            cell_h,
            baseline,
        }
    }

    pub fn render_cell(&self, ch: char, rgb: u32) -> ColoredTile {
        let w = self.cell_w;
        let h = self.cell_h;
        let mut pixels = vec![0u32; (w * h) as usize];
        if ch != ' ' {
            self.raster
                .draw_glyph(ch, 0.0, self.baseline, w, h, rgb, &mut pixels);
        }
        ColoredTile { w, h, pixels }
    }
}

pub fn hud_font() -> Raster {
    Raster::at_px(SANS_BYTES, 14.0)
}
