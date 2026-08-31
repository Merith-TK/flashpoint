/// Flashpoint UART protocol handler — device side.
///
/// Runs in recovery mode or as the Lua REPL backend.  Reads packets from
/// UART, dispatches to command handlers, sends responses.

mod framing;

use common::{Cmd, Platform, PROTOCOL_VERSION};
use framing::{Parser, Packet};
use std::string::String;
use std::vec::Vec;

// ─── Version string ─────────────────────────────────────────────────────────

/// Firmware version — bump this on protocol-affecting changes.
const FW_VERSION: &str = env!("CARGO_PKG_VERSION");

// ─── Public entry point ─────────────────────────────────────────────────────

/// Enter the protocol handler loop.  Never returns.
///
/// Called from recovery or from the Lua boot mode.  Reads packets from
/// UART0, dispatches to handlers, sends responses.
pub fn handler_loop(platform: &dyn Platform) -> ! {
    log::info!("[protocol] entering handler loop");

    // Send a version banner so the host knows we're here
    send_version_banner(platform);

    let mut parser = Parser::new();
    // Static buffer for RX payload and TX encoded packet — avoid large stack
    // allocations.  `handler_loop` never returns so statics are safe here.
    static mut RX_PAYLOAD: [u8; common::MAX_PAYLOAD] = [0u8; common::MAX_PAYLOAD];
    static mut TX_BUF: [u8; common::MAX_PACKET] = [0u8; common::MAX_PACKET];

    loop {
        // Poll for a byte from UART
        let byte = match platform.uart_poll_byte() {
            Some(b) => b,
            None => {
                // No byte available — sleep briefly to avoid busy-spinning
                platform.sleep_ms(1);
                continue;
            }
        };

        // Feed byte into the packet parser, writing payload into the static buffer
        if let Some((cmd, payload_len)) = parser.feed_into(byte, unsafe { &mut RX_PAYLOAD }) {
            log::debug!("[protocol] rx cmd={:02X} len={}", cmd as u8, payload_len);

            // Build a lightweight Packet (heap-allocated payload, ~32 bytes on stack)
            let payload = &unsafe { &RX_PAYLOAD }[..payload_len];
            let pkt = framing::Packet::with_payload(cmd, payload);

            // Dispatch and encode response into the static TX buffer
            let response = dispatch(platform, &pkt);
            let len = response.encode(unsafe { &mut TX_BUF });
            if len > 0 {
                platform.uart_write_bytes(unsafe { &TX_BUF[..len] });
            }
        }
    }
}

// ─── Dispatch ───────────────────────────────────────────────────────────────

fn dispatch(platform: &dyn Platform, pkt: &Packet) -> Packet {
    match pkt.cmd {
        // ── System ──
        Cmd::Version => handle_version(platform),
        Cmd::Reboot => handle_reboot(platform, pkt),
        Cmd::Ping => framing::ok(),

        // ── Filesystem ──
        Cmd::FsList => handle_fs_list(platform, pkt),
        Cmd::FsStat => handle_fs_stat(platform, pkt),
        Cmd::FsRead => handle_fs_read(platform, pkt),
        Cmd::FsWrite => handle_fs_write(platform, pkt),
        Cmd::FsWriteChunk => handle_fs_write_chunk(platform, pkt),
        Cmd::FsWriteDone => handle_fs_write_done(platform, pkt),
        Cmd::FsMkdir => handle_fs_mkdir(platform, pkt),
        Cmd::FsRemove => handle_fs_remove(platform, pkt),

        // ── Display ──
        Cmd::DispClear => handle_disp_clear(platform),
        Cmd::DispText => handle_disp_text(platform, pkt),
        Cmd::DispSize => handle_disp_size(platform),
        Cmd::DispStatus => handle_disp_status(platform, pkt),

        // ── Lua ──
        Cmd::LuaPing => handle_lua_ping(platform),
        Cmd::LuaEval => handle_lua_eval(platform, pkt),
        Cmd::LuaReset => handle_lua_reset(platform),
        Cmd::LuaEvent => handle_lua_event(platform),

        // ── Responses (shouldn't come from host) ──
        Cmd::Ok | Cmd::Err | Cmd::Data | Cmd::Nack => {
            framing::err(0x01, "unexpected response from host")
        }

        // ── Unknown ──
        _ => framing::err(0x01, "unknown command"),
    }
}

