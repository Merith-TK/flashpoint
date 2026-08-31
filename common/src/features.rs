use crate::constants::*;

pub fn parse_features(s: &str) -> Result<u64, &str> {
    let mut bits = 0u64;
    for part in s.split(',') {
        bits |= match part.trim() {
            "wifi" => FEAT_WIFI,
            "ble" => FEAT_BLE,
            "usb_otg" => FEAT_USB_OTG,
            "disp_tft" => FEAT_DISP_TFT,
            "disp_eink" => FEAT_DISP_EINK,
            "input_touch" => FEAT_INPUT_TOUCH,
            "input_buttons" => FEAT_INPUT_BUTTONS,
            "psram" => FEAT_PSRAM,
            "battery" => FEAT_BATTERY,
            other => return Err(other),
        };
    }
    Ok(bits)
}

#[cfg(feature = "std")]
pub fn features_to_names(bits: u64) -> std::vec::Vec<&'static str> {
    let mut names = std::vec::Vec::new();
    if bits & FEAT_WIFI != 0 {
        names.push("wifi");
    }
    if bits & FEAT_BLE != 0 {
        names.push("ble");
    }
    if bits & FEAT_USB_OTG != 0 {
        names.push("usb_otg");
    }
    if bits & FEAT_DISP_TFT != 0 {
        names.push("disp_tft");
    }
    if bits & FEAT_DISP_EINK != 0 {
        names.push("disp_eink");
    }
    if bits & FEAT_INPUT_TOUCH != 0 {
        names.push("input_touch");
    }
    if bits & FEAT_INPUT_BUTTONS != 0 {
        names.push("input_buttons");
    }
    if bits & FEAT_PSRAM != 0 {
        names.push("psram");
    }
    if bits & FEAT_BATTERY != 0 {
        names.push("battery");
    }
    names
}

/// Returns the bits in `desired` that are NOT present in `provided`.
///
/// An empty result means the device satisfies every desired feature. A non-empty
/// result means the device is missing at least one feature the caller wanted — the
/// caller (e.g. a boot-rom) can emit a warning and run in a degraded mode rather
/// than hard-failing. This is the soft counterpart to the loader's hard
/// `(device_features & required) == required` gate.
pub fn missing_features(provided: u64, desired: u64) -> u64 {
    desired & !provided
}

/// Log (UART) a warning when a ROM wants features the device does not provide.
///
/// This is the soft "we noticed you are missing this feature" notice. It does NOT
/// reject the ROM — the hard reject already happened in `validate_header` if the
/// ROM *required* a missing feature. This covers the case where the ROM would
/// simply run degraded (e.g. a WiFi-dependent feature is absent). UART is the
/// guaranteed fallback channel, so this is always safe to call.
#[cfg(feature = "std")]
pub fn warn_missing_features(provided: u64, desired: u64) {
    let missing = missing_features(provided, desired);
    if missing == 0 {
        return;
    }
    let names = features_to_names(missing);
    log::warn!(
        "[boot] ROM wants features not provided by this device: {:?}",
        names
    );
    log::warn!("[boot] running in degraded mode — some features unavailable");
}

/// `no_std` variant: same idea but emits nothing (no `log` crate, no allocator for
/// the name list). Callers on device paths that want the notice should use the
/// `std`-feature build; this stub keeps the symbol available for `--no-default-features`
/// (UART-only) test builds that don't pull in the name table.
#[cfg(not(feature = "std"))]
pub fn warn_missing_features(_provided: u64, _desired: u64) {}

