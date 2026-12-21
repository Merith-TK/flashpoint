use crate::constants::*;
use crate::error::PlatformError;
use crate::types::{ChipId, Event, FrameBuffer};
use log::{info, warn};

#[cfg(not(feature = "std"))]
use alloc::vec::Vec;

#[cfg(target_os = "espidf")]
pub fn esp_idf_uart_poll_byte() -> Option<u8> {
    extern "C" {
        fn read(fd: i32, buf: *mut core::ffi::c_void, count: usize) -> isize;
        fn fcntl(fd: i32, cmd: i32, arg: i32) -> i32;
    }
    const F_GETFL: i32 = 3;
    const F_SETFL: i32 = 4;
    const O_NONBLOCK: i32 = 0x4000;

    unsafe {
        let flags = fcntl(0, F_GETFL, 0);
        fcntl(0, F_SETFL, flags | O_NONBLOCK);
        let mut byte: u8 = 0;
        let n = read(0, &mut byte as *mut u8 as *mut core::ffi::c_void, 1);
        fcntl(0, F_SETFL, flags);
        if n == 1 {
            Some(byte)
        } else {
            None
        }
    }
}

#[cfg(not(target_os = "espidf"))]
pub fn esp_idf_uart_poll_byte() -> Option<u8> {
    None
}

/// Write bytes to UART0 (fd 1 / stdout) via ESP-IDF.
///
/// This is the raw write side complement to `esp_idf_uart_poll_byte()`.
/// Used by the protocol handler to send packets to the host.
#[cfg(target_os = "espidf")]
pub fn esp_idf_uart_write(data: &[u8]) {
    extern "C" {
        fn write(fd: i32, buf: *const core::ffi::c_void, count: usize) -> isize;
    }
    if data.is_empty() {
        return;
    }
    unsafe {
        let mut written = 0;
        while written < data.len() {
            let n = write(
                1, // fd 1 = stdout = UART0
                data[written..].as_ptr() as *const core::ffi::c_void,
                data.len() - written,
            );
            if n <= 0 {
                break; // error or EOF — nothing we can do
            }
            written += n as usize;
        }
    }
}

#[cfg(not(target_os = "espidf"))]
pub fn esp_idf_uart_write(_data: &[u8]) {}

/// Put UART0 VFS into binary-safe mode.
///
/// ESP-IDF's UART VFS defaults to CRLF TX line endings: every 0x0A byte
/// written to stdout is expanded to 0x0D 0x0A on the wire. That corrupts
/// the binary packet protocol whenever a payload contains a newline
/// (observed: FsRead of a 28-byte file arrived as 29 payload bytes with
/// a 28-byte length header, so the CLI discarded it on CRC/length).
/// RX translation similarly rewrites incoming CR bytes. Set both
/// directions to LF (no translation) before the protocol handler runs.
#[cfg(target_os = "espidf")]
pub fn esp_idf_uart_set_binary() {
    extern "C" {
        fn uart_vfs_dev_port_set_tx_line_endings(port: i32, mode: i32);
        fn uart_vfs_dev_port_set_rx_line_endings(port: i32, mode: i32);
    }
    const UART_NUM_0: i32 = 0;
    const ESP_LINE_ENDINGS_LF: i32 = 2; // esp_vfs_common.h: CRLF=0, CR=1, LF=2
    unsafe {
        uart_vfs_dev_port_set_tx_line_endings(UART_NUM_0, ESP_LINE_ENDINGS_LF);
        uart_vfs_dev_port_set_rx_line_endings(UART_NUM_0, ESP_LINE_ENDINGS_LF);
    }
}

#[cfg(not(target_os = "espidf"))]
pub fn esp_idf_uart_set_binary() {}

/// Change UART0 baud rate (SetBaud protocol command).
#[cfg(target_os = "espidf")]
pub fn esp_idf_uart_set_baud(baud: u32) {
    extern "C" {
        fn uart_set_baudrate(port: i32, baud: u32) -> i32;
    }
    unsafe {
        uart_set_baudrate(0, baud);
    }
}

