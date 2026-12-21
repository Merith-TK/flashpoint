use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

mod rom;

// ─── CLI ─────────────────────────────────────────────────────────────────────

#[derive(Parser)]
#[command(name = "xtask", about = "Flashpoint build orchestration")]
struct Cli {
    #[command(subcommand)]
    command: Task,
}

#[derive(Subcommand)]
enum Task {
    /// Check that all required tools are installed
    Setup,

    /// Build the OS kernel and package it as flashpoint.rom (for SD card or embedding)
    BuildBoot {
        /// Target platform: esp32 | esp32-s3 | rp2040
        #[arg(long, default_value = "esp32")]
        platform: String,

        /// ROM version X.Y.Z
        #[arg(long, default_value = "0.1.0")]
        version: String,

        /// Flashpoint API version this ROM targets (default: current firmware version)
        #[arg(long)]
        built_against: Option<String>,

        /// Required hardware features e.g. psram,wifi
        #[arg(long)]
        requires: Option<String>,

        /// Payload type: native | wasm32 | luac54
        #[arg(long)]
        r#type: Option<String>,

        /// ROM ID namespace e.g. com.flashpoint.shell (max 23 chars)
        #[arg(long)]
        id: Option<String>,

        /// Output path for flashpoint.rom
        #[arg(long, default_value = "flashpoint.rom")]
        output: PathBuf,
    },

    /// Build the device firmware (Stage 1 + HAL drivers) burned to internal flash
    BuildFlash {
        /// Board target: esp32-cyd | esp32s3-xteink
        #[arg(long, default_value = "esp32-cyd")]
        board: String,

        /// Also build the kernel and embed it into the firmware image
        #[arg(long)]
        embed_boot: bool,

        /// Path to an existing flashpoint.rom to embed (skips build-boot when provided)
        #[arg(long)]
        bootrom: Option<PathBuf>,

        /// Delete the ESP-IDF CMake build cache before compiling (forces full reconfigure)
        #[arg(long)]
        clean: bool,
    },

    /// Create a merged flash binary (bootloader + partition table + app) ready for espflash/QEMU
    BuildImage {
        /// Board target: esp32-cyd | esp32s3-xteink
        #[arg(long, default_value = "esp32-cyd")]
        board: String,

        /// Output path for the merged flash image
        #[arg(long, default_value = "flash.bin")]
        output: PathBuf,
    },

    /// Build the emulator binary and create a merged flash image for QEMU
    EmuBuild {
        /// Output path for the merged flash image
        #[arg(long, default_value = "emulator/flash.bin")]
        output: PathBuf,
    },

    /// Build the emulator and launch it in qemu-esp-xtensa
    EmuRun {
        /// Extra flags to pass to QEMU
        #[arg(last = true)]
        qemu_args: Vec<String>,
    },

    /// Build the firmware image and flash it to a connected device
    Flash {
        /// Serial port e.g. /dev/ttyUSB0 (auto-detected if omitted)
        #[arg(long, default_value = "")]
        port: String,

        /// Board target: esp32-cyd | esp32s3-xteink
        #[arg(long, default_value = "esp32-cyd")]
        board: String,

        /// Also embed the kernel before flashing
        #[arg(long)]
        embed_boot: bool,

        /// Delete the ESP-IDF CMake build cache before compiling (forces full reconfigure)
        #[arg(long)]
        clean: bool,
    },

    /// Open a serial monitor to watch device output (Ctrl+] to exit)
    Monitor {
        /// Serial port e.g. /dev/ttyUSB0 (auto-detected if omitted)
        #[arg(long, default_value = "")]
        port: String,
    },

    /// Open an interactive serial console (minicom) to the device
    Console {
        /// Serial port e.g. /dev/ttyUSB0 (auto-detected if omitted)
        #[arg(long, default_value = "")]
        port: String,

        /// Baud rate (defaults to ESPFLASH_BAUD or 115200)
        #[arg(long)]
        baud: Option<u32>,
    },

