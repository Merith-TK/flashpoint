// firmware — the Flash-ROM burned to the device.
// Select board at build time:
//   (default)                            → board-cyd (CYD hardware)
//   --no-default-features --features board-qemu → QEMU emulator

pub mod hal;
mod stage1;
pub mod fs;
#[cfg(feature = "board-cyd")]
mod rtc_guard;
#[cfg(feature = "board-cyd")]
pub mod sd_config;
#[cfg(feature = "board-cyd")]
pub mod sd_platform;
pub mod runtime;

// Device capabilities are declared ONCE, in the active HAL crate
// (hal/cyd/src/lib.rs::CYD_FEATURES or hal/qemu/src/lib.rs::QEMU_FEATURES).
// The boot gate reads them via `hal::BOARD_FEATURES` so the gate and
// `Platform::features()` can never disagree. See residual-overview Violation #1.

#[cfg(feature = "board-cyd")]
fn main() {
    use esp_idf_svc::log::EspLogger;
    EspLogger::initialize_default();
    common::io::esp_idf_uart_set_binary();
    log::info!("================================");
    log::info!("  FLASHPOINT  v0.1.0  [CYD]");
    log::info!("================================");
    stage1::stage1_main()
}

#[cfg(feature = "board-qemu")]
fn main() {
    use esp_idf_svc::log::EspLogger;
    EspLogger::initialize_default();
    common::io::esp_idf_uart_set_binary();
    log::info!("================================");
    log::info!("  FLASHPOINT  v0.1.0  [QEMU]");
    log::info!("================================");
    stage1::stage1_main()
}
