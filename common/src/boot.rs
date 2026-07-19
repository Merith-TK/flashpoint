use crate::constants::*;
use crate::error::HeaderError;
use crate::features::warn_missing_features;
use crate::gfx::{display_fill, display_text, text_x_center};
use crate::header::{validate_header, verify_crc32, FLASHPOINT_CURRENT, FLASHPOINT_LAST_BREAKING};
use crate::io::Platform;
use crate::types::Event;

#[cfg(feature = "test-image")]
const TEST_IMAGE: &[u8] = include_bytes!(env!("FLASHPOINT_TEST_IMAGE"));
#[cfg(feature = "test-image")]
const TEST_IMAGE_W: u16 = 128;
#[cfg(feature = "test-image")]
const TEST_IMAGE_H: u16 = 128;

#[allow(unreachable_code)]
pub fn boot_main(platform: &dyn Platform) -> ! {
    log::info!("[boot_main] starting");
    let w = platform.display_width();
    let h = platform.display_height();
    log::info!("[boot_main] display {}x{}", w, h);

    #[cfg(feature = "test-image")]
    {
        log::info!(
            "[boot_main] rendering orientation test image ({}x{})",
            TEST_IMAGE_W,
            TEST_IMAGE_H
        );
        display_fill(platform, 0x0000);
        let x_off = (w.saturating_sub(TEST_IMAGE_W)) / 2;
        let y_off = (h.saturating_sub(TEST_IMAGE_H)) / 2;
        let row_bytes = TEST_IMAGE_W as usize * 2;
        let mut row_buf = [0u8; 640];
        for img_y in 0..TEST_IMAGE_H {
            let screen_y = y_off + img_y;
            if screen_y >= h {
                break;
            }
            for i in (0..w as usize * 2).step_by(2) {
                row_buf[i] = 0;
                row_buf[i + 1] = 0;
            }
            let src_start = img_y as usize * row_bytes;
            let src_end = src_start + row_bytes;
            let dst_start = x_off as usize * 2;
            let dst_end = dst_start + row_bytes;
            if src_end <= TEST_IMAGE.len() && dst_end <= row_buf.len() {
                row_buf[dst_start..dst_end].copy_from_slice(&TEST_IMAGE[src_start..src_end]);
            }
            platform
                .display_flush(&crate::types::FrameBuffer {
                    y: screen_y,
                    data: &row_buf[..w as usize * 2],
                })
                .ok();
        }
        display_text(
            platform,
            x_off,
            y_off.saturating_sub(10),
            "TOP (USB?)",
            0xFFFF,
            0x0000,
        );
        let bottom_y = y_off + TEST_IMAGE_H + 2;
        if bottom_y + 8 <= h {
            display_text(platform, x_off, bottom_y, "BOTTOM", 0xFFFF, 0x0000);
        }
        log::info!("[boot_main] test image rendered — looping forever");
        loop {
            platform.sleep_ms(100);
        }
    }

    display_fill(platform, 0x000F);

    let title = "FLASHPOINT";
    let tx = text_x_center(w, title) as u16;
    display_text(platform, tx, h / 3, title, 0xFFFF, 0x000F);

    let sub = "NO ROM FOUND";
    let sx = text_x_center(w, sub) as u16;
    display_text(platform, sx, h / 3 + 16, sub, 0xFD20, 0x000F);

    let hint = "HOLD BOOT TO RECOVER";
    let hx = text_x_center(w, hint) as u16;
    display_text(platform, hx, h * 3 / 4, hint, 0x07E0, 0x000F);

    log::info!("[boot_main] render complete — entering event loop");
    loop {
        if let Some(Event::BtnSelect) = platform.poll_event() {
            crate::reboot(platform);
        }
        platform.sleep_ms(50);
    }
}

