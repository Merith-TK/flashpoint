# Flashpoint — Agent Progress

## Phase 0: Foundation

### Step 0 — Generic / Host-Verifiable ✅ COMPLETE
- [x] Workspace `Cargo.toml` with all 7 members
- [x] `.gitignore`
- [x] `LICENSE-BOOT` (MIT) and `LICENSE-FLASH` (AGPL-3.0)
- [x] `spec/flashpoint-spec-v0.1.md`
- [x] `flashpoint-common/src/lib.rs` — header types, constants, validate_header, build_header, feature flags, ChipId, Event (9 tests pass)
- [x] `tools/src/main.rs` — mkrom pack + verify CLI (7 tests pass)
- [x] `xtask/src/main.rs` — build-rom, build-flash, flash subcommands
- [x] `stage1/build.rs` — BOOTROM_OFFSET/SIZE/NVS_OFFSET constants (3 tests pass)
- [x] `stage1/src/main.rs` — chainload logic, SD-first fallback to internal, error LED codes (hw stubs = todo!())
- [x] `flash-rom/src/hal/platform.rs` — Platform trait + FrameBuffer
- [x] `flash-rom/src/hal/esp32_cyd.rs` — CydPlatform struct, all methods stubbed todo!()
- [x] `flash-rom/src/capabilities.rs` — DEVICE_FEATURES = FEAT_DISPLAY_TFT | FEAT_INPUT_TOUCH
- [x] `boot-rom/src/main.rs` — stub entry reading PLATFORM_PTR_ADDR
- [x] `designdoc.md` updated — 64-byte header, feature flags §4.4, flash-rom/boot-rom boundary
- [x] ESP32 toolchain installed — espup, espflash v4.4.0, ldproxy v0.3.4, Xtensa Rust 1.93.0.0
- [x] `scripts/export-esp.sh` — portable env setup (uses $HOME)

### Step 0.5 — CYD Hardware Drivers ⬜ NOT STARTED
> Requires physical CYD board access. Do at PC, not SSH-from-phone.

- [ ] Verify CYD pin assignments from schematic (LCD, touch, SD, RGB LED)
- [ ] `.cargo/config.toml` — xtensa-esp32-espidf target, linker = ldproxy
- [ ] Add esp-idf-hal, esp-idf-sys, mipidsi, embedded-sdmmc deps to flash-rom/Cargo.toml
- [ ] Implement `CydPlatform` display methods (ILI9341 via mipidsi)
- [ ] Implement `CydPlatform` touch methods (XPT2046)
- [ ] Implement `CydPlatform` SD methods (embedded-sdmmc, SPI mode)
- [ ] Implement `CydPlatform` NVS methods (esp-idf-sys nvs)
- [ ] Implement `CydPlatform` trivial methods (chip_id, reboot, sleep_ms, battery_percent)
- [ ] Wire `stage1/src/main.rs` hw stubs (sd_init, flash_read, jump_to, publish_platform_ptr, error_led)
- [ ] Add stage1 Cargo.toml deps (esp-idf-sys, embedded-sdmmc, sha2 force-soft)

### Step 1 — On-Hardware Boot Test ⬜ BLOCKED on 0.5
- [ ] Build + flash stage1 + flash-rom to CYD via `cargo xtask flash`
- [ ] Test all 6 E2E scenarios from Plan 06
- [ ] Confirm boot time ≤ 3s, stage1 binary ≤ 64KB

---

## Recovery Mode Refactor — UART Console Access

### Architecture
- Core recovery logic lives in `common/src/lib.rs` (hardware-agnostic)
- HAL crates provide `uart_poll_byte()` for serial input on their UART
- HAL crates provide activation method (CYD: BOOT button, QEMU: no hardware trigger)
- All recovery paths (display + console) accept UART commands unless `no-uart-recovery` feature

### Changes
- [x] Add `uart_poll_byte()` to Platform trait in common
- [x] Add `no-uart-recovery` feature to common/Cargo.toml
- [x] Add unified `poll_recovery_input()` that checks both hardware events + UART
- [x] Add UART-to-Event mapping (w/s=up/down, enter=select, number keys=direct)
- [x] Refactor `recovery_display_menu` to use unified input + log menu state
- [x] Refactor `recovery_console` to be interactive UART menu
- [x] Add USB_MOUNT recovery menu item (FEAT_USB_OTG gated, stub)
- [x] Implement `uart_poll_byte` in hal-cyd (idf::uart_read_bytes)
- [x] Implement `uart_poll_byte` in hal-qemu (idf::uart_read_bytes)
- [x] Update docs/flashpoint/recovery-mode.md
- [x] Run `cargo test -p common` to verify

---

