/// Flashpoint UART console handler — device side.
///
/// Runs as the primary interface when the device boots into recovery/protocol
/// mode.  Reads text commands from UART, dispatches to handlers.  `lua`
/// enters a raw Lua REPL that takes over the UART until `:exit`.
///
/// The binary packet protocol (used by `flashpoint list/push/pull`) is still
/// available — the handler auto-detects sync bytes (`0xAA 0x55`) and
/// switches to packet mode transparently.

use common::Platform;
use std::string::String;
use std::vec::Vec;

pub mod framing;

// ─── Lua state ──────────────────────────────────────────────────────────────

/// Module-level Lua state.  Safe because the handler is single-threaded.
static mut LUA_STATE: Option<*mut crate::runtime::lua_ffi::LuaState> = None;

// ─── Public entry point ─────────────────────────────────────────────────────

/// Enter the UART console loop.  Never returns.
pub fn handler_loop(platform: &dyn Platform) -> ! {
    // Blank the screen to black on entry
    let _ = platform.display_clear();

    // Send a banner so the host knows we're here
    uart_write(platform, b"\r\n");
    uart_write(platform, b"FLASHPOINT v0.1.0\r\n");
    uart_write(platform, b"Type 'help' for commands.\r\n\r\n");

    let mut line_buf = [0u8; 256];
    let mut line_pos: usize;

    loop {
        // Print prompt
        uart_write(platform, b"> ");

        // Read a line
        line_pos = 0;
        loop {
            let byte = match platform.uart_poll_byte() {
                Some(b) => b,
                None => {
                    platform.sleep_ms(1);
                    continue;
                }
            };

            // Auto-detect binary packet protocol (sync bytes)
            if line_pos == 0 && byte == 0xAA {
                // Might be a protocol packet — peek for 0x55
                let second = wait_for_byte(platform, 100);
                if second == Some(0x55) {
                    // It's a packet — switch to packet mode
                    handle_packet_mode(platform, byte);
                    // After packet is processed, back to console
                    break;
                }
                // Not a packet — treat 0xAA as normal input
                if let Some(b) = second {
                    push_byte(b, &mut line_pos, &mut line_buf, platform);
                }
                continue;
            }

            match byte {
                b'\r' | b'\n' => {
                    uart_write(platform, b"\r\n");
                    break;
                }
                0x7F | 0x08 => {
                    // Backspace / DEL
                    if line_pos > 0 {
                        line_pos -= 1;
                        uart_write(platform, b"\x08 \x08");
                    }
                }
                b'\x03' => {
                    // Ctrl+C — cancel line
                    uart_write(platform, b"^C\r\n");
                    line_pos = 0;
                    break;
                }
                b'\x04' => {
                    // Ctrl+D — empty input, ignore
                }
                b' '..=b'~' => {
                    push_byte(byte, &mut line_pos, &mut line_buf, platform);
                }
                _ => {
                    // Ignore other bytes (Ctrl+Q, etc.)
                }
            }
        }

        // Parse and execute
        if line_pos > 0 {
            let line = core::str::from_utf8(&line_buf[..line_pos])
                .unwrap_or("")
                .trim()
                .to_owned();
            dispatch_line(platform, &line);
        }
    }
}

// ─── Command dispatch ───────────────────────────────────────────────────────

fn dispatch_line(platform: &dyn Platform, line: &str) {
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

fn cmd_lua_exec(platform: &dyn Platform, path: &str) {
    let path = path.trim();
    if path.is_empty() {
        uart_write(platform, b"Usage: lua exec <file>\r\n");
        return;
    }

    // Read file from SD
    let code = match crate::fs::mount(platform) {
        Ok(mut fs) => {
            let mut file = match fs.open(path) {
                Ok(f) => f,
                Err(e) => {
                    uart_write(platform, b"Error opening file: ");
                    let msg = format!("{:?}", e);
                    uart_write(platform, msg.as_bytes());
                    uart_write(platform, b"\r\n");
                    return;
                }
            };
            let size = file.size();
            if size > 256 * 1024 {
                uart_write(platform, b"Error: file too large (max 256KB)\r\n");
                return;
            }
            let mut buf = std::vec::Vec::with_capacity(size as usize);
            let mut tmp = [0u8; 4096];
            loop {
                match file.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(n) => buf.extend_from_slice(&tmp[..n]),
                    Err(_) => break,
                }
            }
            buf
        }
        Err(e) => {
            uart_write(platform, b"No SD card: ");
            let msg = format!("{:?}", e);
            uart_write(platform, msg.as_bytes());
            uart_write(platform, b"\r\n");
            return;
        }
    };

    // Create Lua state and execute
    unsafe {
        let l = crate::runtime::lua_ffi::luaL_newstate();
        if l.is_null() {
            uart_write(platform, b"Error: luaL_newstate failed\r\n");
            return;
        }
        crate::runtime::lua_ffi::luaL_openlibs(l);

        // Register host APIs
        crate::runtime::lua::set_platform(platform);
        crate::runtime::lua_ffi::lua_pushcfunction(l, crate::runtime::lua::fp_event);
        crate::runtime::lua_ffi::lua_setglobal(l, b"event\0".as_ptr() as *const core::ffi::c_char);
        crate::runtime::lua_ffi::lua_pushcfunction(l, crate::runtime::lua::fp_sleep);
        crate::runtime::lua_ffi::lua_setglobal(l, b"sleep\0".as_ptr() as *const core::ffi::c_char);
        crate::runtime::lua::register_screen_table(l);
        crate::runtime::lua::register_color_table(l);
        crate::runtime::lua::register_fs_table(l);
        crate::runtime::lua::register_hw_table(l);
        crate::runtime::lua_ffi::lua_pushcfunction(l, crate::runtime::lua::fp_dofile);
        crate::runtime::lua_ffi::lua_setglobal(l, b"dofile\0".as_ptr() as *const core::ffi::c_char);
        crate::runtime::lua_ffi::lua_pushcfunction(l, crate::runtime::lua::fp_loadfile);
        crate::runtime::lua_ffi::lua_setglobal(l, b"loadfile\0".as_ptr() as *const core::ffi::c_char);

        // Load and execute
        let load_result = crate::runtime::lua_ffi::luaL_loadbuffer(
            l,
            code.as_ptr() as *const u8,
            code.len(),
            b"flashpoint.exec\0".as_ptr() as *const u8,
        );
        if load_result != 0 {
            let msg = pop_lua_string(l);
            uart_write(platform, b"Compile error: ");
            uart_write(platform, msg.as_bytes());
            uart_write(platform, b"\r\n");
            crate::runtime::lua_ffi::lua_close(l);
            return;
        }

        let exec_result = crate::runtime::lua_ffi::lua_pcall(l, 0, -1, 0);
        if exec_result != 0 {
            let msg = pop_lua_string(l);
            uart_write(platform, b"Runtime error: ");
            uart_write(platform, msg.as_bytes());
            uart_write(platform, b"\r\n");
            crate::runtime::lua_ffi::lua_close(l);
            return;
        }

        // Print result if any
        let top = crate::runtime::lua_ffi::lua_gettop(l);
        if top > 0 {
            let result = pop_lua_string(l);
            uart_write(platform, b"=> ");
            uart_write(platform, result.as_bytes());
            uart_write(platform, b"\r\n");
        }

        crate::runtime::lua_ffi::lua_close(l);
    }
}

