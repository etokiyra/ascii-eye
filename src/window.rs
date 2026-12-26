//! Standalone resizable SDL2 window.

use std::thread;
use std::time::{Duration, Instant};

use sdl2::event::Event;
use sdl2::keyboard::Keycode;
use sdl2::mouse::MouseButton;
use sdl2::pixels::PixelFormatEnum;
use sdl2::video::{FullscreenType, Window};

use crate::eye::{
    self, EyeLayout, EyeSim, GlyphAtlas, Palette, DEFAULT_HEIGHT, DEFAULT_WIDTH, FPS_LIMIT, TITLE,
};
use crate::font::{hud_font, ColoredTile, Raster};
use crate::pointer::WindowPointer;

struct FrameLimiter {
    period: Duration,
    last_start: Option<Instant>,
    deadline: Instant,
}

impl FrameLimiter {
    fn new(fps: f64) -> Self {
        Self {
            period: Duration::from_secs_f64(1.0 / fps),
            last_start: None,
            deadline: Instant::now(),
        }
    }

    fn start(&mut self) -> f32 {
        let now = Instant::now();
        let dt = match self.last_start {
            Some(prev) => now.duration_since(prev).as_secs_f32(),
            None => self.period.as_secs_f32(),
        };
        self.last_start = Some(now);
        self.deadline = now + self.period;
        dt
    }

    fn wait(&self) {
        loop {
            let now = Instant::now();
            if now >= self.deadline {
                return;
            }
            thread::sleep(self.deadline - now);
        }
    }
}

fn blit_text(
    buf: &mut [u32],
    stride: usize,
    buf_w: i32,
    buf_h: i32,
    tile: &ColoredTile,
    x: i32,
    y: i32,
) {
    // HUD text tiles are pre-composited on black; copy only ink pixels so they
    // never punch black holes into the eye if a tiny window overlaps them.
    for ty in 0..tile.h as i32 {
        let dy = y + ty;
        if dy < 0 || dy >= buf_h {
            continue;
        }
        for tx in 0..tile.w as i32 {
            let dx = x + tx;
            if dx < 0 || dx >= buf_w {
                continue;
            }
            let p = tile.pixels[(ty as u32 * tile.w + tx as u32) as usize];
            if p != 0 {
                buf[dy as usize * stride + dx as usize] = p;
            }
        }
    }
}

struct Hud {
    width: u32,
    height: u32,
    font: Raster,
    controls: ColoredTile,
    mode: Option<ColoredTile>,
    notice: Option<ColoredTile>,
    margin_x: i32,
    margin_y: i32,
    fps_text: String,
    fps_tile: Option<ColoredTile>,
    fps_next_update: Instant,
}

impl Hud {
    fn new(width: u32, height: u32, mode_label: &str, notice: Option<&str>) -> Self {
        let font = hud_font();
        let margin_x = ((width as f32 * 0.015).round() as i32).max(8);
        let margin_y = ((height as f32 * 0.015).round() as i32).max(6);
        let controls_text = if width >= 760 {
            "F11 fullscreen   F fps   Esc quit   click the eye"
        } else if width >= 540 {
            "F11 fullscreen   F fps   Esc quit"
        } else {
            "F11  F fps  Esc"
        };
        let controls = font.render_text(controls_text, 0x80786A);
        let mode = if width >= 520 {
            Some(font.render_text(&format!("tracking: {mode_label}"), 0x6C7266))
        } else {
            None
        };
        let notice = notice.map(|n| {
            let max_w = (width as i32 - margin_x * 2).max(40) as u32;
            let full = n.to_uppercase();
            let mut text = full.clone();
            if font.text_width(&text) > max_w {
                text = if full.starts_with("WAYLAND") {
                    "WAYLAND: IN-WINDOW CURSOR ONLY".to_string()
                } else {
                    "CURSOR TRACKING: WINDOW ONLY".to_string()
                };
            }
            font.render_text(&text, 0xFF7A70)
        });
        Self {
            width,
            height,
            font,
            controls,
            mode,
            notice,
            margin_x,
            margin_y,
            fps_text: String::new(),
            fps_tile: None,
            fps_next_update: Instant::now(),
        }
    }