// ─── System commands ────────────────────────────────────────────────────────

fn handle_version(_platform: &dyn Platform) -> Packet {
    // Payload: protocol_version(u32 LE) + fw_version(str) + board(str)
    let mut payload = [0u8; 256];
    let mut pos = 0;

    // Protocol version
    let pv = PROTOCOL_VERSION.to_le_bytes();
    payload[pos..pos + 4].copy_from_slice(&pv);
    pos += 4;

    // Firmware version string
    let fw = FW_VERSION.as_bytes();
    let fw_len = fw.len().min(31);
    payload[pos] = fw_len as u8;
    pos += 1;
    payload[pos..pos + fw_len].copy_from_slice(&fw[..fw_len]);
    pos += fw_len;

    // Board name (compile-time)
    #[cfg(feature = "board-cyd")]
    let board = b"esp32-cyd";
    #[cfg(feature = "board-qemu")]
    let board = b"qemu-esp32";
    #[cfg(not(any(feature = "board-cyd", feature = "board-qemu")))]
    let board = b"unknown";

    let blen = board.len().min(31);
    payload[pos] = blen as u8;
    pos += 1;
    payload[pos..pos + blen].copy_from_slice(&board[..blen]);
    pos += blen;

    framing::ok_with(&payload[..pos])
}

fn handle_reboot(platform: &dyn Platform, pkt: &Packet) -> Packet {
    let flag = if pkt.payload_len() > 0 { pkt.payload()[0] } else { 0 };

    // Send OK before rebooting (host needs to see it).
    // Use a small stack buffer — the OK packet is tiny.
    let resp = framing::ok();
    let mut small_buf = [0u8; 16];
    let len = resp.encode(&mut small_buf);
    platform.uart_write_bytes(&small_buf[..len]);

    // Give the UART time to drain
    platform.sleep_ms(50);

    if flag == 1 {
        // Reboot to recovery — set NVS flags and reboot
        log::info!("[protocol] rebooting to recovery (protocol mode)");
        let _ = platform.nvs_write(common::NVS_NS_BOOT, common::NVS_KEY_BOOT_MODE, common::BOOT_MODE_LUA.as_bytes());
        let _ = platform.nvs_write(common::NVS_NS_BOOT, common::NVS_KEY_FORCE_PROTOCOL, b"1");
    } else {
        log::info!("[protocol] rebooting");
    }

    platform.reboot()
}

// ─── Filesystem commands ────────────────────────────────────────────────────

/// Upload state: held between FsWrite and FsWriteDone.
static mut WRITE_PATH: [u8; 256] = [0u8; 256];
static mut WRITE_PATH_LEN: usize = 0;
static mut WRITE_CRC: u32 = 0;

fn handle_fs_list(platform: &dyn Platform, pkt: &Packet) -> Packet {
    let path = match parse_path(pkt) {
        Some(p) => p,
        None => return framing::err(0x02, "bad path"),
    };

    log::info!("[protocol] fs_list: {}", path);

    match crate::fs::mount(platform) {
        Ok(mut fs) => {
            let mut entries = Vec::new();
            match fs.list_dir(&path, &mut |de| {
                entries.push((
                    String::from_utf8_lossy(&de.name[..de.name_len]).into_owned(),
                    de.size,
                    de.is_dir,
                ));
            }) {
                Ok(_count) => {
                    // Serialize: count(u32 LE) + entries...
                    let mut payload = Vec::new();
                    payload.extend_from_slice(&(entries.len() as u32).to_le_bytes());
                    for (name, size, is_dir) in &entries {
                        let name_bytes = name.as_bytes();
                        let name_len = name_bytes.len().min(255) as u16;
                        if payload.len() + 2 + name_len as usize + 1 + 8 > common::MAX_PAYLOAD {
                            break;
                        }
                        payload.extend_from_slice(&name_len.to_le_bytes());
                        payload.extend_from_slice(&name_bytes[..name_len as usize]);
                        payload.push(if *is_dir { 1 } else { 0 });
                        payload.extend_from_slice(&size.to_le_bytes());
                    }
                    framing::data(&payload)
                }
                Err(e) => framing::err(0x11, &format!("list error: {:?}", e)),
            }
        }
        Err(e) => framing::err(0x11, &format!("mount error: {:?}", e)),
    }
}

