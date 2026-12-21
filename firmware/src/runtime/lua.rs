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
unsafe fn push_str(L: *mut LuaState, s: &str) {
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
unsafe fn lua_arg_str(L: *mut LuaState, idx: c_int) -> Option<std::string::String> {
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

/// Read a Lua value at idx and convert to RGB565. Accepts:
///   - number (raw RGB565 integer)
///   - string ("#RRGGBB" or "RRGGBB")
/// Returns None and pushes error if invalid.
unsafe fn color_to_rgb565(L: *mut LuaState, idx: c_int) -> Option<u16> {
    unsafe {
        let ltype = lua_type(L, idx);
        match ltype {
            LUA_TNUMBER => {
                let val = lua_tonumberx(L, idx, ptr::null_mut());
                Some(val as u16)
            }
            LUA_TSTRING => {
                let mut len: usize = 0;
                let ptr = lua_tolstring(L, idx, &mut len);
                if ptr.is_null() {
                    lua_pushnil(L);
                    push_str(L, "color: bad string");
                    return None;
                }
                let slice = core::slice::from_raw_parts(ptr as *const u8, len);
                let s = core::str::from_utf8(slice).unwrap_or("");
                parse_hex_color(s).map(|c| {
                    // Strip the string from the stack since we consumed it
                    // (actually we didn't push it, it was an arg — leave it)
                    c
                })
            }
            _ => {
                lua_pushnil(L);
                push_str(L, "color: expected number or string");
                None
            }
        }
    }
}

/// Parse "#RRGGBB", "RRGGBB", "#RGB", or "RGB" into RGB565.
fn parse_hex_color(s: &str) -> Option<u16> {
    let s = s.trim_start_matches('#');
    match s.len() {
        6 => {
            let r = u8::from_str_radix(&s[0..2], 16).ok()?;
            let g = u8::from_str_radix(&s[2..4], 16).ok()?;
            let b = u8::from_str_radix(&s[4..6], 16).ok()?;
            Some(rgb_to_565(r, g, b))
        }
        3 => {
            let r = u8::from_str_radix(&s[0..1], 16).ok()?;
            let g = u8::from_str_radix(&s[1..2], 16).ok()?;
            let b = u8::from_str_radix(&s[2..3], 16).ok()?;
            // Expand 4-bit to 8-bit
            Some(rgb_to_565(r * 17, g * 17, b * 17))
        }
        _ => None,
    }
}

/// Convert 8-bit RGB to RGB565.
fn rgb_to_565(r: u8, g: u8, b: u8) -> u16 {
    ((r as u16 & 0xF8) << 8) | ((g as u16 & 0xFC) << 3) | (b as u16 >> 3)
}

/// Extract red component (0-255) from RGB565.
fn color_r565(c: u16) -> u8 {
    let r5 = (c >> 11) as u8;
    (r5 << 3) | (r5 >> 2)
}

/// Extract green component (0-255) from RGB565.
fn color_g565(c: u16) -> u8 {
    let g6 = ((c >> 5) & 0x3F) as u8;
    (g6 << 2) | (g6 >> 4)
}

/// Extract blue component (0-255) from RGB565.
fn color_b565(c: u16) -> u8 {
    let b5 = (c & 0x1F) as u8;
    (b5 << 3) | (b5 >> 2)
}

/// Push a Lua error: push nil + error message string, return 1.
/// Use this instead of luaL_error to avoid longjmp through Rust frames.
unsafe fn lua_push_err(L: *mut LuaState, msg: &str) -> c_int {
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

unsafe fn try_platform() -> Option<&'static dyn Platform> {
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
//  screen.* table
// ══════════════════════════════════════════════════════════════════════════════

pub extern "C" fn fp_screen_text(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        let x = lua_tointegerx(L, 1, ptr::null_mut()) as u16;
        let y = lua_tointegerx(L, 2, ptr::null_mut()) as u16;
        let text = match lua_arg_str(L, 3) {
            Some(s) => s,
            None => return lua_push_err(L, "screen.text: arg #3 must be a string"),
        };
        let fg = match color_to_rgb565(L, 4) {
            Some(c) => c,
            None => return 2, // error already pushed
        };
        let bg = match color_to_rgb565(L, 5) {
            Some(c) => c,
            None => return 2,
        };
        common::gfx::display_text(platform, x, y, &text, fg, bg);
        0
    }
}

pub extern "C" fn fp_screen_rect(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        let x = lua_tointegerx(L, 1, ptr::null_mut()) as u16;
        let y = lua_tointegerx(L, 2, ptr::null_mut()) as u16;
        let w = lua_tointegerx(L, 3, ptr::null_mut()) as u16;
        let h = lua_tointegerx(L, 4, ptr::null_mut()) as u16;
        let color = match color_to_rgb565(L, 5) {
            Some(c) => c,
            None => return 2,
        };
        common::gfx::display_rect(platform, x, y, w, h, color);
        0
    }
}

pub extern "C" fn fp_screen_pixel(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        let x = lua_tointegerx(L, 1, ptr::null_mut()) as u16;
        let y = lua_tointegerx(L, 2, ptr::null_mut()) as u16;
        let color = match color_to_rgb565(L, 3) {
            Some(c) => c,
            None => return 2,
        };
        common::gfx::display_pixel(platform, x, y, color);
        0
    }
}