    fn update_fps(&mut self, fps_smooth: f32, now: Instant) {
        if now >= self.fps_next_update {
            self.fps_text = format!("FPS {:5.1}", fps_smooth);
            self.fps_tile = Some(self.font.render_text(&self.fps_text, 0xD0C6AA));
            self.fps_next_update = now + Duration::from_millis(120);
        }
    }

    fn draw(&self, buf: &mut [u32], stride: usize, show_fps: bool) {
        let w = self.width as i32;
        let h = self.height as i32;
        let mx = self.margin_x;
        let my = self.margin_y;
        if show_fps {
            if let Some(tile) = &self.fps_tile {
                blit_text(buf, stride, w, h, tile, mx, my);
            }
        }
        let controls_y = h - my - self.controls.h as i32;
        blit_text(buf, stride, w, h, &self.controls, mx, controls_y);
        if let Some(mode) = &self.mode {
            let x = w - mx - mode.w as i32;
            let y = h - my - mode.h as i32;
            blit_text(buf, stride, w, h, mode, x, y);
        }
        if let Some(notice) = &self.notice {
            let nh = notice.h as i32;
            let mut ny = h - my - self.controls.h as i32 - (nh / 2).max(6) - nh;
            if ny < my {
                ny = my;
            }
            let nx = (w - notice.w as i32) / 2;
            blit_text(buf, stride, w, h, notice, nx, ny);
        }
    }
}

fn rebuild(
    width: u32,
    height: u32,
    palette: &Palette,
    pointer: &WindowPointer,
    fps_smooth: f32,
) -> Result<(EyeLayout, GlyphAtlas, Vec<u32>, Hud), String> {
    let layout = EyeLayout::new(width, height, 1.0, palette);
    let atlas = GlyphAtlas::new(&layout.font, palette);
    let pixels = vec![0u32; width as usize * height as usize];
    let mut hud = Hud::new(width, height, pointer.mode_label, pointer.notice);
    if fps_smooth > 0.0 {
        hud.fps_text = format!("FPS {:5.1}", fps_smooth);
        hud.fps_tile = Some(hud.font.render_text(&hud.fps_text, 0xD0C6AA));
    }
    Ok((layout, atlas, pixels, hud))
}

