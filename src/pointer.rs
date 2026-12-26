//! Cursor backends.  All global polling happens on background threads so the
//! render loop never blocks on X11 or a hyprctl subprocess.

use std::env;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::eye::TITLE;

pub const POINTER_ACTIVE: Duration = Duration::from_millis(34);
pub const POINTER_IDLE: Duration = Duration::from_millis(78);

pub const WAYLAND_NOTICE: &str =
    "Wayland: in-window cursor tracking only - this compositor exposes no global pointer";
pub const HYPR_MISSING_NOTICE: &str =
    "Hyprland: hyprctl not found - cursor tracking is limited to this window";
pub const X11_LOCAL_NOTICE: &str =
    "X11: global pointer unavailable - cursor tracking is limited to this window";

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub x: f32,
    pub y: f32,
    pub at: Instant,
}

pub type SharedSample = Arc<Mutex<Option<Sample>>>;

pub fn publish(shared: &SharedSample, x: f32, y: f32) {
    if let Ok(mut guard) = shared.lock() {
        *guard = Some(Sample {
            x,
            y,
            at: Instant::now(),
        });
    }
}

pub fn read_fresh(shared: &SharedSample, max_age: Duration) -> Option<Sample> {
    let sample = shared.lock().ok().and_then(|g| *g)?;
    if sample.at.elapsed() <= max_age {
        Some(sample)
    } else {
        None
    }
}

pub fn has_hyprctl() -> bool {
    Command::new("hyprctl")
        .arg("version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn hypr_json(args: &[&str]) -> Option<serde_json::Value> {
    let out = Command::new("hyprctl").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

pub fn hypr_cursorpos() -> Option<(f32, f32)> {
    let out = Command::new("hyprctl").arg("cursorpos").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut parts = text.trim().split(',');
    let x = parts.next()?.trim().parse::<f32>().ok()?;
    let y = parts.next()?.trim().parse::<f32>().ok()?;
    Some((x, y))
}

fn window_origin_from_clients(clients: &serde_json::Value) -> Option<(f32, f32)> {
    let arr = clients.as_array()?;
    let pid = std::process::id() as i64;
    let mut by_pid: Option<(f32, f32)> = None;
    let mut by_title: Option<(f32, f32)> = None;
    for c in arr {
        let cpid = c.get("pid").and_then(|v| v.as_i64());
        let title = c.get("title").and_then(|v| v.as_str()).unwrap_or("");
        let at = c.get("at").and_then(|v| v.as_array());
        let Some(at) = at else { continue };
        if at.len() < 2 {
            continue;
        }
        let pos = (
            at[0].as_f64().unwrap_or(0.0) as f32,
            at[1].as_f64().unwrap_or(0.0) as f32,
        );
        if cpid == Some(pid) && title == TITLE {
            return Some(pos);
        }
        if cpid == Some(pid) && by_pid.is_none() {
            by_pid = Some(pos);
        }
        if title == TITLE && by_title.is_none() {
            by_title = Some(pos);
        }
    }
    by_pid.or(by_title)
}

/// Hyprland cursor poller for window mode: publishes pointer coordinates
/// relative to this process's own Hyprland window.
pub fn spawn_hypr_window_worker(shared: SharedSample, stop: Arc<AtomicBool>) {
    thread::Builder::new()
        .name("ascii-eye-hypr-pointer".into())
        .spawn(move || {
            let mut last_x: Option<f32> = None;
            let mut last_y: Option<f32> = None;
            let mut active_until = Instant::now();
            let mut origin: Option<(f32, f32)> = None;
            let mut last_geom = Instant::now() - Duration::from_secs(5);
            while !stop.load(Ordering::Relaxed) {
                let t0 = Instant::now();
                if origin.is_none() || t0.duration_since(last_geom) > Duration::from_millis(500) {
                    origin =
                        hypr_json(&["clients", "-j"]).and_then(|j| window_origin_from_clients(&j));
                    last_geom = t0;
                }
                if let (Some((ox, oy)), Some((gx, gy))) = (origin, hypr_cursorpos()) {
                    let now = Instant::now();
                    let moved = match (last_x, last_y) {
                        (Some(lx), Some(ly)) => (gx - lx).abs() > 1.0 || (gy - ly).abs() > 1.0,
                        _ => true,
                    };
                    if moved {
                        active_until = now + Duration::from_millis(1200);
                    }
                    last_x = Some(gx);
                    last_y = Some(gy);
                    publish(&shared, gx - ox, gy - oy);
                }
                let interval = if Instant::now() < active_until {
                    POINTER_ACTIVE
                } else {
                    POINTER_IDLE
                };
                let elapsed = t0.elapsed();
                if let Some(rest) = interval.checked_sub(elapsed) {
                    thread::sleep(rest);
                }
            }
        })
        .ok();
}

/// Hyprland cursor poller for wallpaper mode: publishes global layout coords.
pub fn spawn_hypr_global_worker(shared: SharedSample, stop: Arc<AtomicBool>) {
    thread::Builder::new()
        .name("ascii-eye-hypr-global".into())
        .spawn(move || {
            let mut last_x: Option<f32> = None;
            let mut last_y: Option<f32> = None;
            let mut active_until = Instant::now();
            while !stop.load(Ordering::Relaxed) {
                let t0 = Instant::now();
                if let Some((gx, gy)) = hypr_cursorpos() {
                    let now = Instant::now();
                    let moved = match (last_x, last_y) {
                        (Some(lx), Some(ly)) => (gx - lx).abs() > 1.0 || (gy - ly).abs() > 1.0,
                        _ => true,
                    };
                    if moved {
                        active_until = now + Duration::from_millis(1200);
                    }
                    last_x = Some(gx);
                    last_y = Some(gy);
                    publish(&shared, gx, gy);
                }
                let interval = if Instant::now() < active_until {
                    POINTER_ACTIVE
                } else {
                    POINTER_IDLE
                };
                let elapsed = t0.elapsed();
                if let Some(rest) = interval.checked_sub(elapsed) {
                    thread::sleep(rest);
                }
            }
        })
        .ok();
}

/// Returns monitor origin (x, y) pairs whose active workspace is fullscreen.
pub fn paused_monitor_origins() -> Vec<(i32, i32)> {
    let Some(monitors) = hypr_json(&["monitors", "-j"]) else {
        return Vec::new();
    };
    let Some(workspaces) = hypr_json(&["workspaces", "-j"]) else {
        return Vec::new();
    };
    let Some(ws_arr) = workspaces.as_array() else {
        return Vec::new();
    };
    let fullscreen_ids: Vec<i64> = ws_arr
        .iter()
        .filter(|w| {
            w.get("hasfullscreen")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
        })
        .filter_map(|w| w.get("id").and_then(|v| v.as_i64()))
        .collect();
    let mut paused = Vec::new();
    if let Some(mon_arr) = monitors.as_array() {
        for m in mon_arr {
            let active_id = m
                .get("activeWorkspace")
                .and_then(|w| w.get("id"))
                .and_then(|v| v.as_i64());
            if let Some(id) = active_id {
                if fullscreen_ids.contains(&id) {
                    let x = m.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0).round() as i32;
                    let y = m.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0).round() as i32;
                    paused.push((x, y));
                }
            }
        }
    }
    paused
}