/// Validate a `flashpoint.rom` image in memory and return its `(payload_offset,
/// payload_len)` on success.
///
/// This is the hardware-agnostic core of the boot decision. It performs, in
/// order, exactly what the QEMU path does:
///
/// 1. `validate_header` — magic, platform compatibility, API-version range,
///    header terminator, **required-feature gate** against `device_features`,
///    payload length/type.
/// 2. `verify_crc32` — payload integrity.
/// 3. `warn_missing_features` — soft "degraded mode" notice (UART) if the ROM
///    wants features the device lacks (the hard reject for *required* missing
///    features already happened in step 1).
///
/// Both `qemu_boot` and `cyd_boot` call this so the validation logic lives in
/// exactly one place. Actual ROM *execution* is intentionally out of scope here
/// (the runtime stubs drop to recovery); this function only decides whether the
/// ROM is fit to hand to a runtime.
pub fn check_rom(data: &[u8], device_features: u64) -> Result<(usize, usize), HeaderError> {
    let payload_offset = validate_header(
        data,
        device_features,
        PLATFORM_ESP32,
        FLASHPOINT_CURRENT,
        FLASHPOINT_LAST_BREAKING,
    )?;

    let payload_len = u32::from_le_bytes(
        data[OFF_PAYLOAD_LEN..OFF_PAYLOAD_LEN + 4]
            .try_into()
            .unwrap(),
    ) as usize;

    verify_crc32(
        &data[..payload_offset],
        &data[payload_offset..payload_offset + payload_len],
    )?;

    // Soft notice: warn (UART) if the ROM wants features this device lacks.
    // The hard reject for *required* missing features already happened above.
    let rom_features = u64::from_le_bytes(
        data[OFF_REQUIRED_FEATURES..OFF_REQUIRED_FEATURES + 8]
            .try_into()
            .unwrap(),
    );
    warn_missing_features(device_features, rom_features);

    Ok((payload_offset, payload_len))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crc::crc32;
    use crate::header::build_header;
    use crate::types::PayloadType;

    /// Build a complete, valid ROM image (header + payload) for testing.
    fn make_rom(required_features: u64, payload: &[u8]) -> Vec<u8> {
        let checksum = crc32(payload);
        let hdr = build_header(
            PLATFORM_ESP32,
            [0, 2, 0],
            FLASHPOINT_CURRENT,
            0,
            required_features,
            payload.len() as u32,
            PayloadType::Native,
            "test.rom",
            [0, 0, 0],
            checksum,
        );
        let mut rom = hdr.to_vec();
        rom.extend_from_slice(payload);
        rom
    }

    // A representative device feature mask (mirrors CYD_FEATURES without depending
    // on the HAL crate, which common must not do).
    const TEST_FEATURES: u64 = FEAT_DISP_TFT | FEAT_INPUT_TOUCH | FEAT_BATTERY;

    #[test]
    fn check_rom_accepts_valid_image() {
        let payload = [0xDE, 0xAD, 0xBE, 0xEF];
        let rom = make_rom(0, &payload);
        let (off, len) = check_rom(&rom, TEST_FEATURES).unwrap();
        assert_eq!(off, HEADER_V1_SIZE);
        assert_eq!(len, payload.len());
    }

    #[test]
    fn check_rom_rejects_bad_magic() {
        let mut rom = make_rom(0, &[1, 2, 3]);
        rom[0] = 0xFF; // corrupt magic
        assert!(check_rom(&rom, TEST_FEATURES).is_err());
    }

    #[test]
    fn check_rom_rejects_missing_features() {
        let rom = make_rom(FEAT_WIFI, &[1, 2, 3]); // TEST_FEATURES lacks WIFI
        assert_eq!(
            check_rom(&rom, TEST_FEATURES),
            Err(HeaderError::MissingFeatures)
        );
    }

    #[test]
    fn check_rom_rejects_bad_checksum() {
        let mut rom = make_rom(0, &[1, 2, 3, 4]);
        // Flip a payload byte so the stored CRC no longer matches.
        let last = rom.len() - 1;
        rom[last] ^= 0xFF;
        assert_eq!(
            check_rom(&rom, TEST_FEATURES),
            Err(HeaderError::BadChecksum)
        );
    }
}
