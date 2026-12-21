//! Flashpoint Lua 5.4 runtime — host API functions and table registration.
//!
//! Host API globals:
//!   - `event()`, `sleep(ms)` — input and timing (flat globals)
//!   - `screen.*` — display primitives (text, rect, pixel, fill, clear, width, height)
//!   - `color` — color construction and named constants
//!   - `fs.*` — filesystem read/write, directory operations
//!   - `hw.*` — hardware device access (LED, battery, touch, display)
//!   - `dofile(path)`, `loadfile(path)` — script execution from SD card
//!
//! Standard Lua `print` (UART only) is provided by `luaL_openlibs`.

#![allow(non_snake_case, dead_code, unused_variables)]

use crate::runtime::lua_ffi;

use core::ffi::c_int;
use core::ptr;

use common::{Event, Platform};

use lua_ffi::*;

// ── Helpers ─────────────────────────────────────────────────────────────────

/// Push a Rust string as a Lua string onto the stack.
pub(super) unsafe fn push_str(L: *mut LuaState, s: &str) {
    unsafe {
        // Rust &str is not NUL-terminated; lua_pushstring would read past
        // the end into adjacent rodata (observed: fs.read returning
        // size+6 bytes, error strings concatenating their neighbours).
        lua_pushlstring(L, s.as_ptr() as *const core::ffi::c_char, s.len());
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
        Some(core::str::from_utf8(slice).unwrap_or("").to_owned())
    }
}

/// Read a string argument from the Lua stack at the given 1-based index.
/// Returns None if not a string.
pub(super) unsafe fn lua_arg_str(L: *mut LuaState, idx: c_int) -> Option<std::string::String> {
    unsafe {
        let mut len: usize = 0;
        let ptr = lua_tolstring(L, idx, &mut len);
        if ptr.is_null() {
            return None;
        }
        let slice = core::slice::from_raw_parts(ptr as *const u8, len);
        Some(core::str::from_utf8(slice).unwrap_or("").to_owned())
    }
}

/// Push a Lua error: push nil + error message string, return 1.
/// Use this instead of luaL_error to avoid longjmp through Rust frames.
pub(super) unsafe fn lua_push_err(L: *mut LuaState, msg: &str) -> c_int {
    unsafe {
        lua_pushnil(L);
        push_str(L, msg);
    }
    2
}

// ── Static Platform pointer ─────────────────────────────────────────────────

static mut PLATFORM: Option<&'static dyn Platform> = None;

pub(crate) unsafe fn set_platform(platform: &dyn Platform) {
    unsafe {
        PLATFORM = Some(core::mem::transmute::<&dyn Platform, &'static dyn Platform>(platform));
    }
}

pub(super) unsafe fn try_platform() -> Option<&'static dyn Platform> {
    unsafe { PLATFORM }
}

macro_rules! platform_or_err {
    ($L:expr) => {
        match unsafe { try_platform() } {
            Some(p) => p,
            None => {
                unsafe {
                    lua_pushnil($L);
                    push_str($L, "platform not initialized");
                }
                return 2;
            }
        }
    };
}

mod color;
mod fs;
mod hw;
mod screen;
mod script;

pub(crate) use color::register_color_table;
pub(crate) use fs::register_fs_table;
pub(crate) use hw::register_hw_table;
pub(crate) use screen::register_screen_table;

pub use color::{fp_color_b, fp_color_g, fp_color_hex, fp_color_r, fp_color_rgb};
pub use fs::{
    fp_fs_append, fp_fs_copy, fp_fs_delete, fp_fs_exists, fp_fs_is_dir, fp_fs_list, fp_fs_mkdir,
    fp_fs_mv, fp_fs_read, fp_fs_rename, fp_fs_size, fp_fs_write,
};
pub use hw::{fp_hw_battery, fp_hw_devices, fp_hw_led, fp_hw_touch};
pub use screen::{
    fp_screen_clear, fp_screen_fill, fp_screen_height, fp_screen_pixel, fp_screen_rect,
    fp_screen_text, fp_screen_width,
};
pub use script::{fp_dofile, fp_loadfile};

// ── Host API: event() ───────────────────────────────────────────────────────

pub extern "C" fn fp_event(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);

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
                1
            }
            None => {
                lua_pushnil(L);
                1
            }
        }
    }
}