// ─── Bare-bones text editor ─────────────────────────────────────────────────

/// Escape sequence state machine for the editor.
enum EscState {
    Idle,
    GotEsc,       // saw 0x1B
    GotBracket,   // saw ESC [
    GotO,         // saw ESC O
}

/// Editor state — all on the stack/heap, no globals needed.
struct EditorState {
    lines: std::vec::Vec<std::string::String>,
    cursor_row: usize,
    cursor_col: usize,
    scroll_y: usize,
    modified: bool,
    filename: std::string::String,
    screen_rows: usize, // rows available for content (total - 2 for status/hint)
}

impl EditorState {
    fn new(filename: &str, content: &str) -> Self {
        let lines: std::vec::Vec<std::string::String> = if content.is_empty() {
            std::vec::Vec::from([std::string::String::new()])
        } else {
            content.lines().map(std::string::String::from).collect()
        };
        // Default to 22 rows (24 - 1 status bar - 1 hint bar)
        Self {
            lines,
            cursor_row: 0,
            cursor_col: 0,
            scroll_y: 0,
            modified: false,
            filename: std::string::String::from(filename),
            screen_rows: 22,
        }
    }

    fn total_lines(&self) -> usize {
        self.lines.len()
    }

    fn current_line(&self) -> &str {
        &self.lines[self.cursor_row]
    }

    fn move_cursor(&mut self, dx: i32, dy: i32) {
        let new_row = (self.cursor_row as i32 + dy).max(0) as usize;
        self.cursor_row = new_row.min(self.lines.len().saturating_sub(1));
        let line_len = self.current_line().len();
        let new_col = (self.cursor_col as i32 + dx).max(0) as usize;
        self.cursor_col = new_col.min(line_len);
    }

    fn insert_char(&mut self, ch: char) {
        let line = &mut self.lines[self.cursor_row];
        line.insert(self.cursor_col, ch);
        self.cursor_col += 1;
        self.modified = true;
    }

    fn delete_char_before(&mut self) {
        if self.cursor_col > 0 {
            let line = &mut self.lines[self.cursor_row];
            line.remove(self.cursor_col - 1);
            self.cursor_col -= 1;
            self.modified = true;
        } else if self.cursor_row > 0 {
            // Join with previous line
            let current = self.lines.remove(self.cursor_row);
            self.cursor_row -= 1;
            self.cursor_col = self.lines[self.cursor_row].len();
            self.lines[self.cursor_row].push_str(&current);
            self.modified = true;
        }
    }

    fn insert_newline(&mut self) {
        let line = &mut self.lines[self.cursor_row];
        let rest = line[self.cursor_col..].to_owned();
        line.truncate(self.cursor_col);
        self.cursor_row += 1;
        self.cursor_col = 0;
        self.lines.insert(self.cursor_row, rest);
        self.modified = true;
    }

    fn scroll_into_view(&mut self) {
        if self.cursor_row < self.scroll_y {
            self.scroll_y = self.cursor_row;
        }
        if self.cursor_row >= self.scroll_y + self.screen_rows {
            self.scroll_y = self.cursor_row - self.screen_rows + 1;
        }
    }

    fn draw(&self, platform: &dyn Platform) {
        // Clear screen and move to top
        uart_write(platform, b"\x1b[2J\x1b[H");

        // Status bar (row 1, inverse video)
        uart_write(platform, b"\x1b[1;1H\x1b[7m ");
        uart_write(platform, self.filename.as_bytes());
        if self.modified {
            uart_write(platform, b" [+]");
        }
        uart_write(platform, b"  ");
        // Row:Col / Total
        let mut buf = [0u8; 40];
        let pos = write_status(&mut buf, self.cursor_row + 1, self.cursor_col + 1, self.total_lines());
        uart_write(platform, &buf[..pos]);
        // Pad to end of line
        uart_write(platform, b"\x1b[0m\x1b[2K");

        // Content rows
        for i in 0..self.screen_rows {
            let line_idx = self.scroll_y + i;
            // Position cursor
            uart_write(platform, b"\x1b[");
            let row_str = format!("{}", i + 2); // +2 because row 1 is status bar
            uart_write(platform, row_str.as_bytes());
            uart_write(platform, b";1H\x1b[2K");
            if line_idx < self.lines.len() {
                uart_write(platform, self.lines[line_idx].as_bytes());
            }
        }

        // Hint bar at bottom
        let hint_row = self.screen_rows + 2;
        uart_write(platform, b"\x1b[");
        let hint_str = format!("{}", hint_row);
        uart_write(platform, hint_str.as_bytes());
        uart_write(platform, b";1H\x1b[2K\x1b[7m ^S save  ^X exit \x1b[0m");

        // Position actual cursor
        let vis_row = self.cursor_row - self.scroll_y + 2; // +2: status bar is row 1
        let vis_col = self.cursor_col + 1;
        uart_write(platform, b"\x1b[");
        let r = format!("{}", vis_row);
        let c = format!("{}", vis_col);
        uart_write(platform, r.as_bytes());
        uart_write(platform, b";");
        uart_write(platform, c.as_bytes());
        uart_write(platform, b"H");
    }
}

/// Write "row:col / total" into buf, return bytes written.
fn write_status(buf: &mut [u8], row: usize, col: usize, total: usize) -> usize {
    let mut pos = 0;
    let r = format_u64_into(buf, row as u64);
    let rlen = r.len();
    pos += rlen;
    buf[pos] = b':';
    pos += 1;
    let c = format_u64_into(&mut buf[pos..], col as u64);
    pos += c.len();
    buf[pos] = b' ';
    pos += 1;
    buf[pos] = b'/';
    pos += 1;
    buf[pos] = b' ';
    pos += 1;
    let t = format_u64_into(&mut buf[pos..], total as u64);
    pos += t.len();
    pos
}