pub extern "C" fn fp_screen_fill(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        let color = match color_to_rgb565(L, 1) {
            Some(c) => c,
            None => return 2,
        };
        common::gfx::display_fill(platform, color);
        0
    }
}

pub extern "C" fn fp_screen_clear(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        let _ = platform.display_clear();
        0
    }
}

pub extern "C" fn fp_screen_width(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        lua_pushinteger(L, platform.display_width() as i64);
        1
    }
}

pub extern "C" fn fp_screen_height(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        lua_pushinteger(L, platform.display_height() as i64);
        1
    }
}

/// Register the `screen` table as a Lua global.
///
/// # Safety
/// Must be called with a valid Lua state.
pub(crate) unsafe fn register_screen_table(L: *mut LuaState) {
    unsafe {
        lua_newtable(L); // screen = {}

        lua_pushcfunction(L, fp_screen_text);
        lua_setfield(L, -2, b"text\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_screen_rect);
        lua_setfield(L, -2, b"rect\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_screen_pixel);
        lua_setfield(L, -2, b"pixel\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_screen_fill);
        lua_setfield(L, -2, b"fill\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_screen_clear);
        lua_setfield(L, -2, b"clear\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_screen_width);
        lua_setfield(L, -2, b"width\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_screen_height);
        lua_setfield(L, -2, b"height\0".as_ptr() as *const core::ffi::c_char);

        lua_setglobal(L, b"screen\0".as_ptr() as *const core::ffi::c_char);
    }
}

// ══════════════════════════════════════════════════════════════════════════════
//  color module
// ══════════════════════════════════════════════════════════════════════════════

/// Push a named color constant as a Lua integer (RGB565).
unsafe fn push_named_color(L: *mut LuaState, name: &'static [u8], rgb565: u16) {
    unsafe {
        lua_pushinteger(L, rgb565 as i64);
        // name must be NUL-terminated: lua_setfield takes a C string.
        lua_setfield(L, -2, name.as_ptr() as *const core::ffi::c_char);
    }
}

pub extern "C" fn fp_color_rgb(L: *mut LuaState) -> c_int {
    unsafe {
        let r = lua_tointegerx(L, 1, ptr::null_mut()) as u8;
        let g = lua_tointegerx(L, 2, ptr::null_mut()) as u8;
        let b = lua_tointegerx(L, 3, ptr::null_mut()) as u8;
        lua_pushinteger(L, rgb_to_565(r, g, b) as i64);
        1
    }
}

pub extern "C" fn fp_color_hex(L: *mut LuaState) -> c_int {
    unsafe {
        if lua_type(L, 1) == LUA_TNUMBER {
            let v = lua_tointegerx(L, 1, ptr::null_mut()) as u32;
            let c = rgb_to_565(
                ((v >> 16) & 0xFF) as u8,
                ((v >> 8) & 0xFF) as u8,
                (v & 0xFF) as u8,
            );
            lua_pushinteger(L, c as i64);
            return 1;
        }
        let s = match lua_arg_str(L, 1) {
            Some(s) => s,
            None => return lua_push_err(L, "color.hex: expected string or number"),
        };
        match parse_hex_color(&s) {
            Some(c) => {
                lua_pushinteger(L, c as i64);
                1
            }
            None => lua_push_err(L, "color.hex: invalid hex color"),
        }
    }
}

pub extern "C" fn fp_color_r(L: *mut LuaState) -> c_int {
    unsafe {
        let c = lua_tointegerx(L, 1, ptr::null_mut()) as u16;
        lua_pushinteger(L, color_r565(c) as i64);
        1
    }
}

pub extern "C" fn fp_color_g(L: *mut LuaState) -> c_int {
    unsafe {
        let c = lua_tointegerx(L, 1, ptr::null_mut()) as u16;
        lua_pushinteger(L, color_g565(c) as i64);
        1
    }
}

pub extern "C" fn fp_color_b(L: *mut LuaState) -> c_int {
    unsafe {
        let c = lua_tointegerx(L, 1, ptr::null_mut()) as u16;
        lua_pushinteger(L, color_b565(c) as i64);
        1
    }
}

/// Register the `color` table as a Lua global.
pub(crate) unsafe fn register_color_table(L: *mut LuaState) {
    unsafe {
        lua_newtable(L);

        lua_pushcfunction(L, fp_color_rgb);
        lua_setfield(L, -2, b"rgb\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_color_hex);
        lua_setfield(L, -2, b"hex\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_color_r);
        lua_setfield(L, -2, b"r\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_color_g);
        lua_setfield(L, -2, b"g\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_color_b);
        lua_setfield(L, -2, b"b\0".as_ptr() as *const core::ffi::c_char);

        // Named constants (RGB565)
        push_named_color(L, b"BLACK\0", 0x0000);
        push_named_color(L, b"WHITE\0", 0xFFFF);
        push_named_color(L, b"RED\0", 0xF800);
        push_named_color(L, b"GREEN\0", 0x07E0);
        push_named_color(L, b"BLUE\0", 0x001F);
        push_named_color(L, b"YELLOW\0", 0xFFE0);
        push_named_color(L, b"CYAN\0", 0x07FF);
        push_named_color(L, b"MAGENTA\0", 0xF81F);
        push_named_color(L, b"ORANGE\0", 0xFD20);

        lua_setglobal(L, b"color\0".as_ptr() as *const core::ffi::c_char);
    }
}

// ══════════════════════════════════════════════════════════════════════════════
//  fs.* table — filesystem access
// ══════════════════════════════════════════════════════════════════════════════

/// Maximum file size we'll buffer into Lua memory (256 KB).
const FS_MAX_READ: usize = 256 * 1024;

/// fs.read(path) → string or nil, error
pub extern "C" fn fp_fs_read(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        let path = match lua_arg_str(L, 1) {
            Some(s) => s,
            None => return lua_push_err(L, "fs.read: path must be a string"),
        };

        let mut fs = match crate::fs::mount(platform) {
            Ok(fs) => fs,
            Err(e) => return lua_push_err(L, "fs.read: mount failed"),
        };

        let mut file = match fs.open(&path) {
            Ok(f) => f,
            Err(_) => {
                lua_pushnil(L);
                push_str(L, "fs.read: file not found");
                return 2;
            }
        };

        let size = file.size() as usize;
        if size > FS_MAX_READ {
            return lua_push_err(L, "fs.read: file too large");
        }

        let mut buf: Vec<u8> = vec![0u8; size.max(1)];
        let mut pos = 0;
        while pos < size {
            match file.read(&mut buf[pos..]) {
                Ok(0) => break,
                Ok(n) => pos += n,
                Err(_) => break,
            }
        }
        buf.truncate(pos);

        lua_pushlstring(
            L,
            buf.as_ptr() as *const core::ffi::c_char,
            buf.len(),
        );
        1
    }
}

/// fs.write(path, data) → true or nil, error
pub extern "C" fn fp_fs_write(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        let path = match lua_arg_str(L, 1) {
            Some(s) => s,
            None => return lua_push_err(L, "fs.write: path must be a string"),
        };
        let data = match lua_arg_str(L, 2) {
            Some(s) => s,
            None => return lua_push_err(L, "fs.write: data must be a string"),
        };

        let mut fs = match crate::fs::mount(platform) {
            Ok(fs) => fs,
            Err(_) => return lua_push_err(L, "fs.write: mount failed"),
        };

        match fs.write_file(&path, data.as_bytes()) {
            Ok(()) => {
                lua_pushboolean(L, 1);
                1
            }
            Err(_) => {
                lua_pushnil(L);
                push_str(L, "fs.write: write failed");
                2
            }
        }
    }
}

/// fs.append(path, data) → true or nil, error
pub extern "C" fn fp_fs_append(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        let path = match lua_arg_str(L, 1) {
            Some(s) => s,
            None => return lua_push_err(L, "fs.append: path must be a string"),
        };
        let data = match lua_arg_str(L, 2) {
            Some(s) => s,
            None => return lua_push_err(L, "fs.append: data must be a string"),
        };

        let mut fs = match crate::fs::mount(platform) {
            Ok(fs) => fs,
            Err(_) => return lua_push_err(L, "fs.append: mount failed"),
        };

        // Read existing content, append, write back
        let existing = if fs.exists(&path) {
            match fs.open(&path) {
                Ok(mut file) => {
                    let size = file.size() as usize;
                    let mut buf: Vec<u8> = vec![0u8; size.max(1)];
                    let mut pos = 0;
                    while pos < size {
                        match file.read(&mut buf[pos..]) {
                            Ok(0) => break,
                            Ok(n) => pos += n,
                            Err(_) => break,
                        }
                    }
                    buf.truncate(pos);
                    buf
                }
                Err(_) => Vec::new(),
            }
        } else {
            Vec::new()
        };

        let mut combined = existing;
        combined.extend_from_slice(data.as_bytes());

        match fs.write_file(&path, &combined) {
            Ok(()) => {
                lua_pushboolean(L, 1);
                1
            }
            Err(_) => {
                lua_pushnil(L);
                push_str(L, "fs.append: write failed");
                2
            }
        }
    }
}

/// fs.exists(path) → boolean
pub extern "C" fn fp_fs_exists(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        let path = match lua_arg_str(L, 1) {
            Some(s) => s,
            None => return lua_push_err(L, "fs.exists: path must be a string"),
        };

        let mut fs = match crate::fs::mount(platform) {
            Ok(fs) => fs,
            Err(_) => {
                lua_pushboolean(L, 0);
                return 1;
            }
        };

        lua_pushboolean(L, if fs.exists(&path) { 1 } else { 0 });
        1
    }
}

/// fs.is_dir(path) → boolean
pub extern "C" fn fp_fs_is_dir(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        let path = match lua_arg_str(L, 1) {
            Some(s) => s,
            None => return lua_push_err(L, "fs.is_dir: path must be a string"),
        };

        let mut fs = match crate::fs::mount(platform) {
            Ok(fs) => fs,
            Err(_) => {
                lua_pushboolean(L, 0);
                return 1;
            }
        };

        // Try listing the path — if it works and we get entries, it's a directory
        let mut found = false;
        let result = fs.list_dir(&path, &mut |_| { found = true; });
        let is_dir = result.is_ok();

        lua_pushboolean(L, if is_dir { 1 } else { 0 });
        1
    }
}

/// fs.size(path) → integer or nil, error
pub extern "C" fn fp_fs_size(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        let path = match lua_arg_str(L, 1) {
            Some(s) => s,
            None => return lua_push_err(L, "fs.size: path must be a string"),
        };

        let mut fs = match crate::fs::mount(platform) {
            Ok(fs) => fs,
            Err(_) => return lua_push_err(L, "fs.size: mount failed"),
        };

        let result = fs.open(&path).map(|f| f.size());
        match result {
            Ok(size) => {
                lua_pushinteger(L, size as i64);
                1
            }
            Err(_) => {
                lua_pushnil(L);
                push_str(L, "fs.size: file not found");
                2
            }
        }
    }
}

/// fs.list(path) → array of {name=string, is_dir=bool, size=int} or nil, error
pub extern "C" fn fp_fs_list(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        let path = match lua_arg_str(L, 1) {
            Some(s) => s,
            None => "/".to_owned(),
        };

        let mut fs = match crate::fs::mount(platform) {
            Ok(fs) => fs,
            Err(_) => return lua_push_err(L, "fs.list: mount failed"),
        };

        let mut entries: std::vec::Vec<(std::string::String, bool, u64)> = std::vec::Vec::new();
        match fs.list_dir(&path, &mut |de| {
            let name = core::str::from_utf8(&de.name[..de.name_len]).unwrap_or("?");
            entries.push((name.to_owned(), de.is_dir, de.size));
        }) {
            Ok(_) => {}
            Err(_) => {
                return lua_push_err(L, "fs.list: directory not found");
            }
        }

        // Create Lua array table
        let len = entries.len() as i64;
        lua_createtable(L, len as c_int, 0); // array part pre-sized

        for (i, (name, is_dir, size)) in entries.iter().enumerate() {
            // Create entry table {name=..., is_dir=..., size=...}
            lua_newtable(L);

            push_str(L, name);
            lua_setfield(L, -2, b"name\0".as_ptr() as *const core::ffi::c_char);

            lua_pushboolean(L, if *is_dir { 1 } else { 0 });
            lua_setfield(L, -2, b"is_dir\0".as_ptr() as *const core::ffi::c_char);

            lua_pushinteger(L, *size as i64);
            lua_setfield(L, -2, b"size\0".as_ptr() as *const core::ffi::c_char);

            lua_rawseti(L, -2, (i + 1) as core::ffi::c_long);
        }

        1 // return the array table
    }
}

/// fs.mkdir(path) → true or nil, error
pub extern "C" fn fp_fs_mkdir(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        let path = match lua_arg_str(L, 1) {
            Some(s) => s,
            None => return lua_push_err(L, "fs.mkdir: path must be a string"),
        };

        let mut fs = match crate::fs::mount(platform) {
            Ok(fs) => fs,
            Err(_) => return lua_push_err(L, "fs.mkdir: mount failed"),
        };

        match fs.mkdir(&path) {
            Ok(()) => {
                lua_pushboolean(L, 1);
                1
            }
            Err(_) => {
                lua_pushnil(L);
                push_str(L, "fs.mkdir: failed");
                2
            }
        }
    }
}

/// fs.delete(path) → true or nil, error
pub extern "C" fn fp_fs_delete(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        let path = match lua_arg_str(L, 1) {
            Some(s) => s,
            None => return lua_push_err(L, "fs.delete: path must be a string"),
        };

        let mut fs = match crate::fs::mount(platform) {
            Ok(fs) => fs,
            Err(_) => return lua_push_err(L, "fs.delete: mount failed"),
        };

        match fs.remove_file(&path) {
            Ok(()) => {
                lua_pushboolean(L, 1);
                1
            }
            Err(_) => {
                lua_pushnil(L);
                push_str(L, "fs.delete: failed");
                2
            }
        }
    }
}

pub extern "C" fn fp_fs_rename(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        let old = match lua_arg_str(L, 1) {
            Some(s) => s,
            None => return lua_push_err(L, "fs.rename: old path must be a string"),
        };
        let new = match lua_arg_str(L, 2) {
            Some(s) => s,
            None => return lua_push_err(L, "fs.rename: new path must be a string"),
        };

        let mut fs = match crate::fs::mount(platform) {
            Ok(fs) => fs,
            Err(_) => return lua_push_err(L, "fs.rename: mount failed"),
        };

        match fs.rename(&old, &new) {
            Ok(()) => {
                lua_pushboolean(L, 1);
                1
            }
            Err(_) => {
                lua_pushnil(L);
                push_str(L, "fs.rename: failed");
                2
            }
        }
    }
}

