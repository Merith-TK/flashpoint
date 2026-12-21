//! Lua REPL, `lua exec`, and Lua string helpers.

use common::Platform;
use std::string::String;

use super::util::uart_write;

// ─── Lua state ──────────────────────────────────────────────────────────────

/// Module-level Lua state.  Safe because the handler is single-threaded.
static mut LUA_STATE: Option<*mut crate::runtime::lua_ffi::LuaState> = None;

pub(super) fn cmd_lua_exec(platform: &dyn Platform, path: &str) {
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

// ─── Lua REPL ───────────────────────────────────────────────────────────────

/// Safety: LUA_STATE is only accessed from this single-threaded console handler.
unsafe fn get_lua_state() -> Option<*mut crate::runtime::lua_ffi::LuaState> {
    unsafe { (&raw const LUA_STATE).read() }
}

unsafe fn set_lua_state(state: Option<*mut crate::runtime::lua_ffi::LuaState>) {
    unsafe { (&raw mut LUA_STATE).write(state); }
}

pub(super) fn cmd_lua_repl(platform: &dyn Platform) {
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

// ─── Lua helpers ────────────────────────────────────────────────────────────

pub(super) unsafe fn pop_lua_string(l: *mut crate::runtime::lua_ffi::LuaState) -> String {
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
