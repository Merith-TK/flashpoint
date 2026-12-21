use std::path::Path;
use std::process::Command;

use crate::build::{board_to_target, cmd_build_flash};
use crate::toolchain::{run, workspace_root};

/// List serial ports and try to identify connected ESP32 devices.
///
/// Enumerates the usual Linux/Mac device nodes (/dev/ttyUSB*, /dev/ttyACM*,
/// /dev/tty.usb*) and runs `espflash board-info` on each to report which one
/// is an ESP32. Prints the first ESP32 port as the suggested default.
pub(crate) fn cmd_detect() -> Result<(), String> {
    println!("==> scanning serial ports for an ESP32...");

    let mut ports: Vec<String> = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/dev") {
        for e in entries.flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("ttyUSB")
                || name.starts_with("ttyACM")
                || name.starts_with("tty.usb")
            {
                ports.push(format!("/dev/{name}"));
            }
        }
    }
    ports.sort();
    ports.dedup();

    if ports.is_empty() {
        println!("  No serial ports found (/dev/ttyUSB*, /dev/ttyACM*).");
        println!("  Is the device plugged in? Check `lsusb` for a CH340/CP210x bridge.");
        return Ok(());
    }

    println!("  Found {} port(s):", ports.len());
    let mut esp_port: Option<String> = None;
    for p in &ports {
        print!("    {p} ... ");
        // espflash board-info connects and reports the chip; ignore its own
        // version banner on stderr.
        let out = Command::new("espflash")
            .args(["board-info", "--port", p])
            .output();
        match out {
            Ok(o) if o.status.success() => {
                let stdout = String::from_utf8_lossy(&o.stdout);
                if stdout.contains("esp32")
                    || stdout.contains("esp32s3")
                    || stdout.contains("esp32c")
                {
                    println!("ESP32 ✓");
                    if esp_port.is_none() {
                        esp_port = Some(p.clone());
                    }
                } else {
                    println!("not an ESP32");
                }
            }
            _ => println!("(no response / not a serial device)"),
        }
    }

    match esp_port {
        Some(p) => {
            println!("\n==> Use: cargo xtask flash --port {p} --board esp32-cyd");
            println!("==> Or:  cargo xtask console --port {p}");
        }
        None => {
            println!("\nNo ESP32 detected on any port. If the device is connected,");
            println!("check drivers/udev (scripts/99-flashpoint.rules) and `lsusb`.");
        }
    }
    Ok(())
}

/// Resolve a port argument: if empty, auto-detect the first ESP32 serial port.
/// Returns an error if no port is given and none can be detected.
pub(crate) fn resolve_port(port: &str) -> Result<String, String> {
    if !port.is_empty() {
        return Ok(port.to_string());
    }
    // Scan the usual device nodes for an ESP32.
    let mut ports: Vec<String> = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/dev") {
        for e in entries.flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("ttyUSB")
                || name.starts_with("ttyACM")
                || name.starts_with("tty.usb")
            {
                ports.push(format!("/dev/{name}"));
            }
        }
    }
    ports.sort();
    for p in &ports {
        let out = Command::new("espflash")
            .args(["board-info", "--port", p])
            .output();
        if let Ok(o) = out {
            if o.status.success() {
                let s = String::from_utf8_lossy(&o.stdout);
                if s.contains("esp32") {
                    println!("==> auto-detected ESP32 on {p}");
                    return Ok(p.clone());
                }
            }
        }
    }
    Err("no --port given and no ESP32 auto-detected. Connect the device or pass --port.".into())
}

// ─── flash ───────────────────────────────────────────────────────────────────

pub(crate) fn cmd_monitor(port: &str) -> Result<(), String> {
    println!("==> serial monitor on {port}  (Ctrl+] to exit)");
    run(Command::new("espflash").args(["monitor", "--port", port]))
}

pub(crate) fn cmd_flash(
    port: &str,
    board: &str,
    embed_boot: bool,
    clean: bool,
) -> Result<(), String> {
    let target = board_to_target(board)?;
    cmd_build_flash(board, embed_boot, None, clean)?;

    let bin = workspace_root()
        .join("target")
        .join(target)
        .join("release")
        .join("firmware");

    println!("==> flashing {} to {port}", bin.display());
    run(Command::new("espflash").args(["flash", "--port", port, bin.to_str().unwrap()]))
}

// ─── console ───────────────────────────────────────────────────────────────────

/// Resolve the console baud rate: explicit arg > ESPFLASH_BAUD env > 115200.
fn console_baud(baud: Option<u32>) -> u32 {
    baud.or_else(|| {
        std::env::var("ESPFLASH_BAUD")
            .ok()
            .and_then(|v| v.parse().ok())
    })
    .unwrap_or(115200)
}

/// Open an interactive serial console (minicom) to the device.
///
/// `minicom -D <port> -b <baud>` connects directly with no saved config, so it
/// works without a `.minirc` file. Requires a real TTY (for you, not the agent).
pub(crate) fn cmd_console(port: &str, baud: Option<u32>) -> Result<(), String> {
    let baud = console_baud(baud);
    println!("==> opening console on {port} @ {baud} baud (minicom; Ctrl+A then Q to quit)");
    run(Command::new("minicom").args(["-D", port, "-b", &baud.to_string()]))
}

/// Capture device serial output non-interactively (no TTY required).
///
/// Delegates to `scripts/console-capture.py`, a pyserial reader that can reset
/// the chip and stream output to stdout + an optional log file. This is the
/// agent/CI path: it works without an interactive terminal.
pub(crate) fn cmd_console_capture(
    port: &str,
    baud: Option<u32>,
    duration: u64,
    reset: bool,
    log: Option<&Path>,
) -> Result<(), String> {
    let baud = console_baud(baud);
    let script = workspace_root().join("scripts/console-capture.py");
    if !script.exists() {
        return Err(format!(
            "missing {} — run `cargo xtask setup` or restore scripts/console-capture.py",
            script.display()
        ));
    }
    println!("==> capturing {port} @ {baud} baud for {duration}s (reset={reset})");
    let mut cmd = Command::new("python3");
    cmd.arg(&script)
        .arg("--port")
        .arg(port)
        .arg("--baud")
        .arg(baud.to_string())
        .arg("--duration")
        .arg(duration.to_string())
        .arg("--reset")
        .arg(if reset { "1" } else { "0" });
    if let Some(log) = log {
        cmd.arg("--log").arg(log);
    }
    run(&mut cmd)
}

/// Flash the firmware, then open the interactive console.
pub(crate) fn cmd_flash_monitor(
    port: &str,
    board: &str,
    embed_boot: bool,
    clean: bool,
    baud: Option<u32>,
) -> Result<(), String> {
    cmd_flash(port, board, embed_boot, clean)?;
    cmd_console(port, baud)
}