fn handle_fs_stat(platform: &dyn Platform, pkt: &Packet) -> Packet {
    let path = match parse_path(pkt) {
        Some(p) => p,
        None => return framing::err(0x02, "bad path"),
    };

    match crate::fs::mount(platform) {
        Ok(mut fs) => {
            if fs.exists(&path) {
                match fs.open(&path) {
                    Ok(file) => {
                        let size = file.size();
                        let mut payload = [0u8; 16];
                        payload[0..8].copy_from_slice(&size.to_le_bytes());
                        payload[8] = 0; // is_dir = false (open only succeeds for files)
                        framing::data(&payload[..9])
                    }
                    Err(e) => framing::err(0x11, &format!("open error: {:?}", e)),
                }
            } else {
                framing::err(0x10, "not found")
            }
        }
        Err(e) => framing::err(0x11, &format!("mount error: {:?}", e)),
    }
}

fn handle_fs_read(platform: &dyn Platform, pkt: &Packet) -> Packet {
    // Payload: path_len(u16 LE) + path + offset(u64 LE) + len(u32 LE)
    let data = pkt.payload();
    if data.len() < 2 {
        return framing::err(0x02, "bad packet");
    }

    let path_len = u16::from_le_bytes([data[0], data[1]]) as usize;
    if data.len() < 2 + path_len + 8 + 4 {
        return framing::err(0x02, "bad packet");
    }

    let path = core::str::from_utf8(&data[2..2 + path_len]).unwrap_or("");
    let offset = u64::from_le_bytes(data[2 + path_len..2 + path_len + 8].try_into().unwrap());
    let read_len = u32::from_le_bytes(data[2 + path_len + 8..2 + path_len + 12].try_into().unwrap());

    log::debug!("[protocol] fs_read: {} offset={} len={}", path, offset, read_len);

    match crate::fs::mount(platform) {
        Ok(mut fs) => {
            match fs.open(path) {
                Ok(mut file) => {
                    let _ = file.seek(offset);
                    let read_len = (read_len as usize).min(common::MAX_PAYLOAD);
                    let mut buf = [0u8; common::MAX_PAYLOAD];
                    let mut total = 0;
                    while total < read_len {
                        match file.read(&mut buf[total..read_len]) {
                            Ok(0) => break,
                            Ok(n) => total += n,
                            Err(_) => break,
                        }
                    }
                    framing::data(&buf[..total])
                }
                Err(_) => framing::err(0x10, "not found"),
            }
        }
        Err(e) => framing::err(0x11, &format!("mount error: {:?}", e)),
    }
}

fn handle_fs_write(platform: &dyn Platform, pkt: &Packet) -> Packet {
    // Payload: path_len(u16 LE) + path + size(u64 LE) + crc(u32 LE)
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

    log::info!("[protocol] fs_write: {} crc={:08X}", path, file_crc);

    // Store path for chunked transfer
    unsafe {
        let path_bytes = path.as_bytes();
        let copy_len = path_bytes.len().min(255);
        WRITE_PATH[..copy_len].copy_from_slice(&path_bytes[..copy_len]);
        WRITE_PATH_LEN = copy_len;
        WRITE_CRC = file_crc;
    }

    // Verify file doesn't exist (or truncate it)
    match crate::fs::mount(platform) {
        Ok(mut fs) => {
            if fs.exists(path) {
                let _ = fs.write_file(path, &[]); // truncate
            }
            framing::ok()
        }
        Err(e) => framing::err(0x11, &format!("mount error: {:?}", e)),
    }
}

