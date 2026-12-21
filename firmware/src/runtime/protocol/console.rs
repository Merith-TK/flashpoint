//! Text console commands and command dispatch.

use common::Platform;
use std::vec::Vec;

use super::editor::cmd_edit;
use super::lua::{cmd_lua_exec, cmd_lua_repl};
use super::util::{format_size_into, format_u64_into, uart_write};

// ─── Command dispatch ───────────────────────────────────────────────────────

pub(super) fn dispatch_line(platform: &dyn Platform, line: &str) {
    let parts: Vec<&str> = line.splitn(2, ' ').collect();
    let cmd = parts[0];
    let arg = parts.get(1).map(|s| s.trim()).unwrap_or("");

    match cmd {
        "" => {}
        "help" | "?" => cmd_help(platform),
        "list" | "ls" => cmd_list(platform, arg),
        "reboot" => {
            uart_write(platform, b"Rebooting...\r\n");
            platform.sleep_ms(100);
            platform.reboot();
        }
        "clear" | "cls" => {
            let _ = platform.display_clear();
            uart_write(platform, b"\x1b[2J\x1b[H"); // ANSI clear screen
        }
        "info" => cmd_info(platform),
        "mv" => cmd_mv(platform, arg),
        "cp" => cmd_cp(platform, arg),
        "lua" => {
            if arg.starts_with("exec ") || arg.starts_with("run ") {
                let file_path = arg.splitn(2, ' ').nth(1).unwrap_or("").trim();
                cmd_lua_exec(platform, file_path);
            } else {
                cmd_lua_repl(platform);
            }
        }
        "edit" => cmd_edit(platform, arg),
        "mkdir" => cmd_mkdir(platform, arg),
        "rmdir" | "rd" => cmd_rmdir(platform, arg),
        "rm" | "del" => cmd_rm(platform, arg),
        "touch" => cmd_touch(platform, arg),
        _ => {
            uart_write(platform, b"Unknown command. Type 'help'.\r\n");
        }
    }
}

fn cmd_help(platform: &dyn Platform) {
    uart_write(platform, b"Flashpoint Console\r\n");
    uart_write(platform, b"---------------------------------------\r\n");
    uart_write(platform, b"  help, ?       Show this help\r\n");
    uart_write(platform, b"  lua            Enter Lua REPL\r\n");
    uart_write(platform, b"  lua exec FILE  Execute Lua file from SD\r\n");
    uart_write(platform, b"  list [path]    List files on SD card\r\n");
    uart_write(platform, b"  mv SRC DST     Rename/move file\r\n");
    uart_write(platform, b"  cp SRC DST     Copy file/dir recursively\r\n");
    uart_write(platform, b"  mkdir DIR      Create directory\r\n");
    uart_write(platform, b"  rmdir DIR      Remove empty directory\r\n");
    uart_write(platform, b"  rm FILE        Remove file\r\n");
    uart_write(platform, b"  touch FILE     Create empty file\r\n");
    uart_write(platform, b"  edit FILE      Edit file (bare-bones editor)\r\n");
    uart_write(platform, b"  info           Show device info\r\n");
    uart_write(platform, b"  clear, cls     Clear display + terminal\r\n");
    uart_write(platform, b"  reboot         Reboot device\r\n");
    uart_write(platform, b"\r\n");
    uart_write(platform, b"In Lua REPL: type code, Enter to eval.\r\n");
    uart_write(platform, b"  :exit          Return to console\r\n");
    uart_write(platform, b"  :reset         Reset Lua state\r\n");
    uart_write(platform, b"---------------------------------------\r\n");
}

