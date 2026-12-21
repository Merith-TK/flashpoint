//! Binary packet protocol: mode entry, dispatch, and non-filesystem handlers.

use common::Platform;
use std::string::String;
use std::vec::Vec;

use super::packet_fs::{
    handle_fs_copy, handle_fs_lua_exec, handle_fs_mkdir, handle_fs_remove, handle_fs_rename,
    handle_fs_write, handle_fs_write_chunk, handle_fs_write_done,
};

// ─── Binary packet protocol (auto-detected) ─────────────────────────────────

/// Handle a binary protocol packet.  Called when the console detects
/// `0xAA 0x55` sync bytes instead of normal text input.  Processes a
/// single packet and returns to the console.
pub(super) fn handle_packet_mode(platform: &dyn Platform, _first_byte: u8) {
    use crate::runtime::protocol::framing::{Parser, Packet};
    use common::{MAX_PAYLOAD, MAX_PACKET};

    let mut parser = Parser::new();

    // Safety: handler_loop is single-threaded, no concurrent access
    static mut PKT_RX: [u8; MAX_PAYLOAD] = [0u8; MAX_PAYLOAD];
    static mut PKT_TX: [u8; MAX_PACKET] = [0u8; MAX_PACKET];

    // Re-feed the sync bytes we already consumed: 0xAA and 0x55
    let refeed: [u8; 2] = [0xAA, 0x55];

    // Feed the two sync bytes first, then continue reading fresh bytes
    let byte_iter = refeed.iter().copied().chain(std::iter::from_fn(|| loop {
        match platform.uart_poll_byte() {
            Some(b) => return Some(b),
            None => platform.sleep_ms(1),
        }
    }));

    for byte in byte_iter {
        unsafe {
            let pkt_rx_ptr = &raw mut PKT_RX;
            let pkt_tx_ptr = &raw mut PKT_TX;
            if let Some((cmd, payload_len)) = parser.feed_into(byte, &mut *pkt_rx_ptr) {
                let payload = core::slice::from_raw_parts((*pkt_rx_ptr).as_ptr(), payload_len);
                let pkt = Packet::with_payload(cmd, payload);
                let response = dispatch_packet(platform, &pkt);
                let len = response.encode(&mut *pkt_tx_ptr);
                if len > 0 {
                    let tx_slice = core::slice::from_raw_parts((*pkt_tx_ptr).as_ptr(), len);
                    platform.uart_write_bytes(tx_slice);
                }
                // SetBaud: switch only after the OK has left at the old
                // rate (spec: OK + 100ms delay, then switch).
                let pending = PENDING_BAUD;
                if pending != 0 {
                    PENDING_BAUD = 0;
                    platform.sleep_ms(100);
                    common::io::esp_idf_uart_set_baud(pending);
                }
                return;
            }
        }
    }
}

/// Dispatch a binary protocol packet.  Subset of commands used by the
/// CLI for file transfer and device management.
fn dispatch_packet(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
    use crate::runtime::protocol::framing;
    use common::Cmd;

    match pkt.cmd {
        Cmd::Ping => framing::ok(),
        Cmd::SetBaud => handle_set_baud(platform, pkt),
        Cmd::FsList => handle_fs_list(platform, pkt),
        Cmd::FsStat => handle_fs_stat(platform, pkt),
        Cmd::FsRead => handle_fs_read(platform, pkt),
        Cmd::FsWrite => handle_fs_write(platform, pkt),
        Cmd::FsWriteChunk => handle_fs_write_chunk(platform, pkt),
        Cmd::FsWriteDone => handle_fs_write_done(platform, pkt),
        Cmd::FsMkdir => handle_fs_mkdir(platform, pkt),
        Cmd::FsRemove => handle_fs_remove(platform, pkt),
        Cmd::FsRename => handle_fs_rename(platform, pkt),
        Cmd::FsCopy => handle_fs_copy(platform, pkt),
        Cmd::FsLuaExec => handle_fs_lua_exec(platform, pkt),
        Cmd::Version => handle_version(platform),
        Cmd::Reboot => handle_reboot(platform, pkt),
        _ => framing::err(0x01, "unknown command"),
    }
}

/// Baud rate to switch to after the current response is sent (0 = none).
static mut PENDING_BAUD: u32 = 0;

fn handle_set_baud(_platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
    use crate::runtime::protocol::framing;
    let data = pkt.payload();
    if data.len() < 4 {
        return framing::err(0x02, "bad packet");
    }
    let baud = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    // CH340/ESP32 UART0 sane range; reject nonsense instead of stranding
    // the console at an unreachable rate.
    if !(9600..=921_600).contains(&baud) {
        return framing::err(0x02, "baud out of range");
    }
    unsafe { PENDING_BAUD = baud; }
    framing::ok()
}

fn handle_version(_platform: &dyn Platform) -> crate::runtime::protocol::framing::Packet {
    use crate::runtime::protocol::framing;
    use common::PROTOCOL_VERSION;

    let fw = env!("CARGO_PKG_VERSION");
    let board;
    #[cfg(feature = "board-cyd")]
    { board = "esp32-cyd"; }
    #[cfg(feature = "board-qemu")]
    { board = "qemu-esp32"; }
    #[cfg(not(any(feature = "board-cyd", feature = "board-qemu")))]
    { board = "unknown"; }

    let mut payload = Vec::new();
    payload.extend_from_slice(&PROTOCOL_VERSION.to_le_bytes());
    payload.push(fw.len() as u8);
    payload.extend_from_slice(fw.as_bytes());
    payload.push(board.len() as u8);
    payload.extend_from_slice(board.as_bytes());
    framing::ok_with(&payload)
}

fn handle_reboot(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
    use crate::runtime::protocol::framing;
    let flag = if pkt.payload_len() > 0 { pkt.payload()[0] } else { 0 };

    let resp = framing::ok();
    let mut small_buf = [0u8; 16];
    let len = resp.encode(&mut small_buf);
    platform.uart_write_bytes(&small_buf[..len]);
    platform.sleep_ms(50);

    if flag == 1 {
        let _ = platform.nvs_write(common::NVS_NS_BOOT, common::NVS_KEY_BOOT_MODE, common::BOOT_MODE_LUA.as_bytes());
        let _ = platform.nvs_write(common::NVS_NS_BOOT, common::NVS_KEY_FORCE_PROTOCOL, b"1");
    }
    platform.reboot()
}

fn handle_fs_list(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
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
        Ok(mut fs) => {
            let mut entries = Vec::new();
            match fs.list_dir(path, &mut |de| {
                entries.push((
                    String::from_utf8_lossy(&de.name[..de.name_len]).into_owned(),
                    de.size,
                    de.is_dir,
                ));
            }) {
                Ok(_) => {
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

fn handle_fs_stat(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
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
        Ok(mut fs) => {
            if fs.exists(path) {
                match fs.open(path) {
                    Ok(file) => {
                        let size = file.size();
                        let mut payload = [0u8; 9];
                        payload[0..8].copy_from_slice(&size.to_le_bytes());
                        payload[8] = 0;
                        framing::data(&payload)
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

fn handle_fs_read(platform: &dyn Platform, pkt: &crate::runtime::protocol::framing::Packet) -> crate::runtime::protocol::framing::Packet {
    use crate::runtime::protocol::framing;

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

    match crate::fs::mount(platform) {
        Ok(mut fs) => {
            match fs.open(path) {
                Ok(mut file) => {
                    let _ = file.seek(offset);
                    let read_len = (read_len as usize).min(common::MAX_PAYLOAD);
                    let mut buf = vec![0u8; read_len];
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
