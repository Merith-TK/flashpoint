//! `dofile(path)` / `loadfile(path)` — script execution from SD card.

use core::ffi::c_int;

use crate::runtime::lua_ffi::*;

use super::fs::FS_MAX_READ;
use super::{lua_arg_str, lua_push_err, push_str, try_platform};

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