pub fn spawn_pause_worker(shared: Arc<Mutex<Vec<(i32, i32)>>>, stop: Arc<AtomicBool>) {
    thread::Builder::new()
        .name("ascii-eye-pause".into())
        .spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let paused = paused_monitor_origins();
                if let Ok(mut guard) = shared.lock() {
                    *guard = paused;
                }
                for _ in 0..8 {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }
        })
        .ok();
}

// ---------------------------------------------------------------------------
// X11 root pointer polling via x11rb (for window mode on X11 sessions)
// ---------------------------------------------------------------------------

fn spawn_x11_worker(shared: SharedSample, stop: Arc<AtomicBool>) {
    thread::Builder::new()
        .name("ascii-eye-x11-pointer".into())
        .spawn(move || {
            use x11rb::connection::Connection;
            use x11rb::protocol::xproto::ConnectionExt;
            loop {
                let Ok((conn, screen_num)) = x11rb::connect(None) else {
                    return;
                };
                let root = conn.setup().roots[screen_num].root;
                while !stop.load(Ordering::Relaxed) {
                    if let Ok(cookie) = conn.query_pointer(root) {
                        if let Ok(reply) = cookie.reply() {
                            publish(&shared, reply.root_x as f32, reply.root_y as f32);
                        }
                    }
                    thread::sleep(Duration::from_millis(8));
                }
                return;
            }
        })
        .ok();
}

pub enum WindowPointerKind {
    Hyprland,
    X11Root,
    Local,
}

pub struct WindowPointer {
    pub kind: WindowPointerKind,
    pub mode_label: &'static str,
    pub notice: Option<&'static str>,
    shared: SharedSample,
}

impl WindowPointer {
    pub fn new(sdl_driver: &str) -> Self {
        let shared: SharedSample = Arc::new(Mutex::new(None));
        let hypr_session = env::var("HYPRLAND_INSTANCE_SIGNATURE").is_ok();
        let wayland_session = env::var("WAYLAND_DISPLAY").is_ok()
            || env::var("XDG_SESSION_TYPE")
                .map(|v| v == "wayland")
                .unwrap_or(false)
            || sdl_driver.starts_with("wayland");
        if hypr_session {
            if has_hyprctl() {
                let stop = Arc::new(AtomicBool::new(false));
                spawn_hypr_window_worker(shared.clone(), stop);
                return Self {
                    kind: WindowPointerKind::Hyprland,
                    mode_label: "Hyprland global",
                    notice: None,
                    shared,
                };
            }
            return Self {
                kind: WindowPointerKind::Local,
                mode_label: "window only",
                notice: Some(HYPR_MISSING_NOTICE),
                shared,
            };
        }
        if wayland_session {
            return Self {
                kind: WindowPointerKind::Local,
                mode_label: "window only",
                notice: Some(WAYLAND_NOTICE),
                shared,
            };
        }
        let x11_hint = sdl_driver.starts_with("x11") || env::var("DISPLAY").is_ok();
        if x11_hint && x11rb::connect(None).is_ok() {
            let stop = Arc::new(AtomicBool::new(false));
            spawn_x11_worker(shared.clone(), stop);
            return Self {
                kind: WindowPointerKind::X11Root,
                mode_label: "X11 global",
                notice: None,
                shared,
            };
        }
        Self {
            kind: WindowPointerKind::Local,
            mode_label: "window only",
            notice: if x11_hint {
                Some(X11_LOCAL_NOTICE)
            } else {
                Some(WAYLAND_NOTICE)
            },
            shared,
        }
    }

    /// Return the cursor in window coordinates when a fresh global sample exists.
    pub fn cursor(&self, local: (f32, f32), window_pos: (i32, i32)) -> Option<(f32, f32)> {
        let sample = read_fresh(&self.shared, Duration::from_millis(500))?;
        match self.kind {
            WindowPointerKind::Hyprland => Some((sample.x, sample.y)),
            WindowPointerKind::X11Root => Some((
                sample.x - window_pos.0 as f32,
                sample.y - window_pos.1 as f32,
            )),
            WindowPointerKind::Local => {
                let _ = (local, window_pos);
                None
            }
        }
    }
}
