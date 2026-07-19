# Flashpoint Recovery Mode

Every Flashpoint device boots through a **GRUB-style recovery gate**: on power-on it
waits `DEFAULT_BOOT_GATE_MS` (5 s) for any UART byte or hardware input. If input
arrives, it drops into the recovery menu instead of continuing the normal boot.
Otherwise it proceeds to load the ROM.

Recovery mode is also entered by holding the **BOOT button (IO0)** while the device
powers on or resets, and automatically when the boot prerequisites are missing (no SD
card, or no `flashpoint.rom` at the SD root).

**UART console access is always active** in recovery mode (both display-equipped and
console-only paths) unless explicitly disabled via the `no-uart-recovery` build feature.

---

## Architecture

- **Core recovery logic** lives in `common/src/recovery.rs` — fully hardware-agnostic.
  - `boot_recovery_gate(platform, timeout_ms)` — the GRUB-style boot gate (returns
    `true` if the user requested recovery; `timeout_ms == 0` disables it).
  - `recovery_main(platform)` — full recovery menu (display + UART).
  - `recovery_main_with_status(platform, status)` — recovery menu with a persistent
    status notice (used for "NO SD CARD" / "NO flashpoint.rom" cases).
  - `poll_recovery_input()` — unified input (hardware events + UART bytes).
- **HAL-specific activation**: how recovery mode is entered is defined per-board in
  `firmware/src/stage1/cyd.rs` (CYD) and `firmware/src/stage1/qemu.rs` (QEMU). Both
  run the boot gate before mounting the SD card.
- **HAL-specific control**: `uart_poll_byte()` on the Platform trait provides serial
  input; each HAL implements it for its UART hardware.

---

## Boot Recovery Gate

On every boot, before the SD card is mounted, the device logs:

```
[stage1] recovery gate: press any key within 5s to enter recovery
```

- Any UART byte **or** hardware/touch event during the window cancels the boot and
  enters the recovery menu (GRUB-style — the timer stops on first input).
- If the window elapses with no input, the device continues the normal boot.
- The BOOT button (IO0) held at reset also forces recovery, independent of the gate.
- The gate timeout is read from NVS (`flashpoint` / `boot-gate-ms`) and defaults to
  `DEFAULT_BOOT_GATE_MS` (5000 ms). A value of `0` disables the gate entirely — for
  headless / automated devices that must boot without delay.
- When the window elapses with no input, the device logs
  `[stage1] recovery gate: 5s elapsed, no input — continuing boot` and proceeds.

---

## Display Blank on Reboot

Every reboot (recovery menu REBOOT, the `no-uart-recovery` auto-test path, and the
QEMU "NO ROM FOUND" screen) routes through a universal `common::reboot()` helper that
**blanks the display before restarting**, so the user does not see a frozen last frame
during the reset.

- To keep the last frame on screen across a reset, set NVS `flashpoint` /
  `no-reset-disp` (any value). This is a universal, display-capable-HAL feature.
- The blank is best-effort: platforms without a display, or with an unsupported
  `display_clear`, log a warning and still reboot.

---

## Entry Conditions

| Condition | Behaviour |
|-----------|-----------|
| Any key during the 5 s boot gate | Enters recovery immediately |
| BOOT button held at reset | Enters recovery immediately, skips ROM search |
| No SD card mounted | Enters recovery with status `NO SD CARD - INSERT AND REBOOT` |
| SD mounted but no `flashpoint.rom` at root | Enters recovery with status `NO flashpoint.rom ON SD - INSERT CARD` |
| `flashpoint.rom` read error | Enters recovery with status `SD READ ERROR - CHECK CARD` |
| `flashpoint.rom` header invalid | Enters recovery with a specific status: `ROM NEEDS FEATURES THIS DEVICE LACKS`, `ROM IS FOR A DIFFERENT DEVICE`, `ROM BUILT FOR INCOMPATIBLE VERSION`, `ROM CHECKSUM FAILED - CARD CORRUPT?`, or `INVALID flashpoint.rom - SEE SERIAL` |
| `flashpoint.rom` valid | Boot decision passes; dispatched to the selected runtime (wasm/lua) |

All automatic entry paths display a **persistent notice** and do **not** reboot-loop —
the device stays in recovery until the user intervenes (inserts SD / ROM, or selects
REBOOT).

---

## Boot Decision (ROM validation)

On CYD, `cyd_boot` now performs the full boot decision that was previously only on
QEMU: it mounts the SD card, reads `flashpoint.rom` from the root, and runs it through
`common::check_rom()` — which validates the header against `BOARD_FEATURES` (magic,
platform, API-version range, **required-feature gate**, payload type/length), verifies
the CRC32, and emits a soft "degraded mode" warning if the ROM wants features the
device lacks. A valid ROM is dispatched to the runtime selected by the `boot-mode` NVS
key (default `wasm`). Actual ROM *execution* is still a stub (the runtime drops to
recovery), but the read → validate → dispatch chain is real on hardware.