fn cmd_edit(platform: &dyn Platform, args: &str) {
    let filename = args.trim();
    if filename.is_empty() {
        uart_write(platform, b"Usage: edit <file>\r\n");
        return;
    }

    // Read file content
    let content = match crate::fs::mount(platform) {
        Ok(mut fs) => {
            match fs.open(filename) {
                Ok(mut file) => {
                    let size = file.size();
                    if size > 256 * 1024 {
                        uart_write(platform, b"Error: file too large (max 256KB)\r\n");
                        return;
                    }
                    let mut buf = std::vec::Vec::with_capacity(size as usize);
                    let mut tmp = [0u8; 4096];
                    loop {
                        match file.read(&mut tmp) {
                            Ok(0) => break,
                            Ok(n) => buf.extend_from_slice(&tmp[..n]),
                            Err(_) => break,
                        }
                    }
                    std::string::String::from_utf8(buf).unwrap_or_else(|_| std::string::String::from("(binary file)"))
                }
                Err(_) => std::string::String::new(), // New file
            }
        }
        Err(e) => {
            uart_write(platform, b"No SD card: ");
            let msg = format!("{:?}", e);
            uart_write(platform, msg.as_bytes());
            uart_write(platform, b"\r\n");
            return;
        }
    };

    let mut state = EditorState::new(filename, &content);
    state.draw(platform);

    let mut esc_state = EscState::Idle;

    loop {
        let byte = match platform.uart_poll_byte() {
            Some(b) => b,
            None => {
                platform.sleep_ms(1);
                continue;
            }
        };

        match esc_state {
            EscState::Idle => {
                match byte {
                    // Ctrl+S — save
                    0x13 => {
                        save_file(platform, &state);
                        state.modified = false;
                        state.draw(platform);
                    }
                    // Ctrl+X — exit
                    0x18 => {
                        if state.modified {
                            uart_write(platform, b"\x1b[2J\x1b[H");
                            uart_write(platform, b"Unsaved changes! Ctrl+S to save, Ctrl+X again to quit.\r\n");
                            // Wait for next Ctrl+X or other input
                            loop {
                                match platform.uart_poll_byte() {
                                    Some(0x18) => {
                                        uart_write(platform, b"\x1b[2J\x1b[H");
                                        return;
                                    }
                                    Some(_) => {
                                        state.draw(platform);
                                        break;
                                    }
                                    None => platform.sleep_ms(1),
                                }
                            }
                        } else {
                            uart_write(platform, b"\x1b[2J\x1b[H");
                            return;
                        }
                    }
                    // ESC — start escape sequence
                    0x1B => esc_state = EscState::GotEsc,
                    // Enter — insert newline
                    b'\r' | b'\n' => {
                        state.insert_newline();
                        state.scroll_into_view();
                        state.draw(platform);
                    }
                    // Backspace / DEL
                    0x7F | 0x08 => {
                        state.delete_char_before();
                        state.scroll_into_view();
                        state.draw(platform);
                    }
                    // Tab — insert 4 spaces
                    b'\t' => {
                        for _ in 0..4 {
                            state.insert_char(' ');
                        }
                        state.draw(platform);
                    }
                    // Printable ASCII
                    0x20..=0x7E => {
                        state.insert_char(byte as char);
                        state.draw(platform);
                    }
                    _ => {}
                }
            }
            EscState::GotEsc => {
                match byte {
                    b'[' => esc_state = EscState::GotBracket,
                    b'O' => esc_state = EscState::GotO,
                    _ => esc_state = EscState::Idle,
                }
            }
            EscState::GotBracket => {
                esc_state = EscState::Idle;
                match byte {
                    b'A' => { state.move_cursor(0, -1); state.scroll_into_view(); state.draw(platform); }
                    b'B' => { state.move_cursor(0, 1); state.scroll_into_view(); state.draw(platform); }
                    b'C' => { state.move_cursor(1, 0); state.draw(platform); }
                    b'D' => { state.move_cursor(-1, 0); state.draw(platform); }
                    b'H' => { state.cursor_col = 0; state.draw(platform); }
                    b'F' => { state.cursor_col = state.current_line().len(); state.draw(platform); }
                    b'~' => {} // Some sequences end with ~, already handled below
                    b'1' => {
                        // Could be Home (ESC[1~) or CSI sequence — wait for ~ or next byte
                        // For simplicity, treat as Home
                        state.cursor_col = 0;
                        state.draw(platform);
                    }
                    b'3' => {
                        // Delete key (ESC[3~) — delete char at cursor
                        if state.cursor_col < state.current_line().len() {
                            let line = &mut state.lines[state.cursor_row];
                            line.remove(state.cursor_col);
                            state.modified = true;
                            state.draw(platform);
                        }
                    }
                    b'4' => { state.cursor_col = state.current_line().len(); state.draw(platform); } // End
                    b'5' => { // Page up
                        state.move_cursor(0, -(state.screen_rows as i32));
                        state.scroll_into_view();
                        state.draw(platform);
                    }
                    b'6' => { // Page down
                        state.move_cursor(0, state.screen_rows as i32);
                        state.scroll_into_view();
                        state.draw(platform);
                    }
                    _ => {}
                }
            }
            EscState::GotO => {
                esc_state = EscState::Idle;
                match byte {
                    b'A' => { state.move_cursor(0, -1); state.scroll_into_view(); state.draw(platform); }
                    b'B' => { state.move_cursor(0, 1); state.scroll_into_view(); state.draw(platform); }
                    b'C' => { state.move_cursor(1, 0); state.draw(platform); }
                    b'D' => { state.move_cursor(-1, 0); state.draw(platform); }
                    b'H' => { state.cursor_col = 0; state.draw(platform); }
                    b'F' => { state.cursor_col = state.current_line().len(); state.draw(platform); }
                    _ => {}
                }
            }
        }
    }
}