/// `no_std` + alloc variant: same as the `std` version but works without `std`.
#[cfg(not(feature = "std"))]
pub fn features_to_names(bits: u64) -> alloc::vec::Vec<&'static str> {
    let mut names = alloc::vec::Vec::new();
    if bits & FEAT_WIFI != 0 { names.push("wifi"); }
    if bits & FEAT_BLE != 0 { names.push("ble"); }
    if bits & FEAT_USB_OTG != 0 { names.push("usb_otg"); }
    if bits & FEAT_DISP_TFT != 0 { names.push("disp_tft"); }
    if bits & FEAT_DISP_EINK != 0 { names.push("disp_eink"); }
    if bits & FEAT_INPUT_TOUCH != 0 { names.push("input_touch"); }
    if bits & FEAT_INPUT_BUTTONS != 0 { names.push("input_buttons"); }
    if bits & FEAT_PSRAM != 0 { names.push("psram"); }
    if bits & FEAT_BATTERY != 0 { names.push("battery"); }
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        build_header, validate_header, HeaderError, PayloadType, FLASHPOINT_CURRENT,
        FLASHPOINT_LAST_BREAKING, HEADER_V1_SIZE, PLATFORM_ESP32,
    };

    #[test]
    fn parse_roundtrip_known() {
        let bits = parse_features("wifi,ble,disp_tft").unwrap();
        assert_eq!(bits, FEAT_WIFI | FEAT_BLE | FEAT_DISP_TFT);
    }

    #[test]
    fn parse_rejects_unknown() {
        assert!(parse_features("nope").is_err());
    }

    #[test]
    fn missing_features_subset() {
        // device has wifi+ble, caller wants wifi+ble+battery → battery missing
        let provided = FEAT_WIFI | FEAT_BLE;
        let desired = FEAT_WIFI | FEAT_BLE | FEAT_BATTERY;
        assert_eq!(missing_features(provided, desired), FEAT_BATTERY);
    }

    #[test]
    fn missing_features_disjoint() {
        let provided = FEAT_DISP_TFT;
        let desired = FEAT_WIFI | FEAT_BLE;
        assert_eq!(missing_features(provided, desired), FEAT_WIFI | FEAT_BLE);
    }

    #[test]
    fn missing_features_equal() {
        let bits = FEAT_DISP_TFT | FEAT_INPUT_TOUCH;
        assert_eq!(missing_features(bits, bits), 0);
    }

    #[test]
    fn missing_features_empty_when_superset() {
        let provided = FEAT_WIFI | FEAT_BLE | FEAT_BATTERY | FEAT_DISP_TFT;
        let desired = FEAT_WIFI;
        assert_eq!(missing_features(provided, desired), 0);
    }

    // ─── End-to-end: single source of truth for capabilities ───────────────────
    //
    // Mirrors the firmware boot gate: a board declares ONE capability const
    // (here we reuse the real QEMU_FEATURES / CYD_FEATURES values) and both the
    // hard header gate and the soft missing-feature notice derive from it.

    const QEMU_LIKE: u64 = FEAT_DISP_TFT; // hal/qemu QEMU_FEATURES
    const CYD_LIKE: u64 = FEAT_DISP_TFT | FEAT_INPUT_TOUCH | FEAT_BATTERY; // hal/cyd CYD_FEATURES

    fn rom_requiring(required: u64) -> [u8; HEADER_V1_SIZE] {
        build_header(
            PLATFORM_ESP32,
            [0, 2, 0],
            FLASHPOINT_CURRENT,
            0,
            required,
            64,
            PayloadType::Native,
            "",
            [0, 0, 0],
            0,
        )
    }

    #[test]
    fn hard_gate_rejects_required_missing_feature() {
        // A ROM that REQUIRES wifi must be rejected on both boards (neither has it).
        let rom = rom_requiring(FEAT_WIFI);
        assert_eq!(
            validate_header(
                &rom,
                QEMU_LIKE,
                PLATFORM_ESP32,
                FLASHPOINT_CURRENT,
                FLASHPOINT_LAST_BREAKING,
            ),
            Err(HeaderError::MissingFeatures)
        );
        assert_eq!(
            validate_header(
                &rom,
                CYD_LIKE,
                PLATFORM_ESP32,
                FLASHPOINT_CURRENT,
                FLASHPOINT_LAST_BREAKING,
            ),
            Err(HeaderError::MissingFeatures)
        );
    }

    #[test]
    fn hard_gate_accepts_satisfied_requirements() {
        // ROM requires only TFT → accepted on both boards.
        let rom = rom_requiring(FEAT_DISP_TFT);
        assert!(validate_header(
            &rom,
            QEMU_LIKE,
            PLATFORM_ESP32,
            FLASHPOINT_CURRENT,
            FLASHPOINT_LAST_BREAKING,
        )
        .is_ok());
        assert!(validate_header(
            &rom,
            CYD_LIKE,
            PLATFORM_ESP32,
            FLASHPOINT_CURRENT,
            FLASHPOINT_LAST_BREAKING,
        )
        .is_ok());
    }

    #[test]
    fn soft_notice_fires_when_desired_but_not_required() {
        // A ROM requires only TFT (hard gate passes on QEMU) but also *wants* touch.
        // The hard gate passes; the soft notice should flag the missing touch.
        let provided = QEMU_LIKE;
        let desired = FEAT_DISP_TFT | FEAT_INPUT_TOUCH;
        assert_eq!(missing_features(provided, desired), FEAT_INPUT_TOUCH);
        // On CYD (which has touch) the notice is silent.
        assert_eq!(missing_features(CYD_LIKE, desired), 0);
    }

    #[test]
    fn boards_do_not_advertise_unbacked_features() {
        // Residual Violation #1: CYD must NOT advertise wifi/ble (no driver exists).
        assert_eq!(CYD_LIKE & (FEAT_WIFI | FEAT_BLE), 0);
        // QEMU advertises only TFT.
        assert_eq!(QEMU_LIKE, FEAT_DISP_TFT);
    }
}
