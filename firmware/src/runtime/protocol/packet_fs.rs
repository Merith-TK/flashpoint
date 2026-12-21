//! Binary packet protocol: filesystem and Lua-exec handlers.

use common::Platform;
use std::string::String;
use std::vec::Vec;

use super::lua::pop_lua_string;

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

pub(super) fn handle_fs_write(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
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

pub(super) fn handle_fs_write_chunk(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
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

pub(super) fn handle_fs_write_done(_platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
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

pub(super) fn handle_fs_mkdir(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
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

pub(super) fn handle_fs_remove(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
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

pub(super) fn handle_fs_rename(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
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

pub(super) fn handle_fs_copy(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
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

pub(super) fn handle_fs_lua_exec(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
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
