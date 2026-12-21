//! `color` table — color construction, named constants, and RGB565 helpers.

use core::ffi::c_int;
use core::ptr;

use crate::runtime::lua_ffi::*;

use super::{lua_arg_str, lua_push_err, push_str};

/// Read a Lua value at idx and convert to RGB565. Accepts:
///   - number (raw RGB565 integer)
///   - string ("#RRGGBB" or "RRGGBB")
/// Returns None and pushes error if invalid.
pub(super) unsafe fn color_to_rgb565(L: *mut LuaState, idx: c_int) -> Option<u16> {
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
