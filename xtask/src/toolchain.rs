use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

// ─── setup ───────────────────────────────────────────────────────────────────

pub(crate) fn cmd_setup() -> Result<(), String> {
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

/// Run the flashpoint CLI binary with forwarded arguments.
///
/// Builds the CLI if needed, then executes it with the given args.
pub(crate) fn cmd_flashpoint(args: &[String]) -> Result<(), String> {
    let mut cmd = Command::new("cargo");
    cmd.args(["run", "-p", "flashpoint-cli", "--quiet", "--"]);
    for arg in args {
        cmd.arg(arg);
    }
    run(&mut cmd)
}

fn which(bin: &str) -> bool {
    Command::new("which")
        .arg(bin)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

// ─── Helpers ─────────────────────────────────────────────────────────────────

pub(crate) fn run(cmd: &mut Command) -> Result<(), String> {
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
pub(crate) fn esp_cmd(program: &str) -> Command {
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
pub(crate) fn clean_espidf_cmake(target: &str) {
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

pub(crate) fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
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
