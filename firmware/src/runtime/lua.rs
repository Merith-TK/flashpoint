//! Minimal Lua 5.4 runtime for Flashpoint.
//!
//! Host API: `event()`, `print(...)`, `printAt(x, y, ...)`, `sleep(ms)`,
//! `screen_w()`, `screen_h()`.
//!
//! App structure: a `.lua` file on SD card root defining `init()` and
//! `on_event(evt)`.

#![allow(non_snake_case, dead_code, unused_variables)]

use crate::runtime::lua_ffi;

use core::ffi::{c_int, c_void};
use core::ptr;

use common::{Event, Platform};

use lua_ffi::*;

// ── Helpers ─────────────────────────────────────────────────────────────────

/// Push a Rust string as a Lua string onto the stack.
unsafe fn push_str(L: *mut LuaState, s: &str) {
    unsafe {
        lua_pushstring(L, s.as_ptr() as *const core::ffi::c_char);
    }
}

/// Pop a Lua value as a Rust string. Returns None if the value is not a string.
unsafe fn pop_str(L: *mut LuaState) -> Option<std::string::String> {
    unsafe {
        let mut len: usize = 0;
        let ptr = lua_tolstring(L, -1, &mut len);
        lua_settop(L, -2); // pop the string
        if ptr.is_null() {
            return None;
        }
        let slice = core::slice::from_raw_parts(ptr as *const u8, len);
        Some(std::string::String::from_utf8_lossy(slice).into_owned())
    }
}

/// Pop a Lua value as a Rust i64. Returns None if not a number.
unsafe fn pop_int(L: *mut LuaState) -> Option<i64> {
    unsafe {
        let mut isnum: c_int = 0;
        let val = lua_tointegerx(L, -1, &mut isnum);
        lua_settop(L, -2);
        if isnum != 0 {
            Some(val)
        } else {
            None
        }
    }
}

// ── Static Platform pointer ─────────────────────────────────────────────────

/// Module-static raw pointer to the platform. Safe because Flashpoint is
/// single-threaded — only one Lua runtime exists at a time, and all host
/// API calls are made from within that runtime. The `boot()` function is
/// `-> !` (never returns), so the reference outlives all API calls.
static mut PLATFORM: Option<&'static dyn Platform> = None;

/// Set the platform reference. Must be called exactly once before any
/// host API calls.
///
/// # Safety
/// The caller must ensure `platform` lives for the entire runtime session.
/// This is guaranteed by `boot()` being `-> !` — it never returns, so the
/// borrow outlives all host API calls.
unsafe fn set_platform(platform: &dyn Platform) {
    unsafe {
        // Transmute to 'static because boot() never returns — the reference
        // outlives all host API calls made from within the event loop.
        PLATFORM = Some(core::mem::transmute::<&dyn Platform, &'static dyn Platform>(platform));
    }
}

/// Get the platform reference.
///
/// # Safety
/// Only safe after `set_platform` has been called and before the runtime
/// shuts down.
unsafe fn get_platform() -> &'static dyn Platform {
    unsafe {
        PLATFORM.expect("lua: platform not set")
    }
}

// ── Host API: event() ───────────────────────────────────────────────────────

/// `event()` → returns event name string or nil.
///
/// Lua: `local evt = event()` — evt is "up", "down", "left", "right",
/// "select", "back", or nil.
pub extern "C" fn fp_event(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = get_platform();

        match platform.poll_event() {
            Some(evt) => {
                let name = match evt {
                    Event::BtnUp => "up",
                    Event::BtnDown => "down",
                    Event::BtnLeft => "left",
                    Event::BtnRight => "right",
                    Event::BtnSelect => "select",
                    Event::BtnBack => "back",
                    Event::BatteryLow => "battery_low",
                    Event::HibernateWarning => "hibernate",
                };
                push_str(L, name);
                1 // 1 return value
            }
            None => {
                lua_pushnil(L);
                1
            }
        }
    }
}

// ── Host API: printAt(x, y, ...) ────────────────────────────────────────────