fn handle_fs_write_chunk(platform: &dyn Platform, pkt: &Packet) -> Packet {
    // Payload: seq(u32 LE) + chunk_data
    let data = pkt.payload();
    if data.len() < 4 {
        return framing::err(0x02, "bad packet");
    }

    let _seq = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    let chunk = &data[4..];

    log::debug!("[protocol] fs_write_chunk: {} bytes", chunk.len());

    // Read current path from static
    let (path, path_len) = unsafe {
        let len = WRITE_PATH_LEN;
        let path = core::str::from_utf8(&WRITE_PATH[..len]).unwrap_or("");
        (String::from(path), len)
    };
    let _ = path_len;

    match crate::fs::mount(platform) {
        Ok(mut fs) => {
            // Append chunk: open existing and seek to end, or use write_file with content
            // For simplicity, read existing + append
            if fs.exists(&path) {
                // Read existing content
                let mut existing = Vec::new();
                if let Ok(mut f) = fs.open(&path) {
                    let mut buf = [0u8; 8192];
                    loop {
                        match f.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => existing.extend_from_slice(&buf[..n]),
                            Err(_) => break,
                        }
                    }
                }
                existing.extend_from_slice(chunk);
                match fs.write_file(&path, &existing) {
                    Ok(()) => framing::ok(),
                    Err(e) => framing::err(0x13, &format!("write error: {:?}", e)),
                }
            } else {
                match fs.write_file(&path, chunk) {
                    Ok(()) => framing::ok(),
                    Err(e) => framing::err(0x13, &format!("write error: {:?}", e)),
                }
            }
        }
        Err(e) => framing::err(0x11, &format!("mount error: {:?}", e)),
    }
}

fn handle_fs_write_done(platform: &dyn Platform, pkt: &Packet) -> Packet {
    // Payload: expected_crc(u32 LE)
    let data = pkt.payload();
    if data.len() < 4 {
        return framing::err(0x02, "bad packet");
    }

    let expected_crc = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    let stored_crc = unsafe { WRITE_CRC };

    let path = unsafe {
        let len = WRITE_PATH_LEN;
        String::from_utf8_lossy(&WRITE_PATH[..len]).into_owned()
    };

    log::info!("[protocol] fs_write_done: {} expected={:08X} stored={:08X}", path, expected_crc, stored_crc);

    // Verify CRC matches
    if expected_crc != stored_crc {
        return framing::err(0x14, "CRC mismatch");
    }

    // TODO: compute CRC over actual file data to verify integrity
    // For now, trust the transfer
    framing::ok()
}

fn handle_fs_mkdir(platform: &dyn Platform, pkt: &Packet) -> Packet {
    let path = match parse_path(pkt) {
        Some(p) => p,
        None => return framing::err(0x02, "bad path"),
    };

    log::info!("[protocol] fs_mkdir: {}", path);

    match crate::fs::mount(platform) {
        Ok(mut fs) => {
            match fs.mkdir(&path) {
                Ok(()) => framing::ok(),
                Err(e) => framing::err(0x12, &format!("mkdir error: {:?}", e)),
            }
        }
        Err(e) => framing::err(0x11, &format!("mount error: {:?}", e)),
    }
}

fn handle_fs_remove(platform: &dyn Platform, pkt: &Packet) -> Packet {
    let path = match parse_path(pkt) {
        Some(p) => p,
        None => return framing::err(0x02, "bad path"),
    };

    log::info!("[protocol] fs_remove: {}", path);

    match crate::fs::mount(platform) {
        Ok(mut fs) => {
            match fs.remove_file(&path) {
                Ok(()) => framing::ok(),
                Err(e) => framing::err(0x12, &format!("remove error: {:?}", e)),
            }
        }
        Err(e) => framing::err(0x11, &format!("mount error: {:?}", e)),
    }
}

// ─── Display commands ───────────────────────────────────────────────────────

fn handle_disp_clear(platform: &dyn Platform) -> Packet {
    let _ = platform.display_clear();
    framing::ok()
}

fn handle_disp_text(platform: &dyn Platform, pkt: &Packet) -> Packet {
    // Payload: x(u16) + y(u16) + fg(u16) + bg(u16) + text_len(u16) + text
    let d = pkt.payload();
    if d.len() < 10 {
        return framing::err(0x02, "bad packet");
    }
    let x = u16::from_le_bytes([d[0], d[1]]);
    let y = u16::from_le_bytes([d[2], d[3]]);
    let fg = u16::from_le_bytes([d[4], d[5]]);
    let bg = u16::from_le_bytes([d[6], d[7]]);
    let text_len = u16::from_le_bytes([d[8], d[9]]) as usize;
    if d.len() < 10 + text_len {
        return framing::err(0x02, "bad packet");
    }
    let text = core::str::from_utf8(&d[10..10 + text_len]).unwrap_or("?");
    common::gfx::display_text(platform, x, y, text, fg, bg);
    framing::ok()
}

