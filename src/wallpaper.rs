//! Hyprland wallpaper mode: render the eye off-screen and present it on the
//! Wayland background layer through the embedded `layerhost` helper.
//!
//! The helper is the same small C program from the Python version; it is
//! compiled by build.rs and embedded in this binary.  At runtime it is written
//! to `$XDG_RUNTIME_DIR` and spawned once per monitor.  Pixels are rendered
//! zero-copy straight into the shared-memory slot the helper will attach.

use std::env;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use memmap2::MmapMut;

use crate::eye::{self, EyeLayout, EyeSim, GlyphAtlas, Palette};
use crate::pointer;

const EMBEDDED_HELPER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/layerhost"));
const FPS_CEILING: f64 = 59.95;
const HEADER_SIZE: usize = 4096;
const SLOTS: usize = 3;
const OFF_READY_SEQ: usize = 0;
const OFF_READY_SLOT: usize = 4;
const OFF_BUSY_MASK: usize = 8;
const OFF_COMMITTED_SEQ: usize = 12;
const OFF_HOST_READY: usize = 16;
const OFF_WIDTH: usize = 20;
const OFF_HEIGHT: usize = 24;

static SIGNAL_STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_sig: libc::c_int) {
    SIGNAL_STOP.store(true, Ordering::SeqCst);
}

fn log(message: &str) {
    eprintln!("[ascii-eye-wallpaper] {message}");
}

#[inline]
fn get_u32(map: &MmapMut, off: usize) -> u32 {
    let mut b = [0u8; 4];
    b.copy_from_slice(&map[off..off + 4]);
    u32::from_le_bytes(b)
}

#[inline]
fn set_u32(map: &mut MmapMut, off: usize, value: u32) {
    map[off..off + 4].copy_from_slice(&value.to_le_bytes());
}

fn ensure_helper() -> Result<(PathBuf, bool), String> {
    if !EMBEDDED_HELPER.is_empty() {
        let runtime = env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
        let path =
            PathBuf::from(runtime).join(format!("ascii-eye-layerhost-{}", std::process::id()));
        fs::write(&path, EMBEDDED_HELPER).map_err(|e| format!("writing helper: {e}"))?;
        let mut perms = fs::metadata(&path)
            .map_err(|e| e.to_string())?
            .permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).map_err(|e| e.to_string())?;
        return Ok((path, true));
    }
    if let Ok(path) = env::var("ASCII_EYE_LAYERHOST") {
        if PathBuf::from(&path).is_file() {
            return Ok((PathBuf::from(path), false));
        }
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("layerhost");
            if candidate.is_file() {
                return Ok((candidate, false));
            }
        }
    }
    if PathBuf::from("layerhost").is_file() {
        return Ok((PathBuf::from("layerhost"), false));
    }
    Err(
        "layerhost helper was not embedded at build time and no ./layerhost binary was found; \
         install gcc/wayland-client/wayland-protocols and rebuild, or run ./build_layerhost.sh"
            .into(),
    )
}

#[derive(Default, Clone)]
struct SurfaceStats {
    frames: u64,
    eye_seconds: f64,
    paused: bool,
}

struct SurfaceHost {
    child: Child,
    map: MmapMut,
    shm_path: PathBuf,
    width: u32,
    height: u32,
    slot_size: usize,
    slot_cursor: usize,
}

impl SurfaceHost {
    fn spawn(
        helper: &PathBuf,
        index: usize,
        width: u32,
        height: u32,
        output: &str,
    ) -> Result<Self, String> {
        let runtime = env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
        let shm_path = PathBuf::from(&runtime).join(format!(
            "ascii-eye-rust-{}-{}.shm",
            std::process::id(),
            index
        ));
        let slot_size = width as usize * height as usize * 4;
        let total = HEADER_SIZE + SLOTS * slot_size;
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&shm_path)
            .map_err(|e| format!("shm create {}: {e}", shm_path.display()))?;
        file.set_len(total as u64).map_err(|e| e.to_string())?;
        let mut map = unsafe { MmapMut::map_mut(&file).map_err(|e| e.to_string())? };
        set_u32(&mut map, OFF_WIDTH, width);
        set_u32(&mut map, OFF_HEIGHT, height);