fn save_file(platform: &dyn Platform, state: &EditorState) {
    let mut data = std::vec::Vec::new();
    for (i, line) in state.lines.iter().enumerate() {
        data.extend_from_slice(line.as_bytes());
        if i < state.lines.len() - 1 {
            data.push(b'\n');
        }
    }
    match crate::fs::mount(platform) {
        Ok(mut fs) => match fs.write_file(&state.filename, &data) {
            Ok(()) => {
                uart_write(platform, b"\x1b[1;1H\x1b[7m Saved: ");
                uart_write(platform, state.filename.as_bytes());
                uart_write(platform, b" \x1b[0m");
            }
            Err(e) => {
                uart_write(platform, b"\x1b[1;1H\x1b[7m Save error! \x1b[0m");
                let msg = format!("{:?}", e);
                uart_write(platform, msg.as_bytes());
            }
        },
        Err(_) => {
            uart_write(platform, b"\x1b[1;1H\x1b[7m No SD card! \x1b[0m");
        }
    }
}

// ─── Lua REPL ───────────────────────────────────────────────────────────────

/// Safety: LUA_STATE is only accessed from this single-threaded console handler.
unsafe fn get_lua_state() -> Option<*mut crate::runtime::lua_ffi::LuaState> {
    unsafe { (&raw const LUA_STATE).read() }
}

unsafe fn set_lua_state(state: Option<*mut crate::runtime::lua_ffi::LuaState>) {
    unsafe { (&raw mut LUA_STATE).write(state); }
}

fn cmd_lua_repl(platform: &dyn Platform) {
    unsafe {
        // Set the platform reference so Lua host API functions work.
        crate::runtime::lua::set_platform(platform);

        if get_lua_state().is_none() {
            let l = crate::runtime::lua_ffi::luaL_newstate();
            if l.is_null() {
                uart_write(platform, b"Error: luaL_newstate failed\r\n");
                return;
            }
            crate::runtime::lua_ffi::luaL_openlibs(l);

            // Register host API — flat globals
            crate::runtime::lua_ffi::lua_pushcfunction(l, crate::runtime::lua::fp_event);
            crate::runtime::lua_ffi::lua_setglobal(
                l,
                b"event\0".as_ptr() as *const core::ffi::c_char,
            );
            crate::runtime::lua_ffi::lua_pushcfunction(l, crate::runtime::lua::fp_sleep);
            crate::runtime::lua_ffi::lua_setglobal(
                l,
                b"sleep\0".as_ptr() as *const core::ffi::c_char,
            );

            // Register host API tables
            crate::runtime::lua::register_screen_table(l);
            crate::runtime::lua::register_color_table(l);
            crate::runtime::lua::register_fs_table(l);
            crate::runtime::lua::register_hw_table(l);

            // dofile / loadfile as globals
            crate::runtime::lua_ffi::lua_pushcfunction(l, crate::runtime::lua::fp_dofile);
            crate::runtime::lua_ffi::lua_setglobal(
                l,
                b"dofile\0".as_ptr() as *const core::ffi::c_char,
            );
            crate::runtime::lua_ffi::lua_pushcfunction(l, crate::runtime::lua::fp_loadfile);
            crate::runtime::lua_ffi::lua_setglobal(
                l,
                b"loadfile\0".as_ptr() as *const core::ffi::c_char,
            );

            set_lua_state(Some(l));
        }
    }

    uart_write(platform, b"Lua REPL - type ':exit' to return.\r\n\r\n");

    let mut line_buf = [0u8; 1024];
    let mut line_pos: usize;

    loop {
        uart_write(platform, b"lua> ");

        line_pos = 0;
        loop {
            let byte = match platform.uart_poll_byte() {
                Some(b) => b,
                None => {
                    platform.sleep_ms(1);
                    continue;
                }
            };

            match byte {
                b'\r' | b'\n' => {
                    uart_write(platform, b"\r\n");
                    break;
                }
                0x7F | 0x08 => {
                    if line_pos > 0 {
                        line_pos -= 1;
                        uart_write(platform, b"\x08 \x08");
                    }
                }
                b'\x03' => {
                    // Ctrl+C — cancel current line
                    uart_write(platform, b"^C\r\n");
                    line_pos = 0;
                    break;
                }
                b' '..=b'~' => {
                    if line_pos < line_buf.len() {
                        line_buf[line_pos] = byte;
                        line_pos += 1;
                        platform.uart_write_bytes(&[byte]);
                    }
                }
                _ => {}
            }
        }

        if line_pos == 0 {
            continue;
        }

        let line = match core::str::from_utf8(&line_buf[..line_pos]) {
            Ok(s) => s.trim(),
            Err(_) => {
                uart_write(platform, b"Invalid UTF-8\r\n");
                continue;
            }
        };

        // Check for meta-commands
        if line == ":exit" || line == ":quit" || line == ":q" {
            uart_write(platform, b"\r\n");
            return;
        }
        if line == ":reset" {
            unsafe {
                if let Some(l) = get_lua_state() {
                    crate::runtime::lua_ffi::lua_close(l);
                }
                set_lua_state(None);
            }
            uart_write(platform, b"Lua state reset.\r\n");
            // Re-enter the REPL loop (state will be re-initialized on next entry)
            return;
        }

        // Evaluate Lua code
        unsafe {
            let lua_l = match get_lua_state() {
                Some(l) => l,
                None => {
                    uart_write(platform, b"Error: Lua state not initialized\r\n");
                    return;
                }
            };

            // Use luaL_loadbuffer with explicit length — luaL_loadstring reads
            // until null byte, but line_buf has leftover content from previous
            // (longer) lines that would be interpreted as part of the source.
            let rc = crate::runtime::lua_ffi::luaL_loadbuffer(
                lua_l,
                line.as_ptr() as *const core::ffi::c_char,
                line.len(),
                b"repl\0".as_ptr() as *const core::ffi::c_char,
            );
            if rc != 0 {
                let msg = pop_lua_string(lua_l);
                uart_write(platform, b"Error: ");
                uart_write(platform, msg.as_bytes());
                uart_write(platform, b"\r\n");
                continue;
            }

            let rc = crate::runtime::lua_ffi::lua_pcall(lua_l, 0, -1, 0);
            if rc != 0 {
                let msg = pop_lua_string(lua_l);
                uart_write(platform, b"Error: ");
                uart_write(platform, msg.as_bytes());
                uart_write(platform, b"\r\n");
                continue;
            }

            // Print result if any (only if the stack is non-empty)
            let top = crate::runtime::lua_ffi::lua_gettop(lua_l);
            if top > 0 {
                let result = lua_to_string(lua_l, -1);
                crate::runtime::lua_ffi::lua_settop(lua_l, -2); // pop result
                if !result.is_empty() {
                    uart_write(platform, b"=> ");
                    uart_write(platform, result.as_bytes());
                    uart_write(platform, b"\r\n");
                }
            }
        }
    }
}

