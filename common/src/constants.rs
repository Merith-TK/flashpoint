pub const MAGIC: [u8; 4] = *b"FLPT";
pub const HEADER_END_MAGIC: [u8; 4] = *b"FLPE";
pub const HEADER_V1_SIZE: usize = 64;

pub const OFF_MAGIC: usize = 0x00;
pub const OFF_PLATFORM: usize = 0x04;
pub const OFF_ROM_VERSION: usize = 0x05;
pub const OFF_BUILT_AGAINST: usize = 0x08;
pub const OFF_FLAGS: usize = 0x0C;
pub const OFF_REQUIRED_FEATURES: usize = 0x0E;
pub const OFF_PAYLOAD_LEN: usize = 0x16;
pub const OFF_CRC32: usize = 0x1A;
pub const OFF_PAYLOAD_TYPE: usize = 0x1E;
pub const OFF_ROM_ID: usize = 0x1F;
pub const OFF_COMPAT_PLATFORMS: usize = 0x37;
pub const OFF_HEADER_SIZE: usize = 0x3A;
pub const OFF_HEADER_END: usize = 0x3C;

pub const ROM_ID_LEN: usize = 24;

pub const PLATFORM_ESP32: u8 = 0x01;
pub const PLATFORM_ESP32S3: u8 = 0x02;
pub const PLATFORM_RP2040: u8 = 0x03;
pub const PLATFORM_ANY: u8 = 0xFF;

pub const FEAT_WIFI: u64 = 1 << 0;
pub const FEAT_BLE: u64 = 1 << 1;
pub const FEAT_USB_OTG: u64 = 1 << 2;
pub const FEAT_DISP_TFT: u64 = 1 << 8;
pub const FEAT_DISP_EINK: u64 = 1 << 9;
pub const FEAT_INPUT_TOUCH: u64 = 1 << 16;
pub const FEAT_INPUT_BUTTONS: u64 = 1 << 17;
pub const FEAT_PSRAM: u64 = 1 << 24;
pub const FEAT_BATTERY: u64 = 1 << 25;

pub const PLATFORM_PTR_ADDR: usize = 0x3FFB_0000;

/// Default duration (ms) of the GRUB-style boot recovery gate. On power-on the
/// device waits this long for any UART byte / hardware input; if seen, it drops
/// into the recovery menu instead of continuing the normal boot.
pub const DEFAULT_BOOT_GATE_MS: u32 = 5000;

/// NVS namespace + key used to override `DEFAULT_BOOT_GATE_MS`. A value of `0`
/// disables the gate entirely (for headless / automated devices that must boot
/// instantly). Stored as a decimal string under the `flashpoint` namespace.
pub const NVS_NS_BOOT: &str = "flashpoint";
pub const NVS_KEY_BOOT_GATE_MS: &str = "boot-gate-ms";

/// NVS key (under `NVS_NS_BOOT`) that, when present, suppresses blanking the
/// display on reboot. Set it (any value) to keep the last frame on screen
/// across a reset; leave it absent for the default behaviour of clearing the
/// display before restarting. Universal across all display-capable HALs.
pub const NVS_KEY_NO_RESET_DISP: &str = "no-reset-disp";

/// NVS key (under `NVS_NS_BOOT`) selecting which runtime dispatches the ROM.
///
/// Valid values are the strings `"wasm"` (default) and `"lua"`. Any other value
/// falls back to `"wasm"`. The boot decision reads this *before* entering
/// recovery so the recovery screen can show which mode it will hand off to.
pub const NVS_KEY_BOOT_MODE: &str = "boot-mode";

/// Default runtime when `NVS_KEY_BOOT_MODE` is absent or unrecognised.
pub const DEFAULT_BOOT_MODE: &str = "wasm";

/// Alternate runtime selectable via `NVS_KEY_BOOT_MODE` / recovery menu.
pub const BOOT_MODE_LUA: &str = "lua";

/// NVS key (under `NVS_NS_BOOT`).  When set to `b"1"`, the next boot will
/// enter the UART protocol handler instead of the normal boot path.
/// Cleared by `cyd_boot()` once the device has entered protocol mode.
pub const NVS_KEY_FORCE_PROTOCOL: &str = "force-protocol";

/// Upper bound (bytes) on a file `read_file_to_vec` will load into memory.
///
/// `flashpoint.rom` lives on an SD card whose filesystem reports a file size
/// from untrusted on-card metadata. A corrupt/garbage size (e.g. near
/// `u64::MAX`) would make `vec![0u8; size]` attempt an unbounded allocation and
/// hard-fault the device. Capping it means a bad size becomes a clean
/// `FsError::TooLarge` instead of an OOM crash. 8 MiB is far larger than any
/// realistic ROM for this class of device.
pub const MAX_ROM_SIZE: usize = 8 * 1024 * 1024;