        let mut cmd = Command::new(helper);
        cmd.arg("--shm")
            .arg(&shm_path)
            .arg("--width")
            .arg(width.to_string())
            .arg("--height")
            .arg(height.to_string())
            .arg("--notify-fd")
            .arg("0")
            .arg("--ack-fd")
            .arg("1");
        if !output.is_empty() {
            cmd.arg("--output").arg(output);
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        let mut child = cmd.spawn().map_err(|e| format!("spawning helper: {e}"))?;

        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if get_u32(&map, OFF_HOST_READY) == 1 {
                break;
            }
            if let Ok(Some(status)) = child.try_wait() {
                return Err(format!("layerhost exited early ({status})"));
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err("layerhost did not configure the layer surface".into());
            }
            thread::sleep(Duration::from_millis(4));
        }
        Ok(Self {
            child,
            map,
            shm_path,
            width,
            height,
            slot_size,
            slot_cursor: 0,
        })
    }

    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn pick_slot(&mut self, stop: &AtomicBool) -> Option<usize> {
        let deadline = Instant::now() + Duration::from_millis(250);
        loop {
            if stop.load(Ordering::Relaxed) || SIGNAL_STOP.load(Ordering::Relaxed) {
                return None;
            }
            if !self.alive() {
                return None;
            }
            let busy = get_u32(&self.map, OFF_BUSY_MASK);
            for step in 0..SLOTS {
                let slot = (self.slot_cursor + step) % SLOTS;
                if busy & (1 << slot) == 0 {
                    self.slot_cursor = (slot + 1) % SLOTS;
                    return Some(slot);
                }
            }
            if Instant::now() > deadline {
                return None;
            }
            thread::sleep(Duration::from_micros(500));
        }
    }

    fn slot_pixels(&mut self, slot: usize) -> &mut [u32] {
        let offset = HEADER_SIZE + slot * self.slot_size;
        unsafe {
            std::slice::from_raw_parts_mut(
                self.map.as_mut_ptr().add(offset) as *mut u32,
                self.width as usize * self.height as usize,
            )
        }
    }

    fn publish(&mut self, slot: usize, seq: u32) {
        set_u32(&mut self.map, OFF_READY_SLOT, slot as u32);
        set_u32(&mut self.map, OFF_READY_SEQ, seq);
        if let Some(stdin) = self.child.stdin.as_mut() {
            let _ = stdin.write_all(b"x");
            let _ = stdin.flush();
        }
    }

    fn wait_ack(&mut self, seq: u32, stop: &AtomicBool) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_millis(400);
        loop {
            if stop.load(Ordering::Relaxed) || SIGNAL_STOP.load(Ordering::Relaxed) {
                return Ok(());
            }
            if get_u32(&self.map, OFF_COMMITTED_SEQ) >= seq {
                return Ok(());
            }
            if !self.alive() {
                return Err("layerhost exited while waiting for a frame".into());
            }
            if Instant::now() > deadline {
                return Err("layerhost did not acknowledge a frame".into());
            }
            thread::sleep(Duration::from_micros(300));
        }
    }
}

impl Drop for SurfaceHost {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.shm_path);
    }
}