// ─── Binary packet protocol (auto-detected) ─────────────────────────────────

/// Handle a binary protocol packet.  Called when the console detects
/// `0xAA 0x55` sync bytes instead of normal text input.  Processes a
/// single packet and returns to the console.
fn handle_packet_mode(platform: &dyn Platform, _first_byte: u8) {
    use crate::runtime::protocol::framing::{Parser, Packet};
    use common::{MAX_PAYLOAD, MAX_PACKET};

    let mut parser = Parser::new();

    // Safety: handler_loop is single-threaded, no concurrent access
    static mut PKT_RX: [u8; MAX_PAYLOAD] = [0u8; MAX_PAYLOAD];
    static mut PKT_TX: [u8; MAX_PACKET] = [0u8; MAX_PACKET];

    // Re-feed the sync bytes we already consumed: 0xAA and 0x55
    let refeed: [u8; 2] = [0xAA, 0x55];

    // Feed the two sync bytes first, then continue reading fresh bytes
    let byte_iter = refeed.iter().copied().chain(std::iter::from_fn(|| loop {
        match platform.uart_poll_byte() {
            Some(b) => return Some(b),
            None => platform.sleep_ms(1),
        }
    }));

    for byte in byte_iter {
        unsafe {
            let pkt_rx_ptr = &raw mut PKT_RX;
            let pkt_tx_ptr = &raw mut PKT_TX;
            if let Some((cmd, payload_len)) = parser.feed_into(byte, &mut *pkt_rx_ptr) {
                let payload = core::slice::from_raw_parts((*pkt_rx_ptr).as_ptr(), payload_len);
                let pkt = Packet::with_payload(cmd, payload);
                let response = dispatch_packet(platform, &pkt);
                let len = response.encode(&mut *pkt_tx_ptr);
                if len > 0 {
                    let tx_slice = core::slice::from_raw_parts((*pkt_tx_ptr).as_ptr(), len);
                    platform.uart_write_bytes(tx_slice);
                }
                // SetBaud: switch only after the OK has left at the old
                // rate (spec: OK + 100ms delay, then switch).
                let pending = PENDING_BAUD;
                if pending != 0 {
                    PENDING_BAUD = 0;
                    platform.sleep_ms(100);
                    common::io::esp_idf_uart_set_baud(pending);
                }
                return;
            }
        }
    }
}

/// Dispatch a binary protocol packet.  Subset of commands used by the
/// CLI for file transfer and device management.
fn dispatch_packet(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
    use crate::runtime::protocol::framing;
    use common::Cmd;

    match pkt.cmd {
        Cmd::Ping => framing::ok(),
        Cmd::SetBaud => handle_set_baud(platform, pkt),
        Cmd::FsList => handle_fs_list(platform, pkt),
        Cmd::FsStat => handle_fs_stat(platform, pkt),
        Cmd::FsRead => handle_fs_read(platform, pkt),
        Cmd::FsWrite => handle_fs_write(platform, pkt),
        Cmd::FsWriteChunk => handle_fs_write_chunk(platform, pkt),
        Cmd::FsWriteDone => handle_fs_write_done(platform, pkt),
        Cmd::FsMkdir => handle_fs_mkdir(platform, pkt),
        Cmd::FsRemove => handle_fs_remove(platform, pkt),
        Cmd::FsRename => handle_fs_rename(platform, pkt),
        Cmd::FsCopy => handle_fs_copy(platform, pkt),
        Cmd::FsLuaExec => handle_fs_lua_exec(platform, pkt),
        Cmd::Version => handle_version(platform),
        Cmd::Reboot => handle_reboot(platform, pkt),
        _ => framing::err(0x01, "unknown command"),
    }
}

// ─── Packet protocol handlers (binary) ──────────────────────────────────────

/// Upload state: held between FsWrite and FsWriteDone.
static mut WRITE_PATH: [u8; 256] = [0u8; 256];
static mut WRITE_PATH_LEN: usize = 0;
static mut WRITE_CRC: u32 = 0;
/// Running CRC-32/ISO-HDLC state over bytes actually received.
/// Previously WRITE_CRC (supplied by the host at FsWrite) was compared
/// against the same value resent at FsWriteDone: no integrity check.
static mut WRITE_CRC_STATE: u32 = 0xFFFF_FFFF;

fn crc32_update(mut state: u32, data: &[u8]) -> u32 {
    for &b in data {
        state ^= b as u32;
        for _ in 0..8 {
            state = if state & 1 != 0 {
                (state >> 1) ^ 0xEDB8_8320
            } else {
                state >> 1
            };
        }
    }
    state
}
/// Accumulated file data — flushed to SD periodically to bound peak memory.
static mut WRITE_BUF: Vec<u8> = Vec::new();
/// Flush buffer to SD when it reaches this size (8 KiB — safe for the 32 KiB
/// main task stack and ~116 KiB free heap in recovery mode).
const FLUSH_THRESHOLD: usize = 8 * 1024;

/// Baud rate to switch to after the current response is sent (0 = none).
static mut PENDING_BAUD: u32 = 0;

fn handle_set_baud(_platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
    use crate::runtime::protocol::framing;
    let data = pkt.payload();
    if data.len() < 4 {
        return framing::err(0x02, "bad packet");
    }
    let baud = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    // CH340/ESP32 UART0 sane range; reject nonsense instead of stranding
    // the console at an unreachable rate.
    if !(9600..=921_600).contains(&baud) {
        return framing::err(0x02, "baud out of range");
    }
    unsafe { PENDING_BAUD = baud; }
    framing::ok()
}

fn handle_version(_platform: &dyn Platform) -> crate::runtime::protocol::framing::Packet {
    use crate::runtime::protocol::framing;
    use common::PROTOCOL_VERSION;

    let fw = env!("CARGO_PKG_VERSION");
    let board;
    #[cfg(feature = "board-cyd")]
    { board = "esp32-cyd"; }
    #[cfg(feature = "board-qemu")]
    { board = "qemu-esp32"; }
    #[cfg(not(any(feature = "board-cyd", feature = "board-qemu")))]
    { board = "unknown"; }

    let mut payload = Vec::new();
    payload.extend_from_slice(&PROTOCOL_VERSION.to_le_bytes());
    payload.push(fw.len() as u8);
    payload.extend_from_slice(fw.as_bytes());
    payload.push(board.len() as u8);
    payload.extend_from_slice(board.as_bytes());
    framing::ok_with(&payload)
}

