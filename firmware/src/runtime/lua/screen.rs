//! `screen.*` table — display primitives.

use core::ffi::c_int;
use core::ptr;

use crate::runtime::lua_ffi::*;

use super::color::color_to_rgb565;
use super::{lua_arg_str, lua_push_err, push_str, try_platform};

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