#[derive(Clone)]
struct MonitorInfo {
    name: String,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

fn list_monitors() -> Result<Vec<MonitorInfo>, String> {
    let value = pointer::hypr_json(&["monitors", "-j"])
        .ok_or_else(|| "could not read `hyprctl monitors -j`".to_string())?;
    let arr = value
        .as_array()
        .ok_or_else(|| "unexpected hyprctl monitors output".to_string())?;
    let mut monitors = Vec::new();
    for m in arr {
        if m.get("disabled").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        let name = m
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let xf = m.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let yf = m.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let scale = m
            .get("scale")
            .and_then(|v| v.as_f64())
            .filter(|s| *s > 0.0)
            .unwrap_or(1.0);
        let w = m.get("width").and_then(|v| v.as_f64()).unwrap_or(0.0) / scale;
        let h = m.get("height").and_then(|v| v.as_f64()).unwrap_or(0.0) / scale;
        if w < 2.0 || h < 2.0 {
            continue;
        }
        monitors.push(MonitorInfo {
            name,
            x: xf.round() as i32,
            y: yf.round() as i32,
            width: w.round() as u32,
            height: h.round() as u32,
        });
    }
    if monitors.is_empty() {
        return Err("no active Hyprland monitors found".into());
    }
    Ok(monitors)
}

#[allow(clippy::too_many_arguments)]
fn run_surface(
    helper: PathBuf,
    palette: Palette,
    monitor: MonitorInfo,
    index: usize,
    pointer_state: pointer::SharedSample,
    paused_state: Arc<Mutex<Vec<(i32, i32)>>>,
    stop: Arc<AtomicBool>,
    stats: Arc<Mutex<SurfaceStats>>,
) {
    let mut host =
        match SurfaceHost::spawn(&helper, index, monitor.width, monitor.height, &monitor.name) {
            Ok(h) => h,
            Err(e) => {
                log(&format!("monitor {} failed: {e}", monitor.name));
                return;
            }
        };
    log(&format!(
        "monitor {} {}: {}x{} at ({},{}), layer background",
        index, monitor.name, monitor.width, monitor.height, monitor.x, monitor.y
    ));
    let layout = EyeLayout::new(monitor.width, monitor.height, 0.94, &palette);
    let atlas = GlyphAtlas::new(&layout.font, &palette);
    let mut sim = EyeSim::new(0xE7E + index as u64 * 97);
    let period = Duration::from_secs_f64(1.0 / FPS_CEILING);
    let mut last_render = Instant::now();
    let mut last_publish: Option<Instant> = None;
    let mut pending_seq: Option<u32> = None;
    let mut seq: u32 = 0;

    loop {
        if stop.load(Ordering::Relaxed) || SIGNAL_STOP.load(Ordering::Relaxed) {
            break;
        }
        if let Some(p) = pending_seq.take() {
            if let Err(e) = host.wait_ack(p, &stop) {
                log(&format!("monitor {}: {e}", monitor.name));
                break;
            }
        }
        let paused = paused_state
            .lock()
            .map(|g| g.contains(&(monitor.x, monitor.y)))
            .unwrap_or(false);
        if let Ok(mut st) = stats.lock() {
            st.paused = paused;
        }
        if paused {
            last_publish = None;
            last_render = Instant::now();
            thread::sleep(Duration::from_millis(60));
            continue;
        }
        let Some(slot) = host.pick_slot(&stop) else {
            if stop.load(Ordering::Relaxed) || SIGNAL_STOP.load(Ordering::Relaxed) {
                break;
            }
            log(&format!(
                "monitor {}: no free shared-memory slot",
                monitor.name
            ));
            break;
        };

        let now = Instant::now();
        let dt = now.duration_since(last_render).as_secs_f32();
        last_render = now;
        let (px, py) = match pointer::read_fresh(&pointer_state, Duration::from_millis(350)) {
            Some(sample) => (sample.x - monitor.x as f32, sample.y - monitor.y as f32),
            None => (monitor.width as f32 * 0.5, monitor.height as f32 * 0.5),
        };
        sim.update(dt, px, py, true, (layout.cx, layout.cy, layout.radius));

        let t0 = Instant::now();
        let pixels = host.slot_pixels(slot);
        pixels.fill(0);
        eye::draw_eye(
            pixels,
            monitor.width as usize,
            &layout,
            &atlas,
            &palette,
            &sim,
        );
        let eye_secs = t0.elapsed().as_secs_f64();

        if let Some(lp) = last_publish {
            let allowed = lp + period;
            let now = Instant::now();
            if allowed > now {
                thread::sleep(allowed - now);
            }
        }
        seq = seq.wrapping_add(1);
        host.publish(slot, seq);
        last_publish = Some(Instant::now());
        pending_seq = Some(seq);
        if let Ok(mut st) = stats.lock() {
            st.frames += 1;
            st.eye_seconds += eye_secs;
        }
    }
}

pub fn run_wallpaper() -> Result<(), String> {
    if env::var("HYPRLAND_INSTANCE_SIGNATURE").is_err() {
        return Err("wallpaper mode must be run inside a Hyprland session (HYPRLAND_INSTANCE_SIGNATURE missing)".into());
    }
    if env::var("WAYLAND_DISPLAY").is_err() {
        return Err("wallpaper mode needs WAYLAND_DISPLAY".into());
    }
    if !pointer::has_hyprctl() {
        return Err("wallpaper mode needs hyprctl on PATH".into());
    }
    let monitors = list_monitors()?;
    let (helper, remove_helper) = ensure_helper()?;
    let palette = Palette::eye();
    let stop = Arc::new(AtomicBool::new(false));
    let pointer_state: pointer::SharedSample = Arc::new(Mutex::new(None));
    let paused_state = Arc::new(Mutex::new(Vec::new()));
    pointer::spawn_hypr_global_worker(pointer_state.clone(), stop.clone());
    pointer::spawn_pause_worker(paused_state.clone(), stop.clone());
    log("pointer tracking: Hyprland global (hyprctl cursorpos)");
    log(&format!(
        "running at hard 60 FPS ceiling (pacing {FPS_CEILING:.2})"
    ));

    unsafe {
        let handler = on_signal as *const () as libc::sighandler_t;
        libc::signal(libc::SIGTERM, handler);
        libc::signal(libc::SIGINT, handler);
    }

    let stats: Vec<Arc<Mutex<SurfaceStats>>> = (0..monitors.len())
        .map(|_| Arc::new(Mutex::new(SurfaceStats::default())))
        .collect();
    let mut handles = Vec::new();
    for (index, monitor) in monitors.into_iter().enumerate() {
        let helper = helper.clone();
        let palette = palette.clone();
        let pointer_state = pointer_state.clone();
        let paused_state = paused_state.clone();
        let stop = stop.clone();
        let stats_ref = stats[index].clone();
        let handle = thread::Builder::new()
            .name(format!("ascii-eye-surface-{index}"))
            .spawn(move || {
                run_surface(
                    helper,
                    palette,
                    monitor,
                    index,
                    pointer_state,
                    paused_state,
                    stop,
                    stats_ref,
                )
            })
            .map_err(|e| format!("spawn surface thread: {e}"))?;
        handles.push(handle);
    }

    let debug = env::var("ASCII_EYE_WALLPAPER_DEBUG")
        .map(|v| !v.is_empty() && v != "0")
        .unwrap_or(false);
    let mut stat_start = Instant::now();
    let mut prev_frames = vec![0u64; stats.len()];
    let mut prev_eye = vec![0.0f64; stats.len()];

    while !SIGNAL_STOP.load(Ordering::SeqCst) && handles.iter().any(|h| !h.is_finished()) {
        thread::sleep(Duration::from_millis(150));
        if debug && stat_start.elapsed() >= Duration::from_secs(5) {
            let elapsed = stat_start.elapsed().as_secs_f64();
            let mut parts = Vec::new();
            let mut total_draws = 0u64;
            let mut total_eye = 0.0f64;
            for (i, stat) in stats.iter().enumerate() {
                if let Ok(st) = stat.lock() {
                    let frames = st.frames - prev_frames[i];
                    let eye = st.eye_seconds - prev_eye[i];
                    total_draws += frames;
                    total_eye += eye;
                    let paused = if st.paused { " paused" } else { "" };
                    parts.push(format!("{i}:{:.2}/s{paused}", frames as f64 / elapsed));
                    prev_frames[i] = st.frames;
                    prev_eye[i] = st.eye_seconds;
                }
            }
            let denom = total_draws.max(1) as f64;
            let pointer_kind =
                if pointer::read_fresh(&pointer_state, Duration::from_millis(350)).is_some() {
                    "global"
                } else {
                    "local"
                };
            log(&format!(
                "frames={:.2}/s eye={:.2}ms zero-copy ({}) pointer={pointer_kind}",
                total_draws as f64 / elapsed,
                1000.0 * total_eye / denom,
                parts.join(", ")
            ));
            stat_start = Instant::now();
        }
    }

    stop.store(true, Ordering::SeqCst);
    SIGNAL_STOP.store(true, Ordering::SeqCst);
    for handle in handles {
        let _ = handle.join();
    }
    if remove_helper {
        let _ = fs::remove_file(&helper);
    }
    log("stopped");
    Ok(())
}
