use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn run(cmd: &mut Command) -> Result<String, String> {
    let out = cmd.output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn compile_layerhost(out_dir: &Path) -> Result<(), String> {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").map_err(|e| e.to_string())?);
    let target = out_dir.join("layerhost");
    let scanner = env::var("WAYLAND_SCANNER").unwrap_or_else(|_| "wayland-scanner".to_string());
    let gcc = env::var("CC").unwrap_or_else(|_| "gcc".to_string());
    let protocols = env::var("WAYLAND_PROTOCOLS_DIR")
        .unwrap_or_else(|_| "/usr/share/wayland-protocols".to_string());
    let xdg_xml = Path::new(&protocols).join("stable/xdg-shell/xdg-shell.xml");
    let wlr_xml = manifest.join("wlr-layer-shell-unstable-v1.xml");
    let xdg_header = out_dir.join("xdg-shell-client-protocol.h");
    let xdg_code = out_dir.join("xdg-shell-protocol.c");
    let wlr_header = out_dir.join("wlr-layer-shell-unstable-v1-client-protocol.h");
    let wlr_code = out_dir.join("wlr-layer-shell-unstable-v1-protocol.c");

    run(Command::new(&scanner)
        .args(["client-header"])
        .arg(&wlr_xml)
        .arg(&wlr_header))
    .map_err(|e| format!("wlr header: {e}"))?;
    run(Command::new(&scanner)
        .args(["private-code"])
        .arg(&wlr_xml)
        .arg(&wlr_code))
    .map_err(|e| format!("wlr code: {e}"))?;
    run(Command::new(&scanner)
        .args(["client-header"])
        .arg(&xdg_xml)
        .arg(&xdg_header))
    .map_err(|e| format!("xdg header: {e}"))?;
    run(Command::new(&scanner)
        .args(["private-code"])
        .arg(&xdg_xml)
        .arg(&xdg_code))
    .map_err(|e| format!("xdg code: {e}"))?;

    let flags = run(Command::new("pkg-config").args(["--cflags", "--libs", "wayland-client"]))
        .map_err(|e| format!("pkg-config wayland-client: {e}"))?;
    let mut cmd = Command::new(&gcc);
    cmd.arg("-O2")
        .arg("-I")
        .arg(out_dir)
        .arg("-o")
        .arg(&target)
        .arg(manifest.join("layerhost.c"))
        .arg(&wlr_code)
        .arg(&xdg_code);
    for flag in flags.split_whitespace() {
        cmd.arg(flag);
    }
    run(&mut cmd).map_err(|e| format!("gcc: {e}"))?;
    Ok(())
}

fn main() {
    println!("cargo:rerun-if-changed=layerhost.c");
    println!("cargo:rerun-if-changed=wlr-layer-shell-unstable-v1.xml");
    println!("cargo:rerun-if-changed=build.rs");
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let output = out_dir.join("layerhost");
    match compile_layerhost(&out_dir) {
        Ok(()) => {}
        Err(reason) => {
            println!(
                "cargo:warning=layerhost helper was not embedded ({reason}); \
                 window mode still works, --wallpaper will require the separate ./layerhost binary"
            );
            // Keep include_bytes! happy; wallpaper mode checks that the blob is non-empty.
            let _ = fs::write(&output, []);
        }
    }
}