fn handle_disp_size(platform: &dyn Platform) -> Packet {
    let w = platform.display_width();
    let h = platform.display_height();
    let mut payload = [0u8; 4];
    payload[0..2].copy_from_slice(&w.to_le_bytes());
    payload[2..4].copy_from_slice(&h.to_le_bytes());
    framing::data(&payload)
}

fn handle_disp_status(platform: &dyn Platform, pkt: &Packet) -> Packet {
    let d = pkt.payload();
    if d.len() < 2 {
        return framing::err(0x02, "bad packet");
    }
    let text_len = u16::from_le_bytes([d[0], d[1]]) as usize;
    if d.len() < 2 + text_len {
        return framing::err(0x02, "bad packet");
    }
    let text = core::str::from_utf8(&d[2..2 + text_len]).unwrap_or("");
    // Render at bottom of display
    let h = platform.display_height();
    let y = h.saturating_sub(16);
    common::gfx::display_text(platform, 0, y, text, 0xFFE0, 0x0000);
    framing::ok()
}

// ─── Lua commands ───────────────────────────────────────────────────────────

// Lua state is stored in a module-level static for simplicity.
// Safe because the protocol handler is single-threaded.
static mut LUA_STATE: Option<*mut crate::runtime::lua_ffi::LuaState> = None;

unsafe fn get_lua_state() -> Option<&'static mut crate::runtime::lua_ffi::LuaState> {
    unsafe {
        LUA_STATE.map(|ptr| &mut *ptr)
    }
}

fn handle_lua_ping(_platform: &dyn Platform) -> Packet {
    // Just check if we can access the Lua state
    unsafe {
        if LUA_STATE.is_none() {
            // Auto-initialize
            let L = crate::runtime::lua_ffi::luaL_newstate();
            if L.is_null() {
                return framing::err(0x20, "luaL_newstate failed");
            }
            crate::runtime::lua_ffi::luaL_openlibs(L);

            // Register basic host API functions
            crate::runtime::lua_ffi::lua_pushcfunction(L, crate::runtime::lua::fp_print);
            crate::runtime::lua_ffi::lua_setglobal(
                L,
                b"print\0".as_ptr() as *const core::ffi::c_char,
            );
            crate::runtime::lua_ffi::lua_pushcfunction(L, crate::runtime::lua::fp_print_at);
            crate::runtime::lua_ffi::lua_setglobal(
                L,
                b"printAt\0".as_ptr() as *const core::ffi::c_char,
            );
            crate::runtime::lua_ffi::lua_pushcfunction(L, crate::runtime::lua::fp_screen_w);
            crate::runtime::lua_ffi::lua_setglobal(
                L,
                b"screen_w\0".as_ptr() as *const core::ffi::c_char,
            );
            crate::runtime::lua_ffi::lua_pushcfunction(L, crate::runtime::lua::fp_screen_h);
            crate::runtime::lua_ffi::lua_setglobal(
                L,
                b"screen_h\0".as_ptr() as *const core::ffi::c_char,
            );

            LUA_STATE = Some(L);
            log::info!("[protocol] lua state initialized");
        }
    }
    framing::ok()
}