    /// Capture device serial output non-interactively (no TTY required)
    ConsoleCapture {
        /// Serial port e.g. /dev/ttyUSB0 (auto-detected if omitted)
        #[arg(long, default_value = "")]
        port: String,

        /// Baud rate (defaults to ESPFLASH_BAUD or 115200)
        #[arg(long)]
        baud: Option<u32>,

        /// How long to capture, in seconds
        #[arg(long, default_value_t = 12)]
        duration: u64,

        /// Pulse EN to reset the chip before capturing (on by default; pass --no-reset to disable)
        #[arg(long, default_value_t = true)]
        reset: bool,

        /// Also append output to this log file
        #[arg(long)]
        log: Option<PathBuf>,
    },

    /// Flash the firmware to a device, then open the interactive console
    FlashMonitor {
        /// Serial port e.g. /dev/ttyUSB0 (auto-detected if omitted)
        #[arg(long, default_value = "")]
        port: String,

        /// Board target: esp32-cyd | esp32s3-xteink
        #[arg(long, default_value = "esp32-cyd")]
        board: String,

        /// Also embed the kernel before flashing
        #[arg(long)]
        embed_boot: bool,

        /// Delete the ESP-IDF CMake build cache before compiling
        #[arg(long)]
        clean: bool,

        /// Baud rate for the console (defaults to ESPFLASH_BAUD or 115200)
        #[arg(long)]
        baud: Option<u32>,
    },

    /// Wrap a raw binary with a Flashpoint ROM header → flashpoint.rom
    Pack {
        #[arg(long)]
        platform: String,
        #[arg(long)]
        version: String,
        /// Flashpoint API version this ROM targets (default: current firmware version)
        #[arg(long)]
        built_against: Option<String>,
        #[arg(long)]
        requires: Option<String>,
        /// Payload type: native | wasm32 | luac54
        #[arg(long)]
        r#type: Option<String>,
        /// ROM ID namespace e.g. com.flashpoint.shell (max 23 chars)
        #[arg(long)]
        id: Option<String>,
        #[arg(long, default_value_t = false)]
        compress: bool,
        input: PathBuf,
        output: PathBuf,
    },

    /// Parse and validate a flashpoint.rom file
    Verify { input: PathBuf },

    /// List serial ports and identify connected ESP32 devices
    Detect,

    /// Run the flashpoint CLI with forwarded arguments
    Flashpoint {
        /// Arguments forwarded to the flashpoint binary
        #[arg(last = true)]
        args: Vec<String>,
    },
}

// ─── Main ────────────────────────────────────────────────────────────────────

fn main() {
    let cli = Cli::parse();
    let result = match cli.command {
        Task::Setup => cmd_setup(),
        Task::BuildBoot {
            platform,
            version,
            built_against,
            requires,
            r#type,
            id,
            output,
        } => cmd_build_boot(
            &platform,
            &version,
            built_against.as_deref(),
            requires.as_deref(),
            r#type.as_deref(),
            id.as_deref(),
            &output,
        ),
        Task::BuildFlash {
            board,
            embed_boot,
            bootrom,
            clean,
        } => cmd_build_flash(&board, embed_boot, bootrom.as_deref(), clean),
        Task::BuildImage { board, output } => cmd_build_image(&board, &output),
        Task::EmuBuild { output } => cmd_emu_build(&output),
        Task::EmuRun { qemu_args } => cmd_emu_run(&qemu_args),
        Task::Flash {
            port,
            board,
            embed_boot,
            clean,
        } => {
            let port = resolve_port(&port).unwrap_or_else(|e| {
                eprintln!("xtask error: {e}");
                std::process::exit(1);
            });
            cmd_flash(&port, &board, embed_boot, clean)
        }
        Task::Monitor { port } => {
            let port = resolve_port(&port).unwrap_or_else(|e| {
                eprintln!("xtask error: {e}");
                std::process::exit(1);
            });
            cmd_monitor(&port)
        }
        Task::Console { port, baud } => {
            let port = resolve_port(&port).unwrap_or_else(|e| {
                eprintln!("xtask error: {e}");
                std::process::exit(1);
            });
            cmd_console(&port, baud)
        }
        Task::ConsoleCapture {
            port,
            baud,
            duration,
            reset,
            log,
        } => {
            let port = resolve_port(&port).unwrap_or_else(|e| {
                eprintln!("xtask error: {e}");
                std::process::exit(1);
            });
            cmd_console_capture(&port, baud, duration, reset, log.as_deref())
        }
        Task::FlashMonitor {
            port,
            board,
            embed_boot,
            clean,
            baud,
        } => {
            let port = resolve_port(&port).unwrap_or_else(|e| {
                eprintln!("xtask error: {e}");
                std::process::exit(1);
            });
            cmd_flash_monitor(&port, &board, embed_boot, clean, baud)
        }
        Task::Pack {
            platform,
            version,
            built_against,
            requires,
            r#type,
            id,
            compress,
            input,
            output,
        } => rom::do_pack(
            &platform,
            &version,
            built_against.as_deref(),
            requires.as_deref(),
            r#type.as_deref(),
            id.as_deref(),
            compress,
            &input,
            &output,
        ),
        Task::Verify { input } => rom::do_verify(&input),
        Task::Detect => cmd_detect(),
        Task::Flashpoint { args } => cmd_flashpoint(&args),
    };
    if let Err(e) = result {
        eprintln!("xtask error: {e}");
        std::process::exit(1);
    }
}