fn cmd_info(platform: &dyn Platform) {
    uart_write(platform, b"FLASHPOINT v0.1.0\r\n");

    // ── Board / platform ─────────────────────────────────────────────────────
    uart_write(platform, b"  Board: ");
    #[cfg(feature = "board-cyd")]
    uart_write(platform, b"esp32-cyd");
    #[cfg(feature = "board-qemu")]
    uart_write(platform, b"qemu-esp32");
    #[cfg(not(any(feature = "board-cyd", feature = "board-qemu")))]
    uart_write(platform, b"unknown");
    uart_write(platform, b"\r\n");

    // ── Chip ─────────────────────────────────────────────────────────────────
    uart_write(platform, b"  Chip:  ");
    let chip = platform.chip_id();
    uart_write(platform, format!("{:?}", chip).as_bytes());
    uart_write(platform, b"\r\n");

    // ── Firmware version ─────────────────────────────────────────────────────
    let (current, breaking) = platform.flashpoint_version();
    uart_write(platform, b"  FW:    ");
    {
        let mut buf = [0u8; 32];
        let s = format_size_into(&mut buf, current);
        uart_write(platform, s.as_bytes());
        uart_write(platform, b" (breaking ");
        let s = format_size_into(&mut buf, breaking);
        uart_write(platform, s.as_bytes());
        uart_write(platform, b")");
    }
    uart_write(platform, b"\r\n");

    // ── HAL features ─────────────────────────────────────────────────────────
    let features = platform.features();
    uart_write(platform, b"  Feat:  0x");
    {
        let mut buf = [0u8; 20];
        let s = format!("{:016X}", features);
        uart_write(platform, s.as_bytes());
    }
    uart_write(platform, b" [");
    let names = common::features_to_names(features);
    for (i, name) in names.iter().enumerate() {
        if i > 0 {
            uart_write(platform, b",");
        }
        uart_write(platform, name.as_bytes());
    }
    uart_write(platform, b"]\r\n");

    // ── Memory / resource limits ─────────────────────────────────────────────
    uart_write(platform, b"  WASM:  ");
    {
        let mut buf = [0u8; 20];
        let s = format_size_into(&mut buf, platform.wasm_arena_limit() as u32);
        uart_write(platform, s.as_bytes());
    }
    uart_write(platform, b"\r\n");
    uart_write(platform, b"  Lua:   ");
    {
        let mut buf = [0u8; 20];
        let s = format_size_into(&mut buf, platform.lua_heap_limit() as u32);
        uart_write(platform, s.as_bytes());
    }
    uart_write(platform, b"\r\n");

    // ── Display ──────────────────────────────────────────────────────────────
    uart_write(platform, b"  Disp:  ");
    {
        let mut buf = [0u8; 16];
        let s = format_size_into(&mut buf, platform.display_width() as u32);
        uart_write(platform, s.as_bytes());
        uart_write(platform, b"x");
        let s = format_size_into(&mut buf, platform.display_height() as u32);
        uart_write(platform, s.as_bytes());
    }
    uart_write(platform, b"\r\n");

    // ── Battery ──────────────────────────────────────────────────────────────
    uart_write(platform, b"  Batt:  ");
    {
        let mut buf = [0u8; 8];
        let s = format_size_into(&mut buf, platform.battery_percent() as u32);
        uart_write(platform, s.as_bytes());
        uart_write(platform, b"%");
    }
    uart_write(platform, b"\r\n");

    // ── SD card (raw) ────────────────────────────────────────────────────────
    let sectors = platform.sd_sector_count();
    let raw_bytes = sectors as u64 * 512;
    uart_write(platform, b"  SD:    ");
    if sectors > 0 {
        let mut buf = [0u8; 24];
        let s = format_u64_into(&mut buf, raw_bytes);
        uart_write(platform, s.as_bytes());
        uart_write(platform, b" (");
        let s = format_size_into(&mut buf, sectors);
        uart_write(platform, s.as_bytes());
        uart_write(platform, b" sectors)");
    } else {
        uart_write(platform, b"none");
    }
    uart_write(platform, b"\r\n");

    // ── Filesystem ───────────────────────────────────────────────────────────
    uart_write(platform, b"  FS:    ");
    match crate::fs::mount(platform) {
        Ok(mut fs) => {
            match fs.fs_info() {
                Some(info) => {
                    uart_write(platform, info.fs_type.as_bytes());
                    uart_write(platform, b"  total=");
                    {
                        let mut buf = [0u8; 24];
                        let s = format_u64_into(&mut buf, info.total_bytes);
                        uart_write(platform, s.as_bytes());
                    }
                    if info.free_bytes > 0 {
                        uart_write(platform, b"  free=");
                        {
                            let mut buf = [0u8; 24];
                            let s = format_u64_into(&mut buf, info.free_bytes);
                            uart_write(platform, s.as_bytes());
                        }
                    }
                }
                None => {
                    uart_write(platform, b"unknown");
                }
            }
        }
        Err(_) => {
            uart_write(platform, b"no card");
        }
    }
    uart_write(platform, b"\r\n");
}

