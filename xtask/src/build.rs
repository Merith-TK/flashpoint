use std::path::{Path, PathBuf};
use std::process::Command;

use crate::rom;
use crate::toolchain::{clean_espidf_cmake, esp_cmd, run, workspace_root};

/// Set the ESP-IDF env esp-idf-sys needs to find the firmware crate's
/// sdkconfig.defaults.
///
/// Virtual workspace: esp-idf-sys cannot identify the root crate from
/// cargo metadata, so package.metadata.esp-idf-sys (sdkconfig.defaults
/// path) was silently ignored and firmware built with IDF defaults
/// (3584-byte main stack, SMP, watchdogs, INFO logs) and boot-looped.
fn esp_idf_env(cmd: &mut Command) -> &mut Command {
    cmd.env("ESP_IDF_SYS_ROOT_CRATE", "firmware").env(
        "ESP_IDF_SDKCONFIG_DEFAULTS",
        workspace_root().join("firmware/sdkconfig.defaults"),
    )
}

// ─── build-boot ──────────────────────────────────────────────────────────────

pub(crate) fn cmd_build_boot(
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

pub(crate) fn cmd_build_flash(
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
    esp_idf_env(cmd.args([
        "build",
        "-p",
        "firmware",
        "--target",
        target,
        "--release",
        // build-std is required: the prebuilt xtensa-esp32-espidf std is
        // not shipped with the esp toolchain; it is compiled from source.
        "-Zbuild-std=std,panic_abort",
    ]))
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

pub(crate) fn cmd_build_image(board: &str, output: &Path) -> Result<(), String> {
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

pub(crate) fn cmd_emu_build(output: &Path) -> Result<(), String> {
    // Step 1: build kernel → flashpoint.rom (embedded into the firmware binary)
    let rom = workspace_root().join("flashpoint.rom");
    cmd_build_boot("esp32", "0.1.0", None, None, None, None, &rom)?;

    // Step 2: compile firmware with board-qemu feature + ROM embedded
    println!(
        "==> compiling firmware (board-qemu, FLASHPOINT_ROM_PATH={})",
        rom.display()
    );
    run(esp_idf_env(
        esp_cmd("cargo")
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
            .current_dir(workspace_root().join("firmware")),
    )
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

pub(crate) fn cmd_emu_run(extra: &[String]) -> Result<(), String> {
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

pub(crate) fn board_to_target(board: &str) -> Result<&'static str, String> {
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