## Phase 1+: Kernel, Runtime, Shell — NOT STARTED
Plans exist in `.copilot/plans/07` through `15`.

---

## Violation #1 Fix — Single Source of Truth for Capabilities (2026-07-17) ✅ DONE

**Plan:** `docs/plans/16_fix-violation-1-feature-source-of-truth.md`

### What changed
- `hal/cyd/src/lib.rs`: `CYD_FEATURES` const (TFT|TOUCH|BATTERY); dropped WIFI/BLE (no driver). `features()` → const.
- `hal/qemu/src/lib.rs`: `QEMU_FEATURES` const (TFT only). `features()` → const.
- `firmware/src/main.rs`: deleted `DEVICE_FEATURES` const.
- `firmware/src/hal/mod.rs`: re-export `BOARD_FEATURES` per board.
- `firmware/src/stage1/{qemu,helpers}.rs`: gate uses `crate::hal::BOARD_FEATURES`.
- `common/src/features.rs`: `missing_features()` + `warn_missing_features()` (UART soft notice); + tests.
- `common/src/fs.rs`: `Box` import under `no_std` (unblocks UART-only build).

### Verification
- `cargo test -p common` → 10 pass. `cargo test -p xtask` → 12 pass.
- `cargo check -p common --no-default-features` → clean.
- **Committed 2026-07-19 (dcd479c).** ESP toolchain installed same session (espup + build-std), so
  `firmware` now compiles in-environment for both board-qemu and board-cyd.

### Lesson (for future sessions)
- When fixing "capability truth has no home": declare ONE const per board in the HAL crate; derive
  both the boot gate and `Platform::features()` from it. Never advertise a feature bit without a
  backing trait method. UART is the guaranteed fallback for boot/debug notices.

## Violation #4 Fix — xtask env var mismatch (2026-07-19) ✅ DONE

**Residual:** `xtask` set `FLASHPOINT_ROM`; firmware reads `FLASHPOINT_ROM_PATH` via
`include_bytes!(env!(...))` → emu-build/emu-run could never compile board-qemu firmware.

### What changed
- `xtask/src/main.rs`: `cmd_emu_build` now sets `FLASHPOINT_ROM_PATH` (correct name) and passes
  `-Zbuild-std=std,panic_abort` (prebuilt xtensa-esp32-espidf std isn't shipped; built from source).
- `firmware/src/stage1/qemu.rs`: error message now references `FLASHPOINT_ROM_PATH`.

### Verification (real, in-environment)
- `cargo xtask emu-build` → merged `emulator/flash.bin` produced.
- `cargo xtask emu-run` → QEMU boots full chain: `[stage1] header OK`, `checksum OK`,
  `boot_main` reaches event loop. Feature gate (Violation #1) exercised live.
- `firmware` board-cyd compiles → ready to flash the connected CYD.
- Committed as bca1541.

### Lesson (for future sessions)
- The esp toolchain (`+esp`) does NOT ship a prebuilt `xtensa-esp32-espidf` std; always build with
  `-Zbuild-std=std,panic_abort`. `firmware` builds must run from the `firmware/` dir so
  `firmware/.cargo/config.toml` (ldproxy linker) is picked up. Source `.env.sh` first.

## Hardware Boot Test — CYD (2026-07-19) ✅ ALIVE

Flashed `target/xtensa-esp32-espidf/release/firmware` (board-cyd, release) to the connected
CYD (ESP32 rev v3.1, 4MB flash, CH340 on `/dev/ttyUSB0`). Captured boot over serial.

### Result
- ESP-IDF v5.3.2 2nd-stage bootloader loads app from `factory` @ 0x10000.
- `FLASHPOINT v0.1.0 [CYD]` banner prints → board-cyd `main` + feature gate (`BOARD_FEATURES`)
  initialized, reaches the GPIO0 (boot/recovery button) probe.
- Log ends at `gpio: GPIO[0]| InputEn: 1 ...` — expected: `cyd_boot` is the stub path
  (Violation #2 not yet implemented); no SD probe / header validation / kernel dispatch yet.
- Confirms the firmware runs on real hardware and the toolchain/flash/monitor pipeline works.

### Serial access notes (no sudo)
- User is in `uucp` group but the shell session hadn't re-logged in; wrap espflash/reader with
  `sg uucp -c "..."`.
- `espflash monitor` fails ("Failed to initialize input reader") in non-interactive shells.
  Use a pyserial reader instead: open port @115200, pulse EN via `rts=True→False` (DTR=BOOT idle
  low), then read ~12s. CYD console = UART0 @ 115200.

### Next
- Violation #2: implement SD-probe → validate_header/verify_crc32 → dispatch in `cyd_boot` so the
  hardware path matches the proven QEMU chain.
