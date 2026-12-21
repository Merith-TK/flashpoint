//! UART and formatting helpers shared by the protocol submodules.

use common::Platform;
use std::string::String;

// ─── UART helpers ───────────────────────────────────────────────────────────

pub(super) fn uart_write(platform: &dyn Platform, data: &[u8]) {
    platform.uart_write_bytes(data);
}

pub(super) fn wait_for_byte(platform: &dyn Platform, timeout_ms: u32) -> Option<u8> {
    let slices = (timeout_ms + 9) / 10;
    for _ in 0..slices {
        if let Some(b) = platform.uart_poll_byte() {
            return Some(b);
        }
        platform.sleep_ms(10);
    }
    None
}

pub(super) fn push_byte(byte: u8, pos: &mut usize, buf: &mut [u8], platform: &dyn Platform) {
    if *pos < buf.len() {
        buf[*pos] = byte;
        *pos += 1;
        platform.uart_write_bytes(&[byte]);
    }
}

pub(super) fn format_size_into(_buf: &mut [u8], val: u32) -> String {
    if val < 1024 {
        format!("{}", val)
    } else {
        format!("{}K", val / 1024)
    }
}

pub(super) fn format_u64_into(_buf: &mut [u8], val: u64) -> String {
    if val < 1024 {
        format!("{}", val)
    } else if val < 1024 * 1024 {
        format!("{:.1}K", val as f64 / 1024.0)
    } else {
        format!("{:.1}M", val as f64 / (1024.0 * 1024.0))
    }
}
