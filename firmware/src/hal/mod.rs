#[cfg(feature = "board-cyd")]
pub use hal_cyd::CydPlatform as ActivePlatform;
#[cfg(feature = "board-qemu")]
pub use hal_qemu::EmulatorPlatform as ActivePlatform;

// Single source of truth for this board's capability bitmask. The boot gate
// (`validate_header`'s `device_features`) and `Platform::features()` both derive
// from this, so they cannot disagree (residual-overview Violation #1).
#[cfg(feature = "board-cyd")]
pub use hal_cyd::CYD_FEATURES as BOARD_FEATURES;
#[cfg(feature = "board-qemu")]
pub use hal_qemu::QEMU_FEATURES as BOARD_FEATURES;

pub use common::{FrameBuffer, Platform, PlatformError};
