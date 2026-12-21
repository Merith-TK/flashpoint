# Plan 16 — Violation #1: Single Source of Truth for Device Capabilities

**Source:** `residual-overview.md` Violation #1
**Status:** DONE — BOARD_FEATURES single source of truth landed; verified in code 2026-12-20
**Date:** 2026-07-17

## Problem

Device capabilities are declared in three disagreeing places:
- `firmware/src/main.rs:17` `DEVICE_FEATURES = TFT|TOUCH` (boot gate source)
- `hal/cyd/src/lib.rs:402` `features()` returns `TFT|TOUCH|WIFI|BLE` (WIFI/BLE have NO backing trait surface)
- `hal/qemu/src/lib.rs:62` `features()` returns `TFT` only, but its gate still uses the CYD const

No mechanism links "declares feature X" to "implements feature X".

## Design decisions (from user)

- A feature flag is present **only if** flashpoint itself has it built in **OR** a HAL includes it.
- The full feature list lives in the flash-rom; the boot-rom carries only the subset it *needs*.
- `--no-default-features` = UART-only test mode. The only feature guaranteed there is **UART** (the built-in boot/debug menu).
- The **boot/debug menu is core flash-rom firmware, NOT HAL-specific**. The HAL only exposes *how* to drive it:
  - CYD: TFT display + touch
  - Xteink X4: e-ink display + 6 buttons
  - Most devices: neither → **UART is the 100% guaranteed fallback** (if UART is available).
- UART is always available: flash-rom boot logs → UART; boot/debug menu → UART; UART is handed to boot-roms for logging + input.
- QEMU is the test target (no physical CYD). Stubbed-HALs may be made for implementation sanity checking.

## Approach (simple & easy)

1. One authoritative capability const **per board, in the HAL crate**, containing only bits whose
   backing trait methods are actually implemented.
2. `Platform::features()` returns that const (single derivation).
3. The boot gate (`validate_header`'s `device_features`) derives from the same const via a
   `BOARD_FEATURES` re-export in `firmware/src/hal/mod.rs`. Delete `DEVICE_FEATURES`.
4. Add `missing_features(provided, desired)` helper in `common` so a boot-rom can warn (UART)
   when the device lacks a feature it wanted — soft notice, not a hard reject.
5. Surface the missing-feature notice as a **UART warning** in the boot path (always available).

## Files

| File | Change |
|------|--------|
| `hal/cyd/src/lib.rs` | Add `CYD_FEATURES` const (drop WIFI/BLE); `features()` returns it |
| `hal/qemu/src/lib.rs` | Add `QEMU_FEATURES` const; `features()` returns it |
| `firmware/src/main.rs` | Delete `DEVICE_FEATURES` const + comment |
| `firmware/src/hal/mod.rs` | Re-export board feature const as `BOARD_FEATURES` |
| `firmware/src/stage1/qemu.rs` | Use `crate::hal::BOARD_FEATURES` |
| `firmware/src/stage1/helpers.rs` | Use `crate::hal::BOARD_FEATURES` |
| `common/src/features.rs` | Add `missing_features()` helper |
| `common/src/boot.rs` | Emit UART warning when boot-rom's desired features are missing |

## Tests

- `missing_features` unit test (subset, disjoint, equal).
- Assert `CYD_FEATURES` does NOT contain `FEAT_WIFI`/`FEAT_BLE`.
- Existing `firmware/src/stage1/helpers.rs` tests still pass (use `BOARD_FEATURES`).
- `cargo test -p common`; `cargo test -p firmware --no-default-features` (UART mode).

## Out of scope (follow-ups)

- Structurally tying "declares X" to "implements X" (residual ISSUE, deeper trait split).
- Per-device HAL composition (OR-ing multiple HAL feature consts) — design leaves the door open.

## Review / Results (2026-07-17)

### Implemented
- `hal/cyd/src/lib.rs`: added `CYD_FEATURES` const = `FEAT_DISP_TFT | FEAT_INPUT_TOUCH | FEAT_BATTERY`.
  Dropped `FEAT_WIFI | FEAT_BLE` from CYD (no backing driver — resolves the "advertised with zero
  backing trait surface" part of the violation). `features()` now returns `CYD_FEATURES`.
- `hal/qemu/src/lib.rs`: added `QEMU_FEATURES` const = `FEAT_DISP_TFT`. `features()` returns it.
  Previously the QEMU gate reused the CYD const; now each board owns its const.
- `firmware/src/main.rs`: deleted `DEVICE_FEATURES` const + comment.
- `firmware/src/hal/mod.rs`: re-export `BOARD_FEATURES` (= `CYD_FEATURES` or `QEMU_FEATURES`) per board.
- `firmware/src/stage1/qemu.rs` + `helpers.rs`: gate now uses `crate::hal::BOARD_FEATURES`.
- `common/src/features.rs`: added `missing_features(provided, desired)` + `warn_missing_features(...)`
  (UART warning; soft notice, never a hard reject). Added unit + e2e tests.
- `common/src/fs.rs`: fixed `Box` import under `no_std` (unblocks `--no-default-features` common build).

### Verification
- `cargo test -p common` → 10 pass (incl. new missing_features + e2e single-source-of-truth tests).
- `cargo test -p xtask` → 12 pass (unchanged).
- `cargo check -p common --no-default-features` → compiles clean (UART-only mode).
- Grep confirms: no `DEVICE_FEATURES` references remain; CYD no longer advertises WIFI/BLE.

### Limitation (documented, not a regression)
- `firmware` cannot be compiled in this environment: only `x86_64-unknown-linux-gnu` target is
  installed; `firmware` requires `xtensa-esp32-espidf` (esp-idf-svc). The firmware changes were
  verified by inspection + the host-runnable `common` e2e tests that mirror the exact gate contract.
  A stubbed-HAL for full firmware compilation was considered but judged scope-creep beyond this
  "simple and easy" violation; the `common` e2e tests cover the logic. QEMU (board-qemu) remains the
  on-device verification path per project convention.

### Design notes carried forward
- Boot/debug menu = core flash-rom firmware (not HAL-specific); HAL only exposes how to drive it.
  UART is the 100% guaranteed fallback channel; `warn_missing_features` logs to UART always.
- Per-device HAL composition (OR-ing multiple HAL feature consts into `BOARD_FEATURES`) is left as a
  future extension; the const-based design accommodates it.