fn handle_reboot(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
    use crate::runtime::protocol::framing;
    let flag = if pkt.payload_len() > 0 { pkt.payload()[0] } else { 0 };

    let resp = framing::ok();
    let mut small_buf = [0u8; 16];
    let len = resp.encode(&mut small_buf);
    platform.uart_write_bytes(&small_buf[..len]);
    platform.sleep_ms(50);

    if flag == 1 {
        let _ = platform.nvs_write(common::NVS_NS_BOOT, common::NVS_KEY_BOOT_MODE, common::BOOT_MODE_LUA.as_bytes());
        let _ = platform.nvs_write(common::NVS_NS_BOOT, common::NVS_KEY_FORCE_PROTOCOL, b"1");
    }
    platform.reboot()
}

fn handle_fs_list(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
    use crate::runtime::protocol::framing;

    let data = pkt.payload();
    if data.len() < 2 {
        return framing::err(0x02, "bad packet");
    }
    let path_len = u16::from_le_bytes([data[0], data[1]]) as usize;
    if data.len() < 2 + path_len {
        return framing::err(0x02, "bad packet");
    }
    let path = match core::str::from_utf8(&data[2..2 + path_len]) {
        Ok(s) => s,
        Err(_) => return framing::err(0x02, "bad path utf-8"),
    };

    match crate::fs::mount(platform) {
        Ok(mut fs) => {
            let mut entries = Vec::new();
            match fs.list_dir(path, &mut |de| {
                entries.push((
                    String::from_utf8_lossy(&de.name[..de.name_len]).into_owned(),
                    de.size,
                    de.is_dir,
                ));
            }) {
                Ok(_) => {
                    let mut payload = Vec::new();
                    payload.extend_from_slice(&(entries.len() as u32).to_le_bytes());
                    for (name, size, is_dir) in &entries {
                        let name_bytes = name.as_bytes();
                        let name_len = name_bytes.len().min(255) as u16;
                        if payload.len() + 2 + name_len as usize + 1 + 8 > common::MAX_PAYLOAD {
                            break;
                        }
                        payload.extend_from_slice(&name_len.to_le_bytes());
                        payload.extend_from_slice(&name_bytes[..name_len as usize]);
                        payload.push(if *is_dir { 1 } else { 0 });
                        payload.extend_from_slice(&size.to_le_bytes());
                    }
                    framing::data(&payload)
                }
                Err(e) => framing::err(0x11, &format!("list error: {:?}", e)),
            }
        }
        Err(e) => framing::err(0x11, &format!("mount error: {:?}", e)),
    }
}

fn handle_fs_stat(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
    use crate::runtime::protocol::framing;

    let data = pkt.payload();
    if data.len() < 2 {
        return framing::err(0x02, "bad packet");
    }
    let path_len = u16::from_le_bytes([data[0], data[1]]) as usize;
    if data.len() < 2 + path_len {
        return framing::err(0x02, "bad packet");
    }
    let path = match core::str::from_utf8(&data[2..2 + path_len]) {
        Ok(s) => s,
        Err(_) => return framing::err(0x02, "bad path utf-8"),
    };

    match crate::fs::mount(platform) {
        Ok(mut fs) => {
            if fs.exists(path) {
                match fs.open(path) {
                    Ok(file) => {
                        let size = file.size();
                        let mut payload = [0u8; 9];
                        payload[0..8].copy_from_slice(&size.to_le_bytes());
                        payload[8] = 0;
                        framing::data(&payload)
                    }
                    Err(e) => framing::err(0x11, &format!("open error: {:?}", e)),
                }
            } else {
                framing::err(0x10, "not found")
            }
        }
        Err(e) => framing::err(0x11, &format!("mount error: {:?}", e)),
    }
}

fn handle_fs_read(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
    use crate::runtime::protocol::framing;

    let data = pkt.payload();
    if data.len() < 2 {
        return framing::err(0x02, "bad packet");
    }
    let path_len = u16::from_le_bytes([data[0], data[1]]) as usize;
    if data.len() < 2 + path_len + 8 + 4 {
        return framing::err(0x02, "bad packet");
    }

    let path = core::str::from_utf8(&data[2..2 + path_len]).unwrap_or("");
    let offset = u64::from_le_bytes(data[2 + path_len..2 + path_len + 8].try_into().unwrap());
    let read_len = u32::from_le_bytes(data[2 + path_len + 8..2 + path_len + 12].try_into().unwrap());

    match crate::fs::mount(platform) {
        Ok(mut fs) => {
            match fs.open(path) {
                Ok(mut file) => {
                    let _ = file.seek(offset);
                    let read_len = (read_len as usize).min(common::MAX_PAYLOAD);
                    let mut buf = vec![0u8; read_len];
                    let mut total = 0;
                    while total < read_len {
                        match file.read(&mut buf[total..read_len]) {
                            Ok(0) => break,
                            Ok(n) => total += n,
                            Err(_) => break,
                        }
                    }
                    framing::data(&buf[..total])
                }
                Err(_) => framing::err(0x10, "not found"),
            }
        }
        Err(e) => framing::err(0x11, &format!("mount error: {:?}", e)),
    }
}

fn handle_fs_write(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
    use crate::runtime::protocol::framing;

    let data = pkt.payload();
    if data.len() < 2 {
        return framing::err(0x02, "bad packet");
    }
    let path_len = u16::from_le_bytes([data[0], data[1]]) as usize;
    if data.len() < 2 + path_len + 8 + 4 {
        return framing::err(0x02, "bad packet");
    }

    let path = match core::str::from_utf8(&data[2..2 + path_len]) {
        Ok(s) => s,
        Err(_) => return framing::err(0x02, "bad path utf-8"),
    };
    let file_crc = u32::from_le_bytes(
        data[2 + path_len + 8..2 + path_len + 12].try_into().unwrap(),
    );

    unsafe {
        let path_bytes = path.as_bytes();
        let copy_len = path_bytes.len().min(255);
        WRITE_PATH[..copy_len].copy_from_slice(&path_bytes[..copy_len]);
        WRITE_PATH_LEN = copy_len;
        WRITE_CRC = file_crc;
        WRITE_CRC_STATE = 0xFFFF_FFFF;
        // Reset the accumulation buffer for a fresh upload
        WRITE_BUF.clear();
    }

    // Truncate existing file (or create empty) so append_file starts clean
    match crate::fs::mount(platform) {
        Ok(mut fs) => {
            let _ = fs.write_file(path, &[]);
            framing::ok()
        }
        Err(e) => framing::err(0x11, &format!("mount error: {:?}", e)),
    }
}