pub fn run_window() -> Result<(), String> {
    let palette = Palette::eye();
    let sdl = sdl2::init().map_err(|e| format!("SDL init: {e}"))?;
    let video = sdl.video().map_err(|e| format!("SDL video: {e}"))?;
    let sdl_driver = video.current_video_driver();
    let pointer = WindowPointer::new(sdl_driver);
    eprintln!("[ascii-eye] pointer tracking: {}", pointer.mode_label);
    if let Some(notice) = pointer.notice {
        eprintln!("[ascii-eye] {notice}");
    }

    let window: Window = video
        .window(TITLE, DEFAULT_WIDTH, DEFAULT_HEIGHT)
        .resizable()
        .position_centered()
        .build()
        .map_err(|e| format!("SDL window: {e}"))?;
    let mut canvas = window
        .into_canvas()
        .build()
        .map_err(|e| format!("SDL renderer: {e}"))?;
    let texture_creator = canvas.texture_creator();
    let (mut out_w, mut out_h) = canvas.output_size().map_err(|e| e.to_string())?;

    let mut sim = EyeSim::new(0xA5C11);
    let (mut layout, mut atlas, mut pixels, mut hud) =
        rebuild(out_w, out_h, &palette, &pointer, 0.0)?;
    let mut texture = texture_creator
        .create_texture_streaming(PixelFormatEnum::RGB888, out_w, out_h)
        .map_err(|e| format!("SDL texture: {e}"))?;

    let mut event_pump = sdl.event_pump().map_err(|e| format!("SDL events: {e}"))?;
    let mut running = true;
    let mut show_fps = false;
    let mut fullscreen = false;
    let mut windowed_size = (out_w, out_h);
    let mut fps_smooth = 0.0f32;
    let mut limiter = FrameLimiter::new(FPS_LIMIT as f64);
    let debug = std::env::var("ASCII_EYE_FPS_DEBUG")
        .map(|v| !v.is_empty() && v != "0")
        .unwrap_or(false);
    let mut stat_start = Instant::now();
    let mut stat_frames = 0u64;
    let mut stat_eye = 0.0f64;

    while running {
        let dt = limiter.start();

        for event in event_pump.poll_iter() {
            match event {
                Event::Quit { .. } => running = false,
                Event::KeyDown {
                    keycode: Some(Keycode::Escape),
                    ..
                } => running = false,
                Event::KeyDown {
                    keycode: Some(Keycode::F11),
                    ..
                } => {
                    if !fullscreen {
                        windowed_size = (out_w, out_h);
                        let _ = canvas.window_mut().set_fullscreen(FullscreenType::Desktop);
                        fullscreen = true;
                    } else {
                        let _ = canvas.window_mut().set_fullscreen(FullscreenType::Off);
                        let _ = canvas
                            .window_mut()
                            .set_size(windowed_size.0, windowed_size.1);
                        fullscreen = false;
                    }
                }
                Event::KeyDown {
                    keycode: Some(Keycode::F),
                    ..
                } => {
                    show_fps = !show_fps;
                    hud.fps_next_update = Instant::now();
                }
                Event::MouseButtonDown {
                    mouse_btn: MouseButton::Left,
                    x,
                    y,
                    ..
                } => {
                    if layout.point_in_eye(x as f32, y as f32) {
                        sim.click_eye();
                    }
                }
                _ => {}
            }
        }
        if !running {
            break;
        }

        if let Ok(size) = canvas.output_size() {
            if size != (out_w, out_h) {
                out_w = size.0;
                out_h = size.1;
                let (nl, na, np, nh) = rebuild(out_w, out_h, &palette, &pointer, fps_smooth)?;
                layout = nl;
                atlas = na;
                pixels = np;
                hud = nh;
                texture = texture_creator
                    .create_texture_streaming(PixelFormatEnum::RGB888, out_w, out_h)
                    .map_err(|e| format!("SDL texture: {e}"))?;
            }
        }

        let mouse = event_pump.mouse_state();
        let win_pos = canvas.window().position();
        let local = (mouse.x() as f32, mouse.y() as f32);
        let cursor = pointer.cursor(local, win_pos).unwrap_or(local);
        let geom = (layout.cx, layout.cy, layout.radius);
        sim.update(dt, cursor.0, cursor.1, true, geom);

        let t_eye = Instant::now();
        pixels.fill(0);
        eye::draw_eye(&mut pixels, out_w as usize, &layout, &atlas, &palette, &sim);

        if dt > 0.0005 {
            let fps = 1.0 / dt;
            if fps_smooth <= 0.0 {
                fps_smooth = fps;
            } else {
                fps_smooth += (fps - fps_smooth) * 0.12;
            }
        }
        hud.update_fps(fps_smooth, Instant::now());
        hud.draw(&mut pixels, out_w as usize, show_fps);
        stat_eye += t_eye.elapsed().as_secs_f64();
        stat_frames += 1;

        let bytes: &[u8] =
            unsafe { std::slice::from_raw_parts(pixels.as_ptr() as *const u8, pixels.len() * 4) };
        texture
            .update(None, bytes, (out_w * 4) as usize)
            .map_err(|e| format!("SDL texture update: {e}"))?;
        canvas.clear();
        canvas
            .copy(&texture, None, None)
            .map_err(|e| format!("SDL copy: {e}"))?;
        canvas.present();

        if debug && stat_start.elapsed() >= Duration::from_secs(5) {
            let elapsed = stat_start.elapsed().as_secs_f64();
            eprintln!(
                "[ascii-eye] frames={:.2}/s eye_draw={:.2}ms window={}x{} smooth_fps={:.1}",
                stat_frames as f64 / elapsed,
                1000.0 * stat_eye / stat_frames.max(1) as f64,
                out_w,
                out_h,
                fps_smooth
            );
            stat_start = Instant::now();
            stat_frames = 0;
            stat_eye = 0.0;
        }
        limiter.wait();
    }
    let _ = (layout, atlas, hud);
    Ok(())
}