/// `printAt(x, y, ...)` — render text at pixel (x, y).
/// Each vararg is converted to string and rendered. Multiple args are
/// concatenated with a space separator.
///
/// Lua: `printAt(10, 20, "hello", "world")`
pub extern "C" fn fp_print_at(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = get_platform();

        let x = lua_tointegerx(L, 1, ptr::null_mut()) as u16;
        let y = lua_tointegerx(L, 2, ptr::null_mut()) as u16;

        let nargs = lua_gettop(L);
        let mut result = std::string::String::new();

        for i in 3..=nargs {
            if lua_type(L, i) == LUA_TSTRING {
                let mut len: usize = 0;
                let ptr = lua_tolstring(L, i, &mut len);
                if !ptr.is_null() {
                    let slice = core::slice::from_raw_parts(ptr as *const u8, len);
                    if !result.is_empty() {
                        result.push(' ');
                    }
                    result.push_str(&core::str::from_utf8_unchecked(slice));
                }
            } else if lua_isnumber(L, i) != 0 {
                let val = lua_tonumberx(L, i, ptr::null_mut());
                if !result.is_empty() {
                    result.push(' ');
                }
                // Simple integer formatting for common cases
                let int_val = val as i64;
                if val == int_val as f64 {
                    result.push_str(&int_val.to_string());
                } else {
                    result.push_str(&val.to_string());
                }
            } else if lua_type(L, i) == LUA_TNIL {
                if !result.is_empty() {
                    result.push(' ');
                }
                result.push_str("nil");
            }
        }

        // Default colors: white on black
        common::gfx::display_text(platform, x, y, &result, 0xFFFF, 0x0000);
        0 // no return values
    }
}

// ── Host API: print(...) ────────────────────────────────────────────────────

/// `print(...)` — render text at (0, 0). Shorthand for `printAt(0, 0, ...)`.
pub extern "C" fn fp_print(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = get_platform();

        let nargs = lua_gettop(L);
        let mut result = std::string::String::new();

        for i in 1..=nargs {
            if lua_type(L, i) == LUA_TSTRING {
                let mut len: usize = 0;
                let ptr = lua_tolstring(L, i, &mut len);
                if !ptr.is_null() {
                    let slice = core::slice::from_raw_parts(ptr as *const u8, len);
                    if !result.is_empty() {
                        result.push(' ');
                    }
                    result.push_str(&core::str::from_utf8_unchecked(slice));
                }
            } else if lua_isnumber(L, i) != 0 {
                let val = lua_tonumberx(L, i, ptr::null_mut());
                if !result.is_empty() {
                    result.push(' ');
                }
                let int_val = val as i64;
                if val == int_val as f64 {
                    result.push_str(&int_val.to_string());
                } else {
                    result.push_str(&val.to_string());
                }
            } else if lua_type(L, i) == LUA_TNIL {
                if !result.is_empty() {
                    result.push(' ');
                }
                result.push_str("nil");
            }
        }

        common::gfx::display_text(platform, 0, 0, &result, 0xFFFF, 0x0000);
        0
    }
}

// ── Host API: sleep(ms) ─────────────────────────────────────────────────────

/// `sleep(ms)` — delay execution.
pub extern "C" fn fp_sleep(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = get_platform();
        let ms = lua_tointegerx(L, 1, ptr::null_mut()) as u32;
        platform.sleep_ms(ms);
        0
    }
}

// ── Host API: screen_w() / screen_h() ───────────────────────────────────────

/// `screen_w()` → display width in pixels.
pub extern "C" fn fp_screen_w(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = get_platform();
        lua_pushinteger(L, platform.display_width() as i64);
        1
    }
}

/// `screen_h()` → display height in pixels.
pub extern "C" fn fp_screen_h(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = get_platform();
        lua_pushinteger(L, platform.display_height() as i64);
        1
    }
}

// ── Host API: clear() ───────────────────────────────────────────────────────

/// `clear()` — clear the screen to black. (Stub for now; fully implemented
/// in a later pass.)
pub extern "C" fn fp_clear(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = get_platform();
        let _ = platform.display_clear();
        0
    }
}

// ── Runtime entry point ─────────────────────────────────────────────────────