/// Flush the accumulated write buffer to SD card via `append_file`.
///
/// Must be called with `WRITE_BUF` containing data and `WRITE_PATH` holding
/// the target path.  On success the buffer is cleared; on failure the buffer
/// is left intact so a retry is possible.
fn flush_write_buf(platform: &dyn Platform) -> Result<(), common::FsError> {
    let path = unsafe {
        let len = WRITE_PATH_LEN;
        // Use into_owned() to get an owned String, but only the borrow matters here
        let mut buf = [0u8; 256];
        buf[..len].copy_from_slice(&WRITE_PATH[..len]);
        core::str::from_utf8(&buf[..len]).unwrap_or("").to_owned()
    };
    let data = unsafe { &WRITE_BUF };

    match crate::fs::mount(platform) {
        Ok(mut fs) => {
            fs.append_file(&path, data)?;
            unsafe { WRITE_BUF.clear(); }
            Ok(())
        }
        Err(e) => Err(e),
    }
}

fn handle_fs_write_chunk(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
    use crate::runtime::protocol::framing;

    let data = pkt.payload();
    if data.len() < 4 {
        return framing::err(0x02, "bad packet");
    }

    let _seq = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    let chunk = &data[4..];

    // Append chunk to the in-memory buffer, updating the running CRC
    // over bytes actually received.
    unsafe {
        WRITE_CRC_STATE = crc32_update(WRITE_CRC_STATE, chunk);
        WRITE_BUF.extend_from_slice(chunk);
    }

    // If the buffer has grown past the threshold, flush to SD
    let should_flush = unsafe { WRITE_BUF.len() >= FLUSH_THRESHOLD };
    if should_flush {
        if let Err(e) = flush_write_buf(platform) {
            return framing::err(0x13, &format!("flush error: {:?}", e));
        }
    }

    framing::ok()
}

fn handle_fs_write_done(_platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
    use crate::runtime::protocol::framing;

    let data = pkt.payload();
    if data.len() < 4 {
        return framing::err(0x02, "bad packet");
    }

    let expected_crc = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    let stored_crc = unsafe { WRITE_CRC };
    let computed_crc = unsafe { WRITE_CRC_STATE ^ 0xFFFF_FFFF };

    if expected_crc != stored_crc || computed_crc != expected_crc {
        // Clean up buffer even on CRC mismatch
        unsafe { WRITE_BUF.clear(); }
        return framing::err(0x14, "CRC mismatch");
    }

    // Flush any remaining buffered data to SD
    let has_remaining = unsafe { !WRITE_BUF.is_empty() };
    if has_remaining {
        if let Err(e) = flush_write_buf(_platform) {
            return framing::err(0x13, &format!("final flush error: {:?}", e));
        }
    }

    framing::ok()
}

fn handle_fs_mkdir(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
    use crate::runtime::protocol::framing;

    let data = pkt.payload();
    if data.len() < 2 {
        return framing::err(0x02, "bad packet");
    }
    let path_len = u16::from_le_bytes([data[0], data[1]]) as usize;
    if data.len() < 2 + path_len {
        return framing::err(0x02, "bad packet");
    }
    let path = match core::str::from_utf8(&data[2..2 + path_len]) {
        Ok(s) => s,
        Err(_) => return framing::err(0x02, "bad path utf-8"),
    };

    match crate::fs::mount(platform) {
        Ok(mut fs) => match fs.mkdir(path) {
            Ok(()) => framing::ok(),
            Err(e) => framing::err(0x12, &format!("mkdir error: {:?}", e)),
        },
        Err(e) => framing::err(0x11, &format!("mount error: {:?}", e)),
    }
}

fn handle_fs_remove(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
    use crate::runtime::protocol::framing;

    let data = pkt.payload();
    if data.len() < 2 {
        return framing::err(0x02, "bad packet");
    }
    let path_len = u16::from_le_bytes([data[0], data[1]]) as usize;
    if data.len() < 2 + path_len {
        return framing::err(0x02, "bad packet");
    }
    let path = match core::str::from_utf8(&data[2..2 + path_len]) {
        Ok(s) => s,
        Err(_) => return framing::err(0x02, "bad path utf-8"),
    };

    match crate::fs::mount(platform) {
        Ok(mut fs) => match fs.remove_file(path) {
            Ok(()) => framing::ok(),
            Err(e) => framing::err(0x12, &format!("remove error: {:?}", e)),
        },
        Err(e) => framing::err(0x11, &format!("mount error: {:?}", e)),
    }
}

fn handle_fs_rename(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
    use crate::runtime::protocol::framing;

    let data = pkt.payload();
    if data.len() < 2 {
        return framing::err(0x02, "bad packet");
    }
    let old_len = u16::from_le_bytes([data[0], data[1]]) as usize;
    if data.len() < 2 + old_len {
        return framing::err(0x02, "bad packet");
    }
    let old = match core::str::from_utf8(&data[2..2 + old_len]) {
        Ok(s) => s,
        Err(_) => return framing::err(0x02, "bad old path utf-8"),
    };
    let new = match core::str::from_utf8(&data[2 + old_len..]) {
        Ok(s) => s,
        Err(_) => return framing::err(0x02, "bad new path utf-8"),
    };

    match crate::fs::mount(platform) {
        Ok(mut fs) => match fs.rename(old, new) {
            Ok(()) => framing::ok(),
            Err(e) => framing::err(0x12, &format!("rename error: {:?}", e)),
        },
        Err(e) => framing::err(0x11, &format!("mount error: {:?}", e)),
    }
}

fn handle_fs_copy(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
    use crate::runtime::protocol::framing;

    let data = pkt.payload();
    if data.len() < 2 {
        return framing::err(0x02, "bad packet");
    }
    let src_len = u16::from_le_bytes([data[0], data[1]]) as usize;
    if data.len() < 2 + src_len {
        return framing::err(0x02, "bad packet");
    }
    let src = match core::str::from_utf8(&data[2..2 + src_len]) {
        Ok(s) => s,
        Err(_) => return framing::err(0x02, "bad src path utf-8"),
    };
    let dst = match core::str::from_utf8(&data[2 + src_len..]) {
        Ok(s) => s,
        Err(_) => return framing::err(0x02, "bad dst path utf-8"),
    };

    match crate::fs::mount(platform) {
        Ok(mut fs) => match fs.copy_recursive(src, dst) {
            Ok(()) => framing::ok(),
            Err(e) => framing::err(0x12, &format!("copy error: {:?}", e)),
        },
        Err(e) => framing::err(0x11, &format!("mount error: {:?}", e)),
    }
}

