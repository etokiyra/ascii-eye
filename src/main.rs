//! ascii-eye — a single-binary blood-red ASCII eye for Linux.
//!
//!   ascii-eye                 standalone resizable SDL2 window (uncapped FPS)
//!   ascii-eye --wallpaper     Hyprland layer-shell wallpaper (hard 60 FPS cap)
//!   ascii-eye --selftest      headless logic/render checks
//!   ascii-eye --snapshot PPM  render one still for previews (normal|bloodshot|closed)

mod eye;
mod font;
mod pointer;
mod wallpaper;
mod window;

use std::env;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::process::ExitCode;

use eye::{draw_eye, EyeLayout, EyeSim, GlyphAtlas, Palette};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() -> &'static str {
    "ASCII EYE // IT SEES YOU\n\
     \n\
     USAGE:\n\
     \x20 ascii-eye                     open the resizable uncapped window (FPS top-right)\n\
     \x20 ascii-eye --wallpaper         run as a Hyprland background-layer wallpaper (60 FPS cap)\n\
     \x20 ascii-eye --selftest          headless render/simulation checks\n\
     \x20 ascii-eye --snapshot FILE.ppm [--state normal|bloodshot|closed] [--size WxH]\n\
     \x20 ascii-eye --version | --help\n\
     \n\
     WINDOW CONTROLS:\n\
     \x20 move mouse      eye follows the pointer across the desktop where available\n\
     \x20 left click eye  snap shut, reopen wide and bloodshot\n\
     \x20 F               toggle the top-right FPS counter (on by default)\n\
     \x20 F11             toggle fullscreen\n\
     \x20 Esc             quit\n"
}

fn render_snapshot(path: &str, state: &str, width: u32, height: u32) -> Result<(), String> {
    let palette = Palette::eye();
    let layout = EyeLayout::new(width, height, 1.0, &palette);
    let atlas = GlyphAtlas::new(&layout.font, &palette);
    let mut sim = EyeSim::new(7);
    sim.time = 3.0;
    match state {
        "normal" => {
            sim.gx = 0.28;
            sim.gy = 0.10;
            sim.dil = 0.40;
        }
        "bloodshot" => {
            sim.gx = 0.0;
            sim.gy = 0.0;
            sim.dil = 0.93;
            sim.blood = 1.0;
            sim.open_eff = 1.2;
        }
        "closed" => {
            sim.open_eff = 0.0;
            sim.blood = 0.25;
        }
        other => {
            return Err(format!(
                "unknown snapshot state '{other}' (normal|bloodshot|closed)"
            ))
        }
    }
    let mut pixels = vec![0u32; width as usize * height as usize];
    draw_eye(&mut pixels, width as usize, &layout, &atlas, &palette, &sim);
    let file = File::create(path).map_err(|e| format!("create {path}: {e}"))?;
    let mut out = BufWriter::new(file);
    out.write_all(format!("P6\n{} {}\n255\n", width, height).as_bytes())
        .map_err(|e| e.to_string())?;
    let mut row = Vec::with_capacity(width as usize * 3);
    for y in 0..height as usize {
        row.clear();
        for x in 0..width as usize {
            let p = pixels[y * width as usize + x];
            row.push(((p >> 16) & 255) as u8);
            row.push(((p >> 8) & 255) as u8);
            row.push((p & 255) as u8);
        }
        out.write_all(&row).map_err(|e| e.to_string())?;
    }
    out.flush().map_err(|e| e.to_string())?;
    println!(
        "wrote {path} ({width}x{height}, state={state}, grid={}x{}, cells={}, cached_glyphs={})",
        layout.ncols,
        layout.nrows,
        layout.cells.len(),
        palette.colors.len() * eye::ALL_CHARS.len()
    );
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{}", usage());
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("ascii-eye {VERSION}");
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--selftest") {
        return match eye::self_test() {
            Ok(line) => {
                println!("{line}");
                println!("ALL RUST CORE SELF-TESTS PASSED");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("selftest failed: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if let Some(pos) = args.iter().position(|a| a == "--snapshot") {
        let Some(path) = args.get(pos + 1) else {
            eprintln!("--snapshot needs a file path");
            return ExitCode::FAILURE;
        };
        let mut state = "normal";
        let mut width = 1280u32;
        let mut height = 800u32;
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--state" => {
                    state = args.get(i + 1).map(|s| s.as_str()).unwrap_or("normal");
                    i += 2;
                }
                "--size" => {
                    if let Some(sz) = args.get(i + 1) {
                        if let Some((w, h)) = sz.split_once('x') {
                            if let (Ok(w), Ok(h)) = (w.parse::<u32>(), h.parse::<u32>()) {
                                if w >= 64 && h >= 64 && w <= 7680 && h <= 4320 {
                                    width = w;
                                    height = h;
                                }
                            }
                        }
                    }
                    i += 2;
                }
                _ => i += 1,
            }
        }
        return match render_snapshot(path, state, width, height) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("snapshot failed: {e}");
                ExitCode::FAILURE
            }
        };
    }
    let result = if args.iter().any(|a| a == "--wallpaper") {
        wallpaper::run_wallpaper()
    } else {
        window::run_window()
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("[ascii-eye] error: {e}");
            ExitCode::FAILURE
        }
    }
}