fn handle_lua_eval(_platform: &dyn Platform, pkt: &Packet) -> Packet {
    let L = match unsafe { get_lua_state() } {
        Some(l) => l,
        None => return framing::err(0x20, "lua not initialized (send LuaPing first)"),
    };

    let code = match core::str::from_utf8(pkt.payload()) {
        Ok(s) => s,
        Err(_) => return framing::err(0x21, "invalid utf-8 in code"),
    };

    log::debug!("[protocol] lua_eval: {}", &code[..code.len().min(64)]);

    unsafe {
        // Load the code as a string
        let rc = crate::runtime::lua_ffi::luaL_loadstring(
            L,
            code.as_ptr() as *const core::ffi::c_char,
        );
        if rc != 0 {
            // Error loading — get error message
            let msg = pop_lua_string(L);
            return framing::err(0x21, &msg);
        }

        // Execute
        let rc = crate::runtime::lua_ffi::lua_pcall(L, 0, -1, 0);
        if rc != 0 {
            let msg = pop_lua_string(L);
            return framing::err(0x21, &msg);
        }

        // Get return value as string (if any)
        let result = lua_to_string(L, -1);
        crate::runtime::lua_ffi::lua_settop(L, -2); // pop result
        framing::data(result.as_bytes())
    }
}

fn handle_lua_reset(_platform: &dyn Platform) -> Packet {
    unsafe {
        if let Some(L) = LUA_STATE.take() {
            crate::runtime::lua_ffi::lua_close(L);
        }
    }
    framing::ok()
}

fn handle_lua_event(platform: &dyn Platform) -> Packet {
    match platform.poll_event() {
        Some(evt) => {
            let name = match evt {
                common::Event::BtnUp => "up",
                common::Event::BtnDown => "down",
                common::Event::BtnLeft => "left",
                common::Event::BtnRight => "right",
                common::Event::BtnSelect => "select",
                common::Event::BtnBack => "back",
                common::Event::BatteryLow => "battery_low",
                common::Event::HibernateWarning => "hibernate",
            };
            framing::data(name.as_bytes())
        }
        None => framing::data(&[]), // empty data = no event
    }
}

// ─── Helpers ────────────────────────────────────────────────────────────────

fn parse_path(pkt: &Packet) -> Option<String> {
    let data = pkt.payload();
    if data.len() < 2 {
        return None;
    }
    let path_len = u16::from_le_bytes([data[0], data[1]]) as usize;
    if data.len() < 2 + path_len {
        return None;
    }
    core::str::from_utf8(&data[2..2 + path_len])
        .ok()
        .map(|s| String::from(s))
}

/// Pop a Lua string from the stack (as error message or result).
unsafe fn pop_lua_string(L: *mut crate::runtime::lua_ffi::LuaState) -> String {
    unsafe {
        let mut len: usize = 0;
        let ptr = crate::runtime::lua_ffi::lua_tolstring(L, -1, &mut len);
        crate::runtime::lua_ffi::lua_settop(L, -2);
        if ptr.is_null() {
            return String::from("unknown error");
        }
        let slice = core::slice::from_raw_parts(ptr as *const u8, len);
        String::from_utf8_lossy(slice).into_owned()
    }
}

/// Get a Lua value as string (top of stack, doesn't pop).
unsafe fn lua_to_string(L: *mut crate::runtime::lua_ffi::LuaState, idx: i32) -> String {
    unsafe {
        let mut len: usize = 0;
        let ptr = crate::runtime::lua_ffi::lua_tolstring(L, idx, &mut len);
        if ptr.is_null() {
            return String::new();
        }
        let slice = core::slice::from_raw_parts(ptr as *const u8, len);
        String::from_utf8_lossy(slice).into_owned()
    }
}

/// Send a version banner on startup so the host can detect us.
fn send_version_banner(platform: &dyn Platform) {
    let banner = format!(
        "FLASHPOINT PROTOCOL v{} (fw {}, protocol {})",
        env!("CARGO_PKG_VERSION"),
        FW_VERSION,
        PROTOCOL_VERSION,
    );
    log::info!("[protocol] {}", banner);

    // Also send it as a raw text line over UART for easy detection
    let mut tx_buf = [0u8; 256];
    let line = format!("{}\r\n", banner);
    let bytes = line.as_bytes();
    let mut pos = 0;

    // Prefix with a special marker so the host can distinguish banner from protocol
    tx_buf[0] = 0xFF; // unsolicited banner marker
    pos = 1;
    let copy_len = bytes.len().min(tx_buf.len() - 3);
    tx_buf[pos..pos + copy_len].copy_from_slice(&bytes[..copy_len]);
    pos += copy_len;
    tx_buf[pos] = b'\n';
    pos += 1;

    platform.uart_write_bytes(&tx_buf[..pos]);
}