// ── Host API: sleep(ms) ─────────────────────────────────────────────────────

pub extern "C" fn fp_sleep(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        let ms = lua_tointegerx(L, 1, ptr::null_mut()) as u32;
        platform.sleep_ms(ms);
        0
    }
}

// ══════════════════════════════════════════════════════════════════════════════
//  Runtime entry point
// ══════════════════════════════════════════════════════════════════════════════

/// Boot the Lua runtime. Defines host API globals, loads and executes
/// `app.lua` from the SD card root, then enters the event loop.
///
/// This function never returns.
pub fn boot(platform: &dyn Platform) -> ! {
    log::info!("[lua] starting Lua runtime");

    unsafe {
        // 0. Set the static platform reference
        set_platform(platform);

        // 1. Create Lua state
        let L = luaL_newstate();
        if L.is_null() {
            log::error!("[lua] luaL_newstate returned null");
            crate::runtime::protocol::handler_loop(platform);
        }

        // 2. Open standard libraries (includes print → UART only)
        luaL_openlibs(L);

        // 3. Register host API tables and globals
        lua_pushcfunction(L, fp_event);
        lua_setglobal(L, b"event\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_sleep);
        lua_setglobal(L, b"sleep\0".as_ptr() as *const core::ffi::c_char);

        register_screen_table(L);
        register_color_table(L);
        register_fs_table(L);
        register_hw_table(L);

        // dofile / loadfile as globals
        lua_pushcfunction(L, fp_dofile);
        lua_setglobal(L, b"dofile\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_loadfile);
        lua_setglobal(L, b"loadfile\0".as_ptr() as *const core::ffi::c_char);

        log::info!("[lua] host API registered");

        // 4. Clear screen
        let _ = platform.display_clear();

        // 5. Load and execute app.lua from SD card
        let app_lua = b"\
function init()\n\
    screen.text(10, 10, 'FLASHPOINT LUA RUNTIME', color.WHITE, color.BLACK)\n\
    screen.text(10, 30, 'Type dofile() to load scripts', color.WHITE, color.BLACK)\n\
end\n\
\n\
function on_event(evt)\n\
    if evt == 'select' then\n\
        screen.text(10, 120, 'SELECT PRESSED!', color.GREEN, color.BLACK)\n\
    elseif evt == 'back' then\n\
        screen.text(10, 120, 'BACK PRESSED! ', color.RED, color.BLACK)\n\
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

        let rc = lua_pcall(L, 0, LUA_MULTRET, 0);
        if rc != LUA_OK {
            let err = pop_str(L).unwrap_or_else(|| "unknown error".into());
            log::error!("[lua] exec error: {}", err);
            crate::runtime::protocol::handler_loop(platform);
        }

        log::info!("[lua] script loaded successfully");

        // 6. Call init() if it exists
        lua_getglobal(L, b"init\0".as_ptr() as *const core::ffi::c_char);
        if lua_type(L, -1) == LUA_TNIL {
            log::warn!("[lua] no init() function defined");
            lua_settop(L, -2);
        } else {
            let rc = lua_pcall(L, 0, 0, 0);
            if rc != LUA_OK {
                let err = pop_str(L).unwrap_or_else(|| "unknown error".into());
                log::error!("[lua] init() error: {}", err);
            } else {
                log::info!("[lua] init() completed");
            }
        }

        // 7. Event loop
        log::info!("[lua] entering event loop");
        loop {
            lua_getglobal(L, b"on_event\0".as_ptr() as *const core::ffi::c_char);
            if lua_type(L, -1) == LUA_TNIL {
                log::warn!("[lua] no on_event() function — halting");
                lua_settop(L, -2);
                break;
            }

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
                    let rc = lua_pcall(L, 1, 0, 0);
                    if rc != LUA_OK {
                        let err = pop_str(L).unwrap_or_else(|| "unknown error".into());
                        log::error!("[lua] on_event error: {}", err);
                    }
                }
                None => {
                    lua_settop(L, -2);
                }
            }

            platform.sleep_ms(50);
        }

        // 8. Cleanup (never reached in normal operation)
        log::info!("[lua] shutting down Lua state");
        lua_close(L);
    }

    log::info!("[lua] entering protocol handler");
    crate::runtime::protocol::handler_loop(platform)
}
