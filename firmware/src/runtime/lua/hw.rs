//! `hw.*` table — hardware device access.

use core::ffi::c_int;
use core::ptr;

use crate::runtime::lua_ffi::*;

use super::{push_str, try_platform};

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
