//! `fs.*` table — filesystem access.

use core::ffi::c_int;

use crate::runtime::lua_ffi::*;

use super::{lua_arg_str, lua_push_err, push_str, try_platform};

// ══════════════════════════════════════════════════════════════════════════════
//  fs.* table — filesystem access
// ══════════════════════════════════════════════════════════════════════════════

/// Maximum file size we'll buffer into Lua memory (256 KB).
pub(super) const FS_MAX_READ: usize = 256 * 1024;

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
