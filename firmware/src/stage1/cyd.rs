#[cfg(feature = "board-cyd")]
pub fn cyd_boot() -> ! {
    use common::Platform;
    use esp_idf_svc::hal::peripherals::Peripherals;
    use esp_idf_svc::sys as idf;

    let recovery_held = unsafe {
        // Configure IO0 as input with pull-up, then sample (active low).
        idf::gpio_config(&idf::gpio_config_t {
            pin_bit_mask: 1 << 0,
            mode: idf::gpio_mode_t_GPIO_MODE_INPUT,
            pull_up_en: idf::gpio_pullup_t_GPIO_PULLUP_ENABLE,
            pull_down_en: idf::gpio_pulldown_t_GPIO_PULLDOWN_DISABLE,
            intr_type: idf::gpio_int_type_t_GPIO_INTR_DISABLE,
        });
        idf::gpio_get_level(0) == 0
    };

    let peripherals = Peripherals::take().expect("Peripherals already taken");
    let platform = hal_cyd::CydPlatform::new(peripherals);

    // ── Anti-boot-loop guard ──────────────────────────────────────────────────
    // If the previous boot set the "boot started" flag in RTC slow memory but
    // never cleared it, that boot crashed (e.g. HardFault in the SD/exFAT mount
    // path). Don't loop — drop into recovery so the user can intervene.
    if crate::rtc_guard::rtc_guard::previous_boot_crashed() {
        log::error!("[stage1] BOOT FAILED — previous attempt crashed before ROM dispatch");
        common::recovery_main_with_status(&platform, "BOOT CRASHED - HOLD BOOT BTN TO RECOVER");
    }

    // ── Boot recovery gate (GRUB-style) ───────────────────────────────────────
    // Wait up to the configured timeout for any UART byte / hardware input. A
    // held BOOT button also forces recovery. The gate runs *before* SD mount so
    // it covers the "no SD" and "no flashpoint.rom" cases too.
    //
    // The timeout is read from inner (ESP-IDF) NVS because SdPlatform — which
    // routes nvs_* to the SD card — does not exist yet. A value of 0 disables
    // the gate (headless / automated devices).
    let gate_ms = platform
        .nvs_read(common::NVS_NS_BOOT, common::NVS_KEY_BOOT_GATE_MS)
        .ok()
        .and_then(|b| core::str::from_utf8(&b).ok().map(|s| s.trim().to_owned()))
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(common::DEFAULT_BOOT_GATE_MS);

    if recovery_held || common::boot_recovery_gate(&platform, gate_ms) {
        log::info!("[stage1] entering recovery mode (button held or gate key)");
        common::recovery_main(&platform);
    }

    // Gate passed — record that we are now in the risky part of boot. If we
    // HardFault before `clear_boot_started()` (called after ROM dispatch), the
    // next reset will see this flag and drop into recovery instead of looping.
    crate::rtc_guard::rtc_guard::mark_boot_started();

    // ── SD card is required ───────────────────────────────────────────────────
    log::info!("[stage1] SD mount...");
    let mut fs = match crate::fs::mount(&platform) {
        Ok(fs) => {
            log::info!("[stage1] SD mount ok");
            fs
        }
        Err(e) => {
            log::error!("[stage1] no SD card ({:?}) — SD is required for operation", e);
            common::recovery_main_with_status(&platform, "NO SD CARD - INSERT AND REBOOT");
        }
    };

    // ── Load + validate flashpoint.rom from the SD root ────────────────────────
    let rom = match crate::fs::read_file_to_vec(&mut *fs, "flashpoint.rom") {
        Ok(rom) => rom,
        Err(crate::fs::FsError::NotFound) => {
            log::error!("[stage1] flashpoint.rom not found at SD root");
            common::recovery_main_with_status(&platform, "NO flashpoint.rom ON SD - INSERT CARD");
        }
        Err(e) => {
            log::error!("[stage1] failed to read flashpoint.rom: {:?}", e);
            common::recovery_main_with_status(&platform, "SD READ ERROR - CHECK CARD");
        }
    };

    log::info!("[stage1] flashpoint.rom: {} bytes", rom.len());
    let (payload_offset, payload_len) = match common::check_rom(&rom, crate::hal::BOARD_FEATURES) {
        Ok(v) => v,
        Err(e) => {
            log::error!("[stage1] flashpoint.rom invalid: {:?}", e);
            let status = match e {
                common::HeaderError::MissingFeatures => "ROM NEEDS FEATURES THIS DEVICE LACKS",
                common::HeaderError::WrongPlatform => "ROM IS FOR A DIFFERENT DEVICE",
                common::HeaderError::ApiIncompatible => "ROM BUILT FOR INCOMPATIBLE VERSION",
                common::HeaderError::BadChecksum => "ROM CHECKSUM FAILED - CARD CORRUPT?",
                _ => "INVALID flashpoint.rom - SEE SERIAL",
            };
            common::recovery_main_with_status(&platform, status);
        }
    };
    log::info!(
        "[stage1] flashpoint.rom valid — payload at offset {}, len {}",
        payload_offset,
        payload_len
    );

    // ROM validated and about to be dispatched — boot has succeeded. Clear the
    // anti-loop flag so a normal reboot (e.g. from the runtime) won't be
    // mistaken for a crash on the next power-on.
    crate::rtc_guard::rtc_guard::clear_boot_started();

    // Wrap platform so nvs_* calls route to SD-backed tinykv stores.
    let sd_plat = crate::sd_platform::SdPlatform::new(&platform, fs);

    // ── Determine boot mode (default: wasm) ───────────────────────────────────
    let mode = sd_plat
        .nvs_read("flashpoint", "boot-mode")
        .ok()
        .and_then(|b| core::str::from_utf8(&b).ok().map(|s| s.trim().to_owned()))
        .unwrap_or_else(|| "wasm".into());

    log::info!("[stage1] boot mode = {}", mode);

    // Dispatch to the runtime. Actual ROM *execution* is not yet wired (the
    // runtime stubs drop to recovery), but the boot decision — read, validate
    // against BOARD_FEATURES, and select a runtime — is now real on hardware.
    match mode.as_str() {
        "lua" => crate::runtime::lua::boot(&sd_plat),
        _ => crate::runtime::wasm::boot(&sd_plat),
    }
}