/// Boot the Lua runtime. Loads `app.lua` from the SD card root, defines
/// host API globals, executes the script, then enters the event loop.
///
/// This function never returns.
pub fn boot(platform: &dyn Platform) -> ! {
    log::info!("[lua] starting Lua runtime");

    unsafe {
        // 0. Set the static platform reference so host API functions can access it
        set_platform(platform);

        // 1. Create Lua state
        let L = luaL_newstate();
        if L.is_null() {
            log::error!("[lua] luaL_newstate returned null");
            crate::runtime::protocol::handler_loop(platform);
        }

        // 2. Open standard libraries (string, math, table, etc.)
        luaL_openlibs(L);

        // 3. Register host API functions as globals
        lua_pushcfunction(L, fp_event);
        lua_setglobal(L, b"event\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_print);
        lua_setglobal(L, b"print\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_print_at);
        lua_setglobal(L, b"printAt\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_sleep);
        lua_setglobal(L, b"sleep\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_screen_w);
        lua_setglobal(L, b"screen_w\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_screen_h);
        lua_setglobal(L, b"screen_h\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_clear);
        lua_setglobal(L, b"clear\0".as_ptr() as *const core::ffi::c_char);

        log::info!("[lua] host API registered");

        // 5. Clear screen before loading app
        let _ = platform.display_clear();

        // 6. Load and execute app.lua from SD card
        //    Read the file via the filesystem. We need to use the SD card
        //    directly since SdPlatform wraps the filesystem — but we have
        //    the raw platform. We'll read from the already-mounted FS that
        //    stage1 left us. However, the current Platform trait doesn't
        //    expose file reading — only raw sector I/O.
        //
        //    For now, we'll load a hardcoded Lua string as a fallback and
        //    log that file loading requires filesystem API integration.
        //
        //    TODO: In a follow-up, add filesystem host API or pass the FS
        //    handle to the runtime so it can load app.lua from SD.

        let app_lua = b"\
function init()\n\
    printAt(10, 10, 'FLASHPOINT LUA RUNTIME')\n\
    printAt(10, 30, 'Touch the screen!')\n\
    printAt(10, 50, 'Buttons: UP DOWN LEFT RIGHT SELECT')\n\
end\n\
\n\
function on_event(evt)\n\
    if evt == 'select' then\n\
        printAt(10, 120, 'SELECT PRESSED!')\n\
    elseif evt == 'up' then\n\
        printAt(10, 120, 'UP              ')\n\
    elseif evt == 'down' then\n\
        printAt(10, 120, 'DOWN            ')\n\
    elseif evt == 'left' then\n\
        printAt(10, 120, 'LEFT            ')\n\
    elseif evt == 'right' then\n\
        printAt(10, 120, 'RIGHT           ')\n\
    elseif evt == 'back' then\n\
        printAt(10, 120, 'BACK            ')\n\
    end\n\
end\n\
";

        log::info!("[lua] loading embedded test script ({} bytes)", app_lua.len());

        let rc = luaL_loadbuffer(
            L,
            app_lua.as_ptr() as *const core::ffi::c_char,
            app_lua.len(),
            b"app.lua\0".as_ptr() as *const core::ffi::c_char,
        );
        if rc != LUA_OK {
            let err = pop_str(L).unwrap_or_else(|| "unknown error".into());
            log::error!("[lua] load error: {}", err);
            crate::runtime::protocol::handler_loop(platform);
        }

        // Execute the top-level script (defines init/on_event)
        let rc = lua_pcall(L, 0, LUA_MULTRET, 0);
        if rc != LUA_OK {
            let err = pop_str(L).unwrap_or_else(|| "unknown error".into());
            log::error!("[lua] exec error: {}", err);
            crate::runtime::protocol::handler_loop(platform);
        }

        log::info!("[lua] script loaded successfully");

        // 7. Call init() if it exists
        lua_getglobal(L, b"init\0".as_ptr() as *const core::ffi::c_char);
        if lua_type(L, -1) == LUA_TNIL {
            log::warn!("[lua] no init() function defined");
            lua_settop(L, -2); // pop nil
        } else {
            let rc = lua_pcall(L, 0, 0, 0);
            if rc != LUA_OK {
                let err = pop_str(L).unwrap_or_else(|| "unknown error".into());
                log::error!("[lua] init() error: {}", err);
                // Don't abort — try to continue to event loop
            } else {
                log::info!("[lua] init() completed");
            }
        }

        // 8. Event loop
        log::info!("[lua] entering event loop");
        loop {
            lua_getglobal(L, b"on_event\0".as_ptr() as *const core::ffi::c_char);
            if lua_type(L, -1) == LUA_TNIL {
                log::warn!("[lua] no on_event() function — halting");
                lua_settop(L, -2);
                break;
            }

            // Poll for event
            match platform.poll_event() {
                Some(evt) => {
                    let name = match evt {
                        Event::BtnUp => "up",
                        Event::BtnDown => "down",
                        Event::BtnLeft => "left",
                        Event::BtnRight => "right",
                        Event::BtnSelect => "select",
                        Event::BtnBack => "back",
                        Event::BatteryLow => "battery_low",
                        Event::HibernateWarning => "hibernate",
                    };
                    push_str(L, name);
                    let rc = lua_pcall(L, 1, 0, 0); // on_event(evt)
                    if rc != LUA_OK {
                        let err = pop_str(L).unwrap_or_else(|| "unknown error".into());
                        log::error!("[lua] on_event error: {}", err);
                    }
                }
                None => {
                    lua_settop(L, -2); // pop on_event (nil or function)
                }
            }

            platform.sleep_ms(50);
        }

        // 9. Cleanup (never reached in normal operation)
        log::info!("[lua] shutting down Lua state");
        lua_close(L);
    }

    log::info!("[lua] entering protocol handler");
    crate::runtime::protocol::handler_loop(platform)
}