#[cfg(not(target_os = "espidf"))]
pub fn esp_idf_uart_set_baud(_baud: u32) {}

pub trait Platform {
    fn sd_read_sectors(&self, _start: u32, _buf: &mut [u8]) -> Result<(), PlatformError> {
        log::warn!("sd_read_sectors not supported on this device");
        Err(PlatformError::NotSupported)
    }
    fn sd_write_sectors(&self, _start: u32, _buf: &[u8]) -> Result<(), PlatformError> {
        log::warn!("sd_write_sectors not supported on this device");
        Err(PlatformError::NotSupported)
    }
    fn sd_sector_count(&self) -> u32 {
        0
    }
    fn nvs_read(&self, _ns: &str, _key: &str) -> Result<Vec<u8>, PlatformError> {
        log::warn!("nvs_read not supported on this device");
        Err(PlatformError::NotSupported)
    }
    fn nvs_write(&self, _ns: &str, _key: &str, _val: &[u8]) -> Result<(), PlatformError> {
        log::warn!("nvs_write not supported on this device");
        Err(PlatformError::NotSupported)
    }
    fn nvs_delete(&self, _ns: &str, _key: &str) -> Result<(), PlatformError> {
        log::warn!("nvs_delete not supported on this device");
        Err(PlatformError::NotSupported)
    }

    fn display_flush(&self, _buf: &FrameBuffer) -> Result<(), PlatformError> {
        log::warn!("display_flush not supported on this device");
        Err(PlatformError::NotSupported)
    }
    fn display_clear(&self) -> Result<(), PlatformError> {
        log::warn!("display_clear not supported on this device");
        Err(PlatformError::NotSupported)
    }
    fn display_width(&self) -> u16 {
        0
    }
    fn display_height(&self) -> u16 {
        0
    }

    fn poll_event(&self) -> Option<Event> {
        None
    }

    fn uart_poll_byte(&self) -> Option<u8> {
        esp_idf_uart_poll_byte()
    }

    fn uart_write_bytes(&self, _data: &[u8]) {
        #[cfg(target_os = "espidf")]
        esp_idf_uart_write(_data);
    }

    fn poll_touch_xy(&self) -> Option<(u16, u16)> {
        None
    }

    fn led_rgb(&self, _r: u8, _g: u8, _b: u8) -> Result<(), PlatformError> {
        log::warn!("led_rgb not supported on this device");
        Err(PlatformError::NotSupported)
    }

    fn battery_percent(&self) -> u8 {
        100
    }
    fn chip_id(&self) -> ChipId {
        ChipId::Esp32
    }
    fn reboot(&self) -> ! {
        loop {}
    }
    fn sleep_ms(&self, _ms: u32) {}
    fn flashpoint_version(&self) -> (u32, u32) {
        (
            crate::header::FLASHPOINT_CURRENT,
            crate::header::FLASHPOINT_LAST_BREAKING,
        )
    }
    fn wasm_arena_limit(&self) -> usize {
        0
    }
    fn lua_heap_limit(&self) -> usize {
        0
    }
    fn features(&self) -> u64 {
        0
    }
}

/// Universal reboot helper for display-capable devices.
///
/// Blanks the display (unless NVS `flashpoint`/`no-reset-disp` is set) and then
/// calls the HAL's `Platform::reboot()`. Routing every reboot through this keeps
/// the "clear screen on reset" behaviour consistent across all HALs without each
/// one having to re-implement it.
///
/// The blank is best-effort: if the platform has no display or `display_clear`
/// is unsupported, the failure is logged and ignored — the reboot still happens.
pub fn reboot(platform: &dyn Platform) -> ! {
    let keep_display = platform
        .nvs_read(NVS_NS_BOOT, NVS_KEY_NO_RESET_DISP)
        .is_ok();

    if !keep_display {
        if let Err(e) = platform.display_clear() {
            warn!("[reboot] display clear skipped: {:?}", e);
        }
    } else {
        info!("[reboot] no-reset-disp set — leaving display as-is");
    }

    info!("[reboot] restarting device");
    platform.reboot();
}