// ─── setup ───────────────────────────────────────────────────────────────────

fn cmd_setup() -> Result<(), String> {
    println!("==> checking Flashpoint build dependencies");
    let mut ok = true;

    let tools = [
        ("cargo", "Rust toolchain"),
        ("espflash", "cargo install espflash"),
        ("ldproxy", "cargo install ldproxy"),
        (
            "qemu-esp-xtensa",
            "https://github.com/espressif/qemu/releases",
        ),
    ];

    for (bin, hint) in &tools {
        if which(bin) {
            println!("  [✓] {bin}");
        } else {
            println!("  [✗] {bin}  →  {hint}");
            ok = false;
        }
    }

    // Check esp toolchain (rustup toolchain named "esp")
    let esp_ok = Command::new("cargo")
        .args(["+esp", "--version"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    if esp_ok {
        println!("  [✓] cargo +esp  (Xtensa Rust toolchain)");
    } else {
        println!("  [✗] cargo +esp  →  run: espup install");
        ok = false;
    }

    // Check LIBCLANG_PATH (needed for esp-idf-sys bindgen)
    if std::env::var("LIBCLANG_PATH").is_ok() || detect_libclang().is_some() {
        println!("  [✓] LIBCLANG_PATH  (esp-clang for bindgen)");
    } else {
        println!("  [✗] LIBCLANG_PATH  →  run: source scripts/export-esp.sh");
        ok = false;
    }

    if ok {
        println!("\nAll dependencies satisfied. You're ready to build.");
    } else {
        println!("\nSome dependencies are missing. See hints above.");
        return Err("missing dependencies".into());
    }
    Ok(())
}

/// List serial ports and try to identify connected ESP32 devices.
///
/// Enumerates the usual Linux/Mac device nodes (/dev/ttyUSB*, /dev/ttyACM*,
/// /dev/tty.usb*) and runs `espflash board-info` on each to report which one
/// is an ESP32. Prints the first ESP32 port as the suggested default.
fn cmd_detect() -> Result<(), String> {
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
                if stdout.contains("esp32") || stdout.contains("esp32s3") || stdout.contains("esp32c") {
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

/// Run the flashpoint CLI binary with forwarded arguments.
///
/// Builds the CLI if needed, then executes it with the given args.
fn cmd_flashpoint(args: &[String]) -> Result<(), String> {
    let mut cmd = Command::new("cargo");
    cmd.args(["run", "-p", "flashpoint-cli", "--quiet", "--"]);
    for arg in args {
        cmd.arg(arg);
    }
    run(&mut cmd)
}

/// Resolve a port argument: if empty, auto-detect the first ESP32 serial port.
/// Returns an error if no port is given and none can be detected.
fn resolve_port(port: &str) -> Result<String, String> {
    if !port.is_empty() {
        return Ok(port.to_string());
    }
    // Scan the usual device nodes for an ESP32.
    let mut ports: Vec<String> = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/dev") {
        for e in entries.flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("ttyUSB") || name.starts_with("ttyACM") || name.starts_with("tty.usb") {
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

fn which(bin: &str) -> bool {
    Command::new("which")
        .arg(bin)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

// ─── build-boot ──────────────────────────────────────────────────────────────

fn cmd_build_boot(
    platform: &str,
    version: &str,
    built_against: Option<&str>,
    requires: Option<&str>,
    payload_type: Option<&str>,
    rom_id: Option<&str>,
    output: &Path,
) -> Result<(), String> {
    let target = platform_to_target(platform)?;

    println!("==> compiling kernel for {target}");
    run(esp_cmd("cargo")
        .args(["build", "--target", target, "--release"])
        .current_dir(workspace_root().join("kernel")))?;

    let bin = workspace_root()
        .join("target")
        .join(target)
        .join("release")
        .join("kernel");

    println!("==> packaging {} → {}", bin.display(), output.display());
    rom::do_pack(
        platform,
        version,
        built_against,
        requires,
        payload_type,
        rom_id,
        false,
        &bin,
        output,
    )
}

// ─── build-flash ─────────────────────────────────────────────────────────────

fn cmd_build_flash(
    board: &str,
    embed_boot: bool,
    bootrom_path: Option<&Path>,
    clean: bool,
) -> Result<(), String> {
    let target = board_to_target(board)?;

    if clean {
        clean_espidf_cmake(target);
    }

    let mut cmd = esp_cmd("cargo");
    cmd.args([
        "build",
        "-p",
        "firmware",
        "--target",
        target,
        "--release",
        // build-std is required: the prebuilt xtensa-esp32-espidf std is
        // not shipped with the esp toolchain; it is compiled from source.
        "-Zbuild-std=std,panic_abort",
    ])
    // Virtual workspace: esp-idf-sys cannot identify the root crate from
    // cargo metadata, so package.metadata.esp-idf-sys (sdkconfig.defaults
    // path) was silently ignored and firmware built with IDF defaults
    // (3584-byte main stack, SMP, watchdogs, INFO logs) and boot-looped.
    .env("ESP_IDF_SYS_ROOT_CRATE", "firmware")
    .env("ESP_IDF_SDKCONFIG_DEFAULTS", workspace_root().join("firmware/sdkconfig.defaults"))
    .current_dir(workspace_root().join("firmware"));

    if embed_boot {
        let rom = match bootrom_path {
            Some(p) => p.to_path_buf(),
            None => {
                let out = PathBuf::from("flashpoint.rom");
                cmd_build_boot(
                    board_to_platform(board),
                    "0.1.0",
                    None,
                    None,
                    None,
                    None,
                    &out,
                )?;
                out
            }
        };
        println!(
            "==> compiling firmware (embed-boot: {}) for {target}",
            rom.display()
        );
        cmd.env("BOOTROM_BIN", rom.to_str().unwrap());
    } else {
        println!("==> compiling firmware for {target}");
    }

    run(&mut cmd)
}

// ─── build-image ─────────────────────────────────────────────────────────────

fn cmd_build_image(board: &str, output: &Path) -> Result<(), String> {
    let target = board_to_target(board)?;
    cmd_build_flash(board, false, None, false)?;

    let bin = workspace_root()
        .join("target")
        .join(target)
        .join("release")
        .join("firmware");

    println!("==> creating merged flash image → {}", output.display());
    run(Command::new("espflash").args([
        "save-image",
        "--chip",
        board_to_chip(board),
        "--merge",
        bin.to_str().unwrap(),
        output.to_str().unwrap(),
    ]))
}

// ─── emu-build ───────────────────────────────────────────────────────────────

fn cmd_emu_build(output: &Path) -> Result<(), String> {
    // Step 1: build kernel → flashpoint.rom (embedded into the firmware binary)
    let rom = workspace_root().join("flashpoint.rom");
    cmd_build_boot("esp32", "0.1.0", None, None, None, None, &rom)?;

    // Step 2: compile firmware with board-qemu feature + ROM embedded
    println!(
        "==> compiling firmware (board-qemu, FLASHPOINT_ROM_PATH={})",
        rom.display()
    );
    run(esp_cmd("cargo")
        .args([
            "build",
            "-p",
            "firmware",
            "--target",
            "xtensa-esp32-espidf",
            "--no-default-features",
            "--features",
            "board-qemu",
            "--release",
            // build-std is required: the prebuilt xtensa-esp32-espidf std is
            // not shipped with the esp toolchain; it is compiled from source.
            "-Zbuild-std=std,panic_abort",
        ])
        .current_dir(workspace_root().join("firmware"))
        .env("ESP_IDF_SYS_ROOT_CRATE", "firmware")
        .env("ESP_IDF_SDKCONFIG_DEFAULTS", workspace_root().join("firmware/sdkconfig.defaults"))
        .env("FLASHPOINT_ROM_PATH", rom.to_str().unwrap()))?;

    let bin = workspace_root().join("target/xtensa-esp32-espidf/release/firmware");

    // Step 3: merge into a single flash image for QEMU
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    println!("==> creating merged flash image → {}", output.display());
    run(Command::new("espflash").args([
        "save-image",
        "--chip",
        "esp32",
        "--merge",
        bin.to_str().unwrap(),
        output.to_str().unwrap(),
    ]))
}

// ─── emu-run ─────────────────────────────────────────────────────────────────

fn cmd_emu_run(extra: &[String]) -> Result<(), String> {
    let flash_img = PathBuf::from("emulator/flash.bin");
    cmd_emu_build(&flash_img)?;

    println!("==> launching qemu-esp-xtensa");
    let mut cmd = Command::new("qemu-esp-xtensa");
    cmd.args([
        "-nographic",
        "-machine",
        "esp32",
        "-drive",
        &format!("if=mtd,format=raw,file={}", flash_img.display()),
    ]);
    for arg in extra {
        cmd.arg(arg);
    }
    run(&mut cmd)
}

// ─── flash ───────────────────────────────────────────────────────────────────

fn cmd_monitor(port: &str) -> Result<(), String> {
    println!("==> serial monitor on {port}  (Ctrl+] to exit)");
    run(Command::new("espflash").args(["monitor", "--port", port]))
}

fn cmd_flash(port: &str, board: &str, embed_boot: bool, clean: bool) -> Result<(), String> {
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
    baud
        .or_else(|| std::env::var("ESPFLASH_BAUD").ok().and_then(|v| v.parse().ok()))
        .unwrap_or(115200)
}

/// Open an interactive serial console (minicom) to the device.
///
/// `minicom -D <port> -b <baud>` connects directly with no saved config, so it
/// works without a `.minirc` file. Requires a real TTY (for you, not the agent).
fn cmd_console(port: &str, baud: Option<u32>) -> Result<(), String> {
    let baud = console_baud(baud);
    println!("==> opening console on {port} @ {baud} baud (minicom; Ctrl+A then Q to quit)");
    run(Command::new("minicom").args(["-D", port, "-b", &baud.to_string()]))
}

/// Capture device serial output non-interactively (no TTY required).
///
/// Delegates to `scripts/console-capture.py`, a pyserial reader that can reset
/// the chip and stream output to stdout + an optional log file. This is the
/// agent/CI path: it works without an interactive terminal.
fn cmd_console_capture(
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
fn cmd_flash_monitor(
    port: &str,
    board: &str,
    embed_boot: bool,
    clean: bool,
    baud: Option<u32>,
) -> Result<(), String> {
    cmd_flash(port, board, embed_boot, clean)?;
    cmd_console(port, baud)
}

// ─── Helpers ─────────────────────────────────────────────────────────────────

fn run(cmd: &mut Command) -> Result<(), String> {
    // Apply ESP toolchain env if not already set
    if std::env::var("LIBCLANG_PATH").is_err() {
        if let Some(libclang) = detect_libclang() {
            cmd.env("LIBCLANG_PATH", &libclang);
        }
    }
    // Prepend the esp toolchain bin dir so its `rustc`/`rustdoc` are used (not a
    // system rustc that may be shadowing on PATH), then the Xtensa GCC bin dir.
    let mut path = std::env::var("PATH").unwrap_or_default();
    if let Some(esp_bin) = detect_esp_bin() {
        path = format!("{}:{path}", esp_bin.display());
    }
    if let Some(gcc_bin) = detect_gcc_bin() {
        path = format!("{}:{path}", gcc_bin.display());
    }
    cmd.env("PATH", path);

    let status: ExitStatus = cmd
        .status()
        .map_err(|e| format!("failed to run {:?}: {e}", cmd.get_program()))?;
    if !status.success() {
        return Err(format!("{:?} exited with {status}", cmd.get_program()));
    }
    Ok(())
}

/// Spawn a cargo command using the `esp` toolchain for Xtensa cross-compilation.
///
/// Resolves the esp toolchain's cargo by absolute path
/// (`~/.rustup/toolchains/esp/bin/cargo`) so the matching `rustc` is always
/// used regardless of how `cargo` is resolved on PATH. This avoids two failure
/// modes seen in the wild:
///   * `cargo +esp` fails with "no such command: +esp" when `cargo` on PATH is
///     a standalone binary instead of the rustup shim (e.g. `/usr/bin` precedes
///     `~/.cargo/bin`).
///   * `rustup run esp cargo` can still pick up a system `rustc` from PATH and
///     panic, because rustup does not fully isolate the toolchain binaries.
/// Using the absolute cargo path plus the esp bin dir on PATH (see `run`) is
/// the deterministic fix.
fn esp_cmd(program: &str) -> Command {
    if program == "cargo" {
        if let Some(esp_cargo) = detect_esp_cargo() {
            return Command::new(esp_cargo);
        }
    }
    let mut cmd = Command::new(program);
    cmd.arg("+esp");
    cmd
}

/// Absolute path to the esp toolchain's cargo, if installed via espup.
fn detect_esp_cargo() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    let cargo = PathBuf::from(home).join(".rustup/toolchains/esp/bin/cargo");
    cargo.exists().then_some(cargo)
}

/// Delete the ESP-IDF CMake build output directories for the given target so
/// that the next build fully reconfigures from `sdkconfig.defaults`.
/// Glob pattern: `target/<target>/release/build/esp-idf-sys-*/out/build`
fn clean_espidf_cmake(target: &str) {
    let build_root = workspace_root()
        .join("target")
        .join(target)
        .join("release")
        .join("build");

    let Ok(entries) = std::fs::read_dir(&build_root) else {
        return;
    };

    let mut cleaned = 0usize;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("esp-idf-sys-") {
            let dir = entry.path();
            println!("==> cleaning ESP-IDF build output: {}", dir.display());
            let _ = std::fs::remove_dir_all(&dir);
            cleaned += 1;
        }
    }

    if cleaned == 0 {
        println!("==> nothing to clean (no ESP-IDF CMake cache found)");
    }
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn platform_to_target(platform: &str) -> Result<&'static str, String> {
    match platform.to_lowercase().as_str() {
        "esp32" => Ok("xtensa-esp32-espidf"),
        "esp32-s3" | "esp32s3" => Ok("xtensa-esp32s3-espidf"),
        "rp2040" => Ok("thumbv6m-none-eabi"),
        other => Err(format!(
            "unknown platform '{other}': use esp32 | esp32-s3 | rp2040"
        )),
    }
}

fn board_to_target(board: &str) -> Result<&'static str, String> {
    match board {
        "esp32-cyd" => Ok("xtensa-esp32-espidf"),
        "esp32s3-xteink" => Ok("xtensa-esp32s3-espidf"),
        other => Err(format!(
            "unknown board '{other}': use esp32-cyd | esp32s3-xteink"
        )),
    }
}

fn board_to_platform(board: &str) -> &'static str {
    match board {
        "esp32s3-xteink" => "esp32-s3",
        _ => "esp32",
    }
}

fn board_to_chip(board: &str) -> &'static str {
    match board {
        "esp32s3-xteink" => "esp32s3",
        _ => "esp32",
    }
}

/// Detect LIBCLANG_PATH from espup's toolchain install under ~/.rustup/toolchains/esp/
fn detect_libclang() -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    let base = PathBuf::from(home).join(".rustup/toolchains/esp/xtensa-esp32-elf-clang");
    first_child_subpath(&base, "esp-clang/lib").map(|p| p.to_string_lossy().into_owned())
}

/// Detect the Xtensa GCC bin dir from espup's toolchain install.
fn detect_gcc_bin() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    let base = PathBuf::from(home).join(".rustup/toolchains/esp/xtensa-esp-elf");
    first_child_subpath(&base, "xtensa-esp-elf/bin")
}

/// Detect the esp toolchain bin dir (`~/.rustup/toolchains/esp/bin`), which
/// holds the esp `cargo`/`rustc`. Prepending it to PATH keeps the esp `rustc`
/// from being shadowed by a system rustc.
fn detect_esp_bin() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    let bin = PathBuf::from(home).join(".rustup/toolchains/esp/bin");
    bin.exists().then_some(bin)
}

fn first_child_subpath(parent: &Path, suffix: &str) -> Option<PathBuf> {
    std::fs::read_dir(parent)
        .ok()?
        .flatten()
        .map(|e| e.path().join(suffix))
        .find(|p| p.exists())
}