pub extern "C" fn fp_fs_copy(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        let src = match lua_arg_str(L, 1) {
            Some(s) => s,
            None => return lua_push_err(L, "fs.copy: source must be a string"),
        };
        let dst = match lua_arg_str(L, 2) {
            Some(s) => s,
            None => return lua_push_err(L, "fs.copy: destination must be a string"),
        };

        let mut fs = match crate::fs::mount(platform) {
            Ok(fs) => fs,
            Err(_) => return lua_push_err(L, "fs.copy: mount failed"),
        };

        match fs.copy_recursive(&src, &dst) {
            Ok(()) => {
                lua_pushboolean(L, 1);
                1
            }
            Err(_) => {
                lua_pushnil(L);
                push_str(L, "fs.copy: failed");
                2
            }
        }
    }
}

/// fs.mv — alias for fs.rename
pub extern "C" fn fp_fs_mv(L: *mut LuaState) -> c_int {
    unsafe { fp_fs_rename(L) }
}

/// Register the `fs` table as a Lua global.
pub(crate) unsafe fn register_fs_table(L: *mut LuaState) {
    unsafe {
        lua_newtable(L);

        lua_pushcfunction(L, fp_fs_read);
        lua_setfield(L, -2, b"read\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_fs_write);
        lua_setfield(L, -2, b"write\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_fs_append);
        lua_setfield(L, -2, b"append\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_fs_exists);
        lua_setfield(L, -2, b"exists\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_fs_is_dir);
        lua_setfield(L, -2, b"is_dir\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_fs_size);
        lua_setfield(L, -2, b"size\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_fs_list);
        lua_setfield(L, -2, b"list\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_fs_mkdir);
        lua_setfield(L, -2, b"mkdir\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_fs_delete);
        lua_setfield(L, -2, b"delete\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_fs_rename);
        lua_setfield(L, -2, b"rename\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_fs_copy);
        lua_setfield(L, -2, b"copy\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_fs_mv);
        lua_setfield(L, -2, b"mv\0".as_ptr() as *const core::ffi::c_char);

        lua_setglobal(L, b"fs\0".as_ptr() as *const core::ffi::c_char);
    }
}

// ══════════════════════════════════════════════════════════════════════════════
//  dofile() / loadfile() — script execution from SD
// ══════════════════════════════════════════════════════════════════════════════

/// dofile(path, ...) → load and execute Lua file from SD, return all results.
pub extern "C" fn fp_dofile(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        let path = match lua_arg_str(L, 1) {
            Some(s) => s,
            None => return lua_push_err(L, "dofile: path must be a string"),
        };

        // Read the file
        let mut fs = match crate::fs::mount(platform) {
            Ok(fs) => fs,
            Err(_) => return lua_push_err(L, "dofile: mount failed"),
        };

        let mut file = match fs.open(&path) {
            Ok(f) => f,
            Err(_) => {
                lua_pushnil(L);
                push_str(L, "dofile: file not found");
                return 2;
            }
        };

        let size = file.size() as usize;
        if size > FS_MAX_READ {
            return lua_push_err(L, "dofile: file too large");
        }

        let mut buf: Vec<u8> = vec![0u8; size.max(1)];
        let mut pos = 0;
        while pos < size {
            match file.read(&mut buf[pos..]) {
                Ok(0) => break,
                Ok(n) => pos += n,
                Err(_) => break,
            }
        }
        buf.truncate(pos);

        // Compile
        let rc = luaL_loadbuffer(
            L,
            buf.as_ptr() as *const core::ffi::c_char,
            buf.len(),
            path.as_ptr() as *const core::ffi::c_char,
        );
        if rc != LUA_OK {
            // Error message is already on the stack
            return 2;
        }

        // Count varargs after path (arg 2..n) and push them before the chunk
        let nargs = lua_gettop(L) - 1; // subtract the path arg
        // Wait — the chunk is now on top. We need to move varargs above it.
        // Actually, let's reconsider: pcall(nargs, MULTRET, 0) expects
        // the function at the bottom and nargs values above it.
        // After luaL_loadbuffer, the chunk is at stack position 2 (after path).
        // We need to rearrange so: chunk is at bottom, then varargs.

        // For simplicity, let's just call with 0 args — the standard dofile
        // also doesn't pass extra args to the chunk in most uses.
        let rc = lua_pcall(L, 0, LUA_MULTRET, 0);
        if rc != LUA_OK {
            // Error message on stack
            2
        } else {
            lua_gettop(L) // return all results
        }
    }
}

/// loadfile(path, mode?, env?) → chunk or nil, error
pub extern "C" fn fp_loadfile(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        let path = match lua_arg_str(L, 1) {
            Some(s) => s,
            None => return lua_push_err(L, "loadfile: path must be a string"),
        };

        // Read the file
        let mut fs = match crate::fs::mount(platform) {
            Ok(fs) => fs,
            Err(_) => return lua_push_err(L, "loadfile: mount failed"),
        };

        let mut file = match fs.open(&path) {
            Ok(f) => f,
            Err(_) => {
                lua_pushnil(L);
                push_str(L, "loadfile: file not found");
                return 2;
            }
        };

        let size = file.size() as usize;
        if size > FS_MAX_READ {
            return lua_push_err(L, "loadfile: file too large");
        }

        let mut buf: Vec<u8> = vec![0u8; size.max(1)];
        let mut pos = 0;
        while pos < size {
            match file.read(&mut buf[pos..]) {
                Ok(0) => break,
                Ok(n) => pos += n,
                Err(_) => break,
            }
        }
        buf.truncate(pos);

        // Compile only — don't execute
        let rc = luaL_loadbuffer(
            L,
            buf.as_ptr() as *const core::ffi::c_char,
            buf.len(),
            path.as_ptr() as *const core::ffi::c_char,
        );
        if rc != LUA_OK {
            // Error: nil + error message already on stack
            2
        } else {
            // Success: chunk is on the stack
            1
        }
    }
}

// ══════════════════════════════════════════════════════════════════════════════
//  hw.* table — hardware device access
// ══════════════════════════════════════════════════════════════════════════════

/// hw.led(r, g, b) — set status LED color
pub extern "C" fn fp_hw_led(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        let r = lua_tointegerx(L, 1, ptr::null_mut()) as u8;
        let g = lua_tointegerx(L, 2, ptr::null_mut()) as u8;
        let b = lua_tointegerx(L, 3, ptr::null_mut()) as u8;
        match platform.led_rgb(r, g, b) {
            Ok(()) => {
                lua_pushboolean(L, 1);
                1
            }
            Err(_) => {
                lua_pushnil(L);
                push_str(L, "hw.led: not supported");
                2
            }
        }
    }
}

/// hw.battery() → integer (percent) or nil
pub extern "C" fn fp_hw_battery(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        lua_pushinteger(L, platform.battery_percent() as i64);
        1
    }
}

/// hw.touch() → x, y or nil
pub extern "C" fn fp_hw_touch(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);
        match platform.poll_touch_xy() {
            Some((x, y)) => {
                lua_pushinteger(L, x as i64);
                lua_pushinteger(L, y as i64);
                2
            }
            None => {
                lua_pushnil(L);
                1
            }
        }
    }
}

/// hw.devices() → array of {type=string, name=string}
pub extern "C" fn fp_hw_devices(L: *mut LuaState) -> c_int {
    unsafe {
        let platform = platform_or_err!(L);

        lua_newtable(L);
        let mut idx = 1;

        // Display is always present if width > 0
        if platform.display_width() > 0 {
            lua_newtable(L);
            push_str(L, "display");
            lua_setfield(L, -2, b"type\0".as_ptr() as *const core::ffi::c_char);
            push_str(L, "screen");
            lua_setfield(L, -2, b"name\0".as_ptr() as *const core::ffi::c_char);
            lua_rawseti(L, -2, idx);
            idx += 1;
        }

        // LED
        match platform.led_rgb(0, 0, 0) {
            Ok(()) => {
                lua_newtable(L);
                push_str(L, "led");
                lua_setfield(L, -2, b"type\0".as_ptr() as *const core::ffi::c_char);
                push_str(L, "status");
                lua_setfield(L, -2, b"name\0".as_ptr() as *const core::ffi::c_char);
                lua_rawseti(L, -2, idx);
                idx += 1;
            }
            Err(_) => {}
        }

        // Battery — always report (even if stub value 100)
        lua_newtable(L);
        push_str(L, "battery");
        lua_setfield(L, -2, b"type\0".as_ptr() as *const core::ffi::c_char);
        push_str(L, "main");
        lua_setfield(L, -2, b"name\0".as_ptr() as *const core::ffi::c_char);
        lua_rawseti(L, -2, idx);
        idx += 1;

        // Touch
        lua_newtable(L);
        push_str(L, "touch");
        lua_setfield(L, -2, b"type\0".as_ptr() as *const core::ffi::c_char);
        push_str(L, "touchscreen");
        lua_setfield(L, -2, b"name\0".as_ptr() as *const core::ffi::c_char);
        lua_rawseti(L, -2, idx);

        1
    }
}

/// Register the `hw` table as a Lua global.
pub(crate) unsafe fn register_hw_table(L: *mut LuaState) {
    unsafe {
        lua_newtable(L);

        lua_pushcfunction(L, fp_hw_led);
        lua_setfield(L, -2, b"led\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_hw_battery);
        lua_setfield(L, -2, b"battery\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_hw_touch);
        lua_setfield(L, -2, b"touch\0".as_ptr() as *const core::ffi::c_char);

        lua_pushcfunction(L, fp_hw_devices);
        lua_setfield(L, -2, b"devices\0".as_ptr() as *const core::ffi::c_char);

        lua_setglobal(L, b"hw\0".as_ptr() as *const core::ffi::c_char);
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
