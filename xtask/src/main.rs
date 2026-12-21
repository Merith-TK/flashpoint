use clap::{Parser, Subcommand};
use std::path::PathBuf;

mod build;
mod device;
mod rom;
mod toolchain;

use build::{cmd_build_boot, cmd_build_flash, cmd_build_image, cmd_emu_build, cmd_emu_run};
use device::{
    cmd_console, cmd_console_capture, cmd_detect, cmd_flash, cmd_flash_monitor, cmd_monitor,
    resolve_port,
};
use toolchain::{cmd_flashpoint, cmd_setup};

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