fn cmd_list(platform: &dyn Platform, path: &str) {
    let path = if path.is_empty() { "/" } else { path };

    match crate::fs::mount(platform) {
        Ok(mut fs) => {
            uart_write(platform, b"Listing: ");
            uart_write(platform, path.as_bytes());
            uart_write(platform, b"\r\n");

            match fs.list_dir(path, &mut |de| {
                let name = core::str::from_utf8(&de.name[..de.name_len]).unwrap_or("?");
                if de.is_dir {
                    uart_write(platform, b"  [dir]  ");
                } else {
                    uart_write(platform, b"  [file] ");
                }
                uart_write(platform, name.as_bytes());
                if !de.is_dir {
                    uart_write(platform, b"  (");
                    let mut buf = [0u8; 16];
                    let s = format_u64_into(&mut buf, de.size);
                    uart_write(platform, s.as_bytes());
                    uart_write(platform, b")");
                }
                uart_write(platform, b"\r\n");
            }) {
                Ok(_) => {}
                Err(e) => {
                    uart_write(platform, b"Error listing: ");
                    let msg = format!("{:?}", e);
                    uart_write(platform, msg.as_bytes());
                    uart_write(platform, b"\r\n");
                }
            }
        }
        Err(e) => {
            uart_write(platform, b"No SD card: ");
            let msg = format!("{:?}", e);
            uart_write(platform, msg.as_bytes());
            uart_write(platform, b"\r\n");
        }
    }
}

fn cmd_mv(platform: &dyn Platform, args: &str) {
    let parts: Vec<&str> = args.splitn(2, ' ').collect();
    if parts.len() < 2 {
        uart_write(platform, b"Usage: mv <src> <dst>\r\n");
        return;
    }
    let old = parts[0].trim();
    let new = parts[1].trim();

    match crate::fs::mount(platform) {
        Ok(mut fs) => match fs.rename(old, new) {
            Ok(()) => {
                uart_write(platform, b"Renamed: ");
                uart_write(platform, old.as_bytes());
                uart_write(platform, b" -> ");
                uart_write(platform, new.as_bytes());
                uart_write(platform, b"\r\n");
            }
            Err(e) => {
                uart_write(platform, b"Error: ");
                let msg = format!("{:?}", e);
                uart_write(platform, msg.as_bytes());
                uart_write(platform, b"\r\n");
            }
        },
        Err(e) => {
            uart_write(platform, b"No SD card: ");
            let msg = format!("{:?}", e);
            uart_write(platform, msg.as_bytes());
            uart_write(platform, b"\r\n");
        }
    }
}

fn cmd_cp(platform: &dyn Platform, args: &str) {
    let parts: Vec<&str> = args.splitn(2, ' ').collect();
    if parts.len() < 2 {
        uart_write(platform, b"Usage: cp <src> <dst>\r\n");
        return;
    }
    let src = parts[0].trim();
    let dst = parts[1].trim();

    match crate::fs::mount(platform) {
        Ok(mut fs) => match fs.copy_recursive(src, dst) {
            Ok(()) => {
                uart_write(platform, b"Copied: ");
                uart_write(platform, src.as_bytes());
                uart_write(platform, b" -> ");
                uart_write(platform, dst.as_bytes());
                uart_write(platform, b"\r\n");
            }
            Err(e) => {
                uart_write(platform, b"Error: ");
                let msg = format!("{:?}", e);
                uart_write(platform, msg.as_bytes());
                uart_write(platform, b"\r\n");
            }
        },
        Err(e) => {
            uart_write(platform, b"No SD card: ");
            let msg = format!("{:?}", e);
            uart_write(platform, msg.as_bytes());
            uart_write(platform, b"\r\n");
        }
    }
}