---

## UART Console Access

All recovery mode paths retain full UART serial interaction. A user connected via serial monitor can:

- **Navigate**: `w`/`k` = up, `s`/`j` = down
- **Select**: `Enter`, `Space`
- **Direct select**: number keys `1`-`9` to run a menu item directly
- **Back**: `q` or `ESC`

The menu state is logged over UART on every selection change, so a serial user always sees the current options and active selection.

To disable UART recovery interaction at build time, enable the `no-uart-recovery` feature on the `common` crate. When disabled:
- Display path: only touch/button input accepted
- Console path: runs basic hardware tests automatically and reboots after 3 seconds

---

## Display

On devices with a TFT display (`FEAT_DISP_TFT`), recovery renders a **colour-banded menu**:

- Each menu item occupies an equal horizontal band across the full screen width
- The **active (selected) item** is shown at full brightness with **black text**
- **Inactive items** are shown at ~25% brightness with **white text**
- Labels are 8×8 pixel bitmap text, horizontally centred within each band
- Navigation uses `BtnUp` / `BtnDown` events; confirm with `BtnSelect`
- UART commands work simultaneously alongside touch/button input

On devices without a display, recovery runs an **interactive UART menu**: logs menu items with numbers over serial and accepts UART commands for navigation and selection.

---

## Menu Items

### Implemented

#### DISPLAY TEST
- Fills the screen with 5 sequential full-screen stripes: red, green, blue, white, black
- Holds each colour for a combined ~2 seconds then returns to the menu
- Purpose: verify display hardware and all colour channels work correctly

#### TOUCH TEST
- Fills screen with a colour corresponding to the last touch event direction
- Up=cyan, Down=red, Left=blue, Right=green, neutral=dark grey
- Auto-exits after 5 seconds or immediately on `BtnSelect`
- Purpose: verify touchscreen axes and event mapping

#### LED TEST
- Cycles the onboard RGB LED through: red → green → blue → yellow → white → off
- Each step held for 400 ms
- Gracefully skips if `led_rgb()` returns `NotSupported`
- Purpose: verify RGB LED wiring and active-low drive

#### REBOOT
- Logs reboot intent, waits 500 ms, calls `platform.reboot()`
- Always the last item in the list

---

### Planned / Stub

#### WIFI AP RECOVERY *(requires `FEAT_WIFI`)*
- Only shown on WiFi-capable devices
- Intended to start a soft AP named `flashpoint-recovery` with an open HTTP file server
- Allows drag-and-drop ROM upload from a browser without needing a serial connection or SD card
- Status: stub in place, logs "not yet implemented"

#### USB MOUNT SD *(requires `FEAT_USB_OTG`)*
- Only shown on devices with USB OTG support
- Exposes the SD card as a USB mass storage device so the user can transfer ROMs to/from the SD card without removing it physically
- Boot-ROMs may implement their own take on SD/USB file transfer via host API instead of relying on this recovery menu implementation
- Status: stub in place, logs "not yet implemented"

#### SD FORMAT / REPAIR
- Detect and optionally reformat the SD card if the filesystem is corrupt
- Requires `FEAT_SD` capability flag (not yet defined)

#### NVS WIPE
- Clear all NVS namespaces (saved settings, WiFi credentials, user data)
- Requires a confirmation step before executing

#### FIRMWARE UPDATE (OTA)
- Flash a new `firmware.bin` from SD card or WiFi AP
- Requires bootloader OTA partition support

#### INFO / DIAGNOSTICS
- Display chip ID, MAC address, flash size, free heap, SDK version
- Useful for support and debugging without a serial monitor

---

## Colour Palette

| Item | Active (RGB565) | Inactive |
|------|----------------|----------|
| DISPLAY TEST | `0xF81F` magenta | dimmed magenta |
| TOUCH TEST | `0x07FF` cyan | dimmed cyan |
| LED TEST | `0xFFE0` yellow | dimmed yellow |
| WIFI AP | `0x001F` blue | dimmed blue |
| USB MOUNT SD | `0x07E0` green | dimmed green |
| REBOOT | `0xF800` red | dimmed red |

Dimming is applied by right-shifting each channel 2 bits: `r>>2, g>>2, b>>2`.

---

## Build Features

| Feature | Effect |
|---------|--------|
| *(default)* | UART console active in all recovery paths |
| `no-uart-recovery` | Disables UART input in recovery; display path is touch-only, console path auto-tests and reboots |