fn handle_fs_lua_exec(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
    use crate::runtime::protocol::framing;

    let data = pkt.payload();
    if data.len() < 2 {
        return framing::err(0x02, "bad packet");
    }
    let path_len = u16::from_le_bytes([data[0], data[1]]) as usize;
    if data.len() < 2 + path_len {
        return framing::err(0x02, "bad packet");
    }
    let path = match core::str::from_utf8(&data[2..2 + path_len]) {
        Ok(s) => s,
        Err(_) => return framing::err(0x02, "bad path utf-8"),
    };

    // Read file from SD
    let code = match crate::fs::mount(platform) {
        Ok(mut fs) => {
            let mut file = match fs.open(path) {
                Ok(f) => f,
                Err(e) => return framing::err(0x10, &format!("file not found: {:?}", e)),
            };
            let size = file.size();
            if size > 256 * 1024 {
                return framing::err(0x13, "file too large");
            }
            let mut buf = std::vec::Vec::with_capacity(size as usize);
            let mut tmp = [0u8; 4096];
            loop {
                match file.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(n) => buf.extend_from_slice(&tmp[..n]),
                    Err(_) => break,
                }
            }
            buf
        }
        Err(e) => return framing::err(0x11, &format!("mount error: {:?}", e)),
    };

    // Create Lua state and execute
    unsafe {
        let l = crate::runtime::lua_ffi::luaL_newstate();
        if l.is_null() {
            return framing::err(0x20, "lua init failed");
        }
        crate::runtime::lua_ffi::luaL_openlibs(l);

        // Register host APIs (same as REPL)
        crate::runtime::lua::set_platform(platform);
        crate::runtime::lua_ffi::lua_pushcfunction(l, crate::runtime::lua::fp_event);
        crate::runtime::lua_ffi::lua_setglobal(l, b"event\0".as_ptr() as *const core::ffi::c_char);
        crate::runtime::lua_ffi::lua_pushcfunction(l, crate::runtime::lua::fp_sleep);
        crate::runtime::lua_ffi::lua_setglobal(l, b"sleep\0".as_ptr() as *const core::ffi::c_char);
        crate::runtime::lua::register_screen_table(l);
        crate::runtime::lua::register_color_table(l);
        crate::runtime::lua::register_fs_table(l);
        crate::runtime::lua::register_hw_table(l);
        crate::runtime::lua_ffi::lua_pushcfunction(l, crate::runtime::lua::fp_dofile);
        crate::runtime::lua_ffi::lua_setglobal(l, b"dofile\0".as_ptr() as *const core::ffi::c_char);
        crate::runtime::lua_ffi::lua_pushcfunction(l, crate::runtime::lua::fp_loadfile);
        crate::runtime::lua_ffi::lua_setglobal(l, b"loadfile\0".as_ptr() as *const core::ffi::c_char);

        // Load and execute the code
        let load_result = crate::runtime::lua_ffi::luaL_loadbuffer(
            l,
            code.as_ptr() as *const u8,
            code.len(),
            b"flashpoint.exec\0".as_ptr() as *const u8,
        );
        if load_result != 0 {
            let msg = pop_lua_string(l);
            crate::runtime::lua_ffi::lua_close(l);
            return framing::err(0x21, &msg);
        }

        let exec_result = crate::runtime::lua_ffi::lua_pcall(l, 0, -1, 0);
        if exec_result != 0 {
            let msg = pop_lua_string(l);
            crate::runtime::lua_ffi::lua_close(l);
            return framing::err(0x21, &msg);
        }

        // Get result as string (script may return nothing: empty stack.
        // Popping unconditionally panicked the device with
        // "unprotected error in call to Lua API".)
        let result = if crate::runtime::lua_ffi::lua_gettop(l) > 0 {
            pop_lua_string(l)
        } else {
            String::new()
        };
        crate::runtime::lua_ffi::lua_close(l);

        framing::data(result.as_bytes())
    }
}

// ─── Lua helpers ────────────────────────────────────────────────────────────

unsafe fn pop_lua_string(l: *mut crate::runtime::lua_ffi::LuaState) -> String {
    unsafe {
        if crate::runtime::lua_ffi::lua_gettop(l) <= 0 {
            return String::new();
        }
        let mut len: usize = 0;
        let ptr = crate::runtime::lua_ffi::lua_tolstring(l, -1, &mut len);
        crate::runtime::lua_ffi::lua_settop(l, -2);
        if ptr.is_null() {
            return String::from("unknown error");
        }
        let slice = core::slice::from_raw_parts(ptr as *const u8, len);
        String::from_utf8_lossy(slice).into_owned()
    }
}

unsafe fn lua_to_string(l: *mut crate::runtime::lua_ffi::LuaState, idx: i32) -> String {
    unsafe {
        let mut len: usize = 0;
        let ptr = crate::runtime::lua_ffi::lua_tolstring(l, idx, &mut len);
        if ptr.is_null() {
            return String::new();
        }
        let slice = core::slice::from_raw_parts(ptr as *const u8, len);
        String::from_utf8_lossy(slice).into_owned()
    }
}

// ─── UART helpers ───────────────────────────────────────────────────────────

fn uart_write(platform: &dyn Platform, data: &[u8]) {
    platform.uart_write_bytes(data);
}

fn wait_for_byte(platform: &dyn Platform, timeout_ms: u32) -> Option<u8> {
    let slices = (timeout_ms + 9) / 10;
    for _ in 0..slices {
        if let Some(b) = platform.uart_poll_byte() {
            return Some(b);
        }
        platform.sleep_ms(10);
    }
    None
}

fn push_byte(byte: u8, pos: &mut usize, buf: &mut [u8], platform: &dyn Platform) {
    if *pos < buf.len() {
        buf[*pos] = byte;
        *pos += 1;
        platform.uart_write_bytes(&[byte]);
    }
}

fn format_size_into(_buf: &mut [u8], val: u32) -> String {
    if val < 1024 {
        format!("{}", val)
    } else {
        format!("{}K", val / 1024)
    }
}

fn format_u64_into(_buf: &mut [u8], val: u64) -> String {
    if val < 1024 {
        format!("{}", val)
    } else if val < 1024 * 1024 {
        format!("{:.1}K", val as f64 / 1024.0)
    } else {
        format!("{:.1}M", val as f64 / (1024.0 * 1024.0))
    }
}