fn cmd_mkdir(platform: &dyn Platform, args: &str) {
    let dir = args.trim();
    if dir.is_empty() {
        uart_write(platform, b"Usage: mkdir <directory>\r\n");
        return;
    }
    match crate::fs::mount(platform) {
        Ok(mut fs) => match fs.mkdir(dir) {
            Ok(()) => {
                uart_write(platform, b"Created: ");
                uart_write(platform, dir.as_bytes());
                uart_write(platform, b"\r\n");
            }
            Err(e) => {
                uart_write(platform, b"Error: ");
                let msg = format!("{:?}", e);
                uart_write(platform, msg.as_bytes());
                uart_write(platform, b"\r\n");
            }
        },
        Err(e) => {
            uart_write(platform, b"No SD card: ");
            let msg = format!("{:?}", e);
            uart_write(platform, msg.as_bytes());
            uart_write(platform, b"\r\n");
        }
    }
}

fn cmd_rmdir(platform: &dyn Platform, args: &str) {
    let dir = args.trim();
    if dir.is_empty() {
        uart_write(platform, b"Usage: rmdir <directory>\r\n");
        return;
    }
    match crate::fs::mount(platform) {
        Ok(mut fs) => match fs.remove_file(dir) {
            Ok(()) => {
                uart_write(platform, b"Removed: ");
                uart_write(platform, dir.as_bytes());
                uart_write(platform, b"\r\n");
            }
            Err(e) => {
                uart_write(platform, b"Error: ");
                let msg = format!("{:?}", e);
                uart_write(platform, msg.as_bytes());
                uart_write(platform, b"\r\n");
            }
        },
        Err(e) => {
            uart_write(platform, b"No SD card: ");
            let msg = format!("{:?}", e);
            uart_write(platform, msg.as_bytes());
            uart_write(platform, b"\r\n");
        }
    }
}

fn cmd_rm(platform: &dyn Platform, args: &str) {
    let file = args.trim();
    if file.is_empty() {
        uart_write(platform, b"Usage: rm <file>\r\n");
        return;
    }
    match crate::fs::mount(platform) {
        Ok(mut fs) => match fs.remove_file(file) {
            Ok(()) => {
                uart_write(platform, b"Removed: ");
                uart_write(platform, file.as_bytes());
                uart_write(platform, b"\r\n");
            }
            Err(e) => {
                uart_write(platform, b"Error: ");
                let msg = format!("{:?}", e);
                uart_write(platform, msg.as_bytes());
                uart_write(platform, b"\r\n");
            }
        },
        Err(e) => {
            uart_write(platform, b"No SD card: ");
            let msg = format!("{:?}", e);
            uart_write(platform, msg.as_bytes());
            uart_write(platform, b"\r\n");
        }
    }
}

fn cmd_touch(platform: &dyn Platform, args: &str) {
    let file = args.trim();
    if file.is_empty() {
        uart_write(platform, b"Usage: touch <file>\r\n");
        return;
    }
    match crate::fs::mount(platform) {
        Ok(mut fs) => match fs.write_file(file, &[]) {
            Ok(()) => {
                uart_write(platform, b"Created: ");
                uart_write(platform, file.as_bytes());
                uart_write(platform, b"\r\n");
            }
            Err(e) => {
                uart_write(platform, b"Error: ");
                let msg = format!("{:?}", e);
                uart_write(platform, msg.as_bytes());
                uart_write(platform, b"\r\n");
            }
        },
        Err(e) => {
            uart_write(platform, b"No SD card: ");
            let msg = format!("{:?}", e);
            uart_write(platform, msg.as_bytes());
            uart_write(platform, b"\r\n");
        }
    }
}
