# Flashpoint — Work Session Handoff (Violation #1 + Roadmap)

> **Purpose:** Self-contained record of what was reviewed, decided, and implemented in this
> session. The workspace is being relocated, so this document is written to stand alone —
> an agent dropping into the new location should be able to continue from here.
>
> **Date:** 2026-07-17
> **Author:** build agent (opencode hy3-free)
> **Scope of session:** Reviewed `residual-overview.md`, planned and implemented **Violation #1**
> (single source of truth for device capabilities).

---

## 1. Project at a glance

Flashpoint is an open embedded OS for ESP32 devices: boot from SD card, display output,
cannot brick the device.

- **Stack:** Rust (2021 edition), cargo workspace, `esp-idf-svc`/`embuild` for device targets,
  `xtask` for orchestration.
- **Shared lib (`common`):** `no_std`-capable. ROM header format + validation, `Platform` trait
  (HAL contract), feature flags, gfx, recovery UI.
- **`firmware` (the flash-rom):** Stage 1 chainloader + per-board HAL drivers. Built per-board
  via cargo features: `board-cyd` (default) or `board-qemu`.
- **`kernel`:** the boot-rom payload (hardware-agnostic OS), loaded by Stage 1.
- **`xtask`:** host CLI for building/flashing/emulating.
- **HALs:** `hal/cyd` (ESP32-2432S028R Cheap Yellow Display), `hal/qemu` (emulator).
- **Spec:** `docs/spec/flashpoint-spec-v0.2.md` is the canonical design doc.

### Key invariants (from the spec)
- HAL (`Platform` trait) is the ONLY hardware-aware code; kernel/boot-rom is fully portable.
- Feature check `(device_features & required) == required` runs before any ROM code executes.
- Security-sensitive data never leaves internal flash (KernelFS = ESP-IDF NVS on chip).
- Stage 1 cannot brick the device; every validation failure falls back.
- Boot priority: recovery key → SD `flashpoint.rom` → `flashpoint_user` slot → `flashpoint_rom`
  slot → recovery menu.
- DRAM is not executable on ESP32; native ROMs run via XIP from flash only.

### Test / build commands
```
cargo test -p common
cargo test -p xtask
cargo test -p firmware --no-default-features   # UART-only mode (see §3)
cargo xtask emu-run                          # QEMU full boot (board-qemu)
cargo xtask build-flash --board esp32-cyd    # device
```

> **Toolchain note:** This session's sandbox had a **host-only** Rust toolchain
> (`x86_64-unknown-linux-gnu`, cargo 1.97.1). The `xtensa-esp32-espidf` target was NOT
> installed, so `firmware` (which depends on `esp-idf-svc`) could not be compiled here.
> `common` and `xtask` build & test fine on host. QEMU (`board-qemu`) is the on-device
> verification path and requires the esp target.

---

## 2. The residual-overview audit (full violation list)

Source: `residual-overview.md` (appended findings, 2026-07-15). The first three violations
share one root cause: **capability truth has no single home.** Fixing #1 unblocks the honest
version of everything else.

### VIOLATIONS (in order)
1. **Single source of truth (capabilities).** `firmware/src/main.rs:17` `DEVICE_FEATURES`,
   `hal/cyd/src/lib.rs:402` `features()` (advertises WIFI/BLE with no driver), and
   `hal/qemu/src/lib.rs:62` `features()` (gate still reuses CYD const) disagree.
   → **FIXED THIS SESSION.** See §4.
2. **Hardware boot path lacks chainload.** `firmware/src/stage1/cyd.rs:26-51` reads a
   `boot-mode` string and jumps to a stub runtime — no SD `flashpoint.rom` probe, no header
   validation, no feature check, no ROM slots. The spec's central invariant only exists on QEMU.
   → **MOSTLY ADDRESSED THIS SESSION.** The CYD boot path now mounts the SD, reads
   `flashpoint.rom` from the root, and runs it through `common::check_rom()` (shared with QEMU)
   which validates the header against `BOARD_FEATURES`, verifies CRC32, and warns on missing
   (desired) features. Invalid/again-missing ROMs drop to `recovery_main_with_status` with a
   specific notice (missing features / wrong platform / incompatible version / bad checksum /
   SD read error). A valid ROM is dispatched to the `boot-mode`-selected runtime (wasm/lua).
   The **only** remaining gap is actual ROM *execution* — the runtime stubs (`runtime/wasm.rs`,
   `runtime/lua.rs`) still log and drop to recovery rather than loading/jumping to the payload.
3. **NVS security model inverted.** `firmware/src/sd_platform.rs:33-43` + `hal/cyd/src/storage.rs:1-18`
   redirect all `nvs_*` to plaintext hex files on untrusted SD; real NVS stubbed to `Err`.
   KernelFS trust boundary does not exist.
4. **xtask env var mismatch.** `xtask/src/main.rs:414` sets `FLASHPOINT_ROM`; source reads
   `env!("FLASHPOINT_ROM_PATH")`. `emu-build`/`emu-run` can't compile the board-qemu firmware.
5. **Silent no-op `--embed-boot` flag.** `xtask/src/main.rs:358` sets `BOOTROM_BIN` but nothing
   consumes it; firmware is produced with no embedded ROM.
6. **exFAT `open()` consumes the filesystem.** `firmware/src/fs/exfat.rs:55` `self.inner.take()`
   is never restored → second `open`/`exists` permanently fails.
7. **Recovery touch-calib lockup.** `common/src/recovery.rs:161,457-489` adds `TouchCalib`
   whenever a display exists (not gated on `FEAT_INPUT_TOUCH`); sample loop hangs on
   `poll_touch_xy()` default `None`. A display+buttons port (X4 target) hangs with no exit.
8. **Dead calibration feature.** `common/src/recovery.rs:575` + `hal/cyd/src/input.rs:36` —
   calibration is saved (`fp-hal/touch-cal`) but `TouchCal::from_bytes` has zero callers;
   `CydPlatform::new` always uses defaults. Collected, confirmed, never applied.
9. **DRAM boot address.** `firmware/src/stage1/helpers.rs:11,17` returns `0x3FFB_8000+offset`
   (DRAM) for a validated ROM — impossible per spec §13.2. `flash_xip_addr` defined, never used.
10. **Wrong-project agent docs.** `CLAUDE.md:56-58` + `.github/copilot-instructions.md` are Go
    boilerplate (`vendor/`, GOPATH) for a different codebase.
11. **Doc truthfulness.** Spec §11.2 + README describe crates/files that don't exist
    (`flash-rom`, `boot-rom`, `stage1`, `tools`, `capabilities.rs`, `hal/esp32_cyd.rs`,
    `partitions_cyd.csv`, `HANDOFF.md`). Plans index marks phantom artifacts complete.

### ISSUES (non-blocking, noted for later)
- **ISSUE:** `common/src/io.rs:37-120` — every `Platform` method has a permissive default, so an
  incomplete HAL compiles and fails at runtime. (Deeper fix than #1; tie "declares X" to
  "implements X".)
- **ISSUE:** `firmware/src/fs/mod.rs:36-77` — MBR entry 0 assumed FAT/exFAT, but spec §2.3 puts
  raw `card-ram` (0xDA) first. Spec-formatted card fails to mount.
- **ISSUE:** `kernel/src/main.rs:20` + `common/src/constants.rs:36` — `&dyn Platform` fat pointer
  passed through fixed DRAM addr `0x3FFB_0000`; vtable layout not guaranteed stable across
  independently-compiled binaries. Needs `#[repr(C)]` function table + reserved linker region.
- **ISSUE:** `hal/cyd/src/lib.rs:330,342` — `sd_read/write_sectors` silently truncate
  non-512-multiple buffers.
- **ISSUE:** `firmware/src/sd_config.rs:52-72` — corrupt store silently loads empty `TinyKV`,
  next write destroys all keys; no log of path/cause.
- **ISSUE:** `firmware/src/sd_config.rs:96-99` — key-not-found and real I/O error both map to
  `NvsError`; callers can't distinguish.
- **ISSUE:** `xtask/src/main.rs:334,556-559` — `esp32s3-xteink`/`rp2040` accepted but build
  wrong/impossible targets (no HAL mapping / wrong architecture).
- **ISSUE:** `common/src/gfx.rs:7` — `ROW_BUF` 640 bytes; width > 320 panics; hard-codes RGB565
  (can't express e-ink X4 target).
- **ISSUE:** `scripts/export-esp.sh:1-2` vs `xtask` — hardcoded dated toolchain paths vs glob
  discovery; drift on first toolchain update.
- **ISSUE:** `hal/qemu/src/display.rs:15-19` — QEMU reports 320×240; CYD is 240×320. Test
  parity exercises wrong geometry.

### SMELLS (noted, lower priority)
- `hal/qemu/refactor_qemu.py` — committed codegen script with stale embedded source copies.
- `common/src/recovery.rs` (721 lines) — full interactive app (XPT2046-specific wizard, NVS key
  layout) leaked above the HAL boundary into the "hardware-agnostic" crate.
- `common/src/recovery.rs:582` — `"SD FAILED"` message for an `nvs_write` error; wrong on any
  platform with real NVS.
- `firmware/src/sd_platform.rs` — 20-method hand-written forwarding proxy; new trait methods with
  defaults silently fail to forward.
- `hal/cyd/src/lib.rs:107-360` — six `mem::transmute` to fabricate `'static`; only first has a
  SAFETY comment.
- `hal/cyd/src/input.rs:57-58` — `debounce_ms` written, never read; `map_to_event` never returns
  `None`.
- `hal/cyd/src/lib.rs:307-326` — `led_rgb(u8,u8,u8)` thresholds to on/off; implies 24-bit,
  delivers 3-bit.
- `common/src/constants.rs:30` — `HEADER_V1_SIZE` names the v2 header (spec §4.1 calls it v2).
- `hal/cyd/src/lib.rs:170-172` — comment claims cal path `/.flashpoint/nvs/fp-hal.bin`; impl writes
  `nvs-fp-hal.bin` at SD root.

---

## 3. Design decisions made this session (user-directed)

These are **project-direction decisions**, not just code notes. Carry them forward.

1. **A feature flag is present ONLY if** flashpoint itself has it built in **OR** a HAL includes it.
   No feature bit without a backing implementation.

2. **The full feature list lives in the flash-rom; the boot-rom carries only the subset it *needs*.**
   The boot-rom declares `required_features` in its header; the flash-rom publishes what it provides.
   The loader enforces `(provided & required) == required` before any ROM code runs (hard reject).

3. **`--no-default-features` = UART-only test mode.** The ONLY feature guaranteed in that mode is
   **UART** — i.e. the built-in boot/debug menu. It is NOT a "no features" build; it's the
   minimal-interaction build where UART is the sole I/O channel.

4. **The boot/debug menu is CORE flash-rom firmware, NOT HAL-specific.** The HAL only exposes
   *how* to drive the menu:
   - CYD: TFT display + touch
   - Xteink X4: e-ink display + 6 buttons
   - Most devices: neither → **UART is the 100% guaranteed fallback** (when UART is available).

5. **UART is always available as a channel:** flash-rom boot logs → UART; boot/debug menu → UART;
   UART is handed down to boot-roms for their logging + input. A missing-feature notice therefore
   always has a safe place to go (UART), even on a display-less device.

6. **Boot-roms can warn (not just hard-fail) about missing features.** If a ROM *wants* a feature
   the device lacks but doesn't strictly *require* it, the flash-rom emits a UART warning
   ("we noticed you are missing this feature, we won't be able to do all our things") and runs
   degraded — rather than bricking or silently omitting.

7. **HALs come in two forms** (for future per-device composition):
   - *Prebuilts* — CYD, QEMU, consumer devices: a board with specific hardware already on it.
   - *Per-device* — a specific device installed onto a bare ESP32 (e.g. a display on unused GPIO
     pins), included in the flash-rom. The const-based capability design leaves room to OR together
     multiple HAL feature consts into one `BOARD_FEATURES`.

8. **QEMU is the test target** (no physical CYD in this environment). Stubbed-HALs are permitted
   for implementation sanity but were judged scope-creep for #1 (the `common` e2e tests covered
   the logic instead).

---

## 4. Violation #1 — IMPLEMENTED

**Plan file:** `docs/plans/16_fix-violation-1-feature-source-of-truth.md`
**Agent log:** `.agent/claude/todo.md` (Violation #1 section)

### The fix
One authoritative capability const **per board, in the HAL crate**. Both the boot gate
(`validate_header`'s `device_features`) and `Platform::features()` derive from it. Deleted the
firmware-level `DEVICE_FEATURES` const. Added a soft missing-feature notice over UART.

### Files changed
| File | Change |
|------|--------|
| `hal/cyd/src/lib.rs` | Added `CYD_FEATURES = FEAT_DISP_TFT \| FEAT_INPUT_TOUCH \| FEAT_BATTERY`. **Dropped `FEAT_WIFI \| FEAT_BLE`** (no driver existed). `features()` returns the const. |
| `hal/qemu/src/lib.rs` | Added `QEMU_FEATURES = FEAT_DISP_TFT`. `features()` returns it (gate no longer borrows CYD's const). |
| `firmware/src/main.rs` | Deleted `DEVICE_FEATURES` const + comment. |
| `firmware/src/hal/mod.rs` | Re-exports `BOARD_FEATURES` (= `CYD_FEATURES` or `QEMU_FEATURES`) per board feature. |
| `firmware/src/stage1/qemu.rs` | Gate uses `crate::hal::BOARD_FEATURES`; after validation, reads ROM `required_features` and calls `warn_missing_features`. |
| `firmware/src/stage1/helpers.rs` | Gate uses `crate::hal::BOARD_FEATURES`. |
| `common/src/features.rs` | Added `missing_features(provided, desired)` + `warn_missing_features(...)` (UART soft notice). Added unit + e2e tests. |
| `common/src/fs.rs` | Fixed `Box` import under `no_std` (unblocks the `--no-default-features` UART-only build). |

### Verification (this session)
- `cargo test -p common` → **10 pass** (new `missing_features` + end-to-end single-source-of-truth
  tests proving the hard gate rejects missing *required* features and the soft notice fires for
  *desired-but-absent* ones).
- `cargo test -p xtask` → **12 pass** (unchanged).
- `cargo check -p common --no-default-features` → clean (UART-only mode now compiles).
- Grep confirms: **zero** `DEVICE_FEATURES` references remain; CYD no longer advertises WIFI/BLE.

### Limitation (documented, not a regression)
`firmware` could not be compiled here (no `xtensa-esp32-espidf` target). The firmware changes were
verified by inspection + the host-runnable `common` e2e tests that mirror the exact gate contract.
QEMU (`board-qemu`) remains the on-device verification path.

### New public API (for callers / future work)
```rust
// common::features
pub fn missing_features(provided: u64, desired: u64) -> u64   // desired & !provided
pub fn warn_missing_features(provided: u64, desired: u64)        // UART warn if any missing
// (no_std stub of warn_missing_features emits nothing but keeps the symbol)
```

---

## 5. Recommended next steps (in order)

> **Progress (2026-07-19):** Violation #1 committed (dcd479c). Violation #4 **FIXED & VERIFIED**
> (bca1541) — `cargo xtask emu-build`/`emu-run` now boot the full chain in QEMU; board-cyd compiles.
> The ESP toolchain is **installed in-environment** (espup + build-std), so `firmware`/`kernel` now
> build here for real. Re-prioritize accordingly.

1. **Violation #2** — Implement the SD-probe → `validate_header`/`verify_crc32` → dispatch chain
   in `cyd_boot` (`firmware/src/stage1/cyd.rs`), sharing the logic proven in `qemu.rs`. This is
   where the spec's central invariant ("feature check before any ROM code") gets real on hardware.
   *Note:* Violation #4 is now resolved, so the QEMU path compiles; #9 (XIP boot address) still
   ideally precedes native payloads on real hardware.
2. ~~**Violation #4** — Align `xtask` `FLASHPOINT_ROM` ↔ source `FLASHPOINT_ROM_PATH`.~~ **DONE (bca1541).**
3. **Violation #3** — Decide NVS trust model: restore ESP-IDF NVS for secure namespaces + SD tinykv
   for non-sensitive config, OR rewrite spec §7 to match reality. Design decision needed from user.
4. **Violation #11 / #10** — Doc truthfulness + wrong-project agent docs. Cheapest, highest
   agent-productivity payoff per the residual doc. Update spec §11.2, README crate table, plans
   index; replace Go boilerplate in `CLAUDE.md` with Flashpoint orientation.
5. **Violation #5** — Either implement `--embed-boot` or remove the lying flag.
6. **Violation #6, #7, #8** — exFAT `open` restore, recovery touch-calib gating + cancel path,
   apply saved calibration.
7. **Violation #9** — Route native payloads through XIP; delete/use `flash_xip_addr`.
8. **ISSUE (deep):** tie "declares feature X" to "implements X" in the `Platform` trait (split
   required core methods from capability extensions). This is the structural follow-up to #1.

---

## 6. Environment / build notes for the new location

- **ESP toolchain is now INSTALLED in-environment** (as of 2026-07-19): `espup install --targets esp32`
  produced the `+esp` toolchain (Rust 1.95.0.0) with GCC + LLVM. `firmware`/`kernel` now build here.
- **Critical build incantation** (the prebuilt `xtensa-esp32-espidf` std is NOT shipped — build from source):
  ```sh
  source .env.sh
  cd firmware
  export FLASHPOINT_ROM_PATH="$PWD/../flashpoint.rom"   # board-qemu only
  cargo +esp build --target xtensa-esp32-espidf --no-default-features --features board-qemu -Zbuild-std=std,panic_abort
  ```
  - Must run from `firmware/` so `firmware/.cargo/config.toml` (ldproxy linker) is picked up.
  - `cargo xtask emu-build` / `emu-run` / `build-flash` / `flash` now do all of this for you
    (incl. `-Zbuild-std`). The `flash`/`build-flash` path was previously broken (missing
    `-Zbuild-std`); fixed 2026-07-19.
- **Device console tasks** (2026-07-19): `cargo xtask console` (interactive minicom),
  `cargo xtask console-capture` (non-interactive pyserial reader — agent/CI path, no TTY),
  `cargo xtask flash-monitor` (flash + open console). `console-capture` is what lets the agent
  read the device without an interactive terminal. `scripts/console-capture.py` is the backend.
- **Serial permissions:** CH340 = `/dev/ttyUSB0`, `root:uucp` 0660. `scripts/99-flashpoint.rules`
  (CH340 + CP210x + CH9102 → `uucp`, 0660) installed by `scripts/install-deps.sh` (root) grants
  direct access. Otherwise wrap with `sg uucp -c "..."`. `espflash monitor` needs an interactive
  TTY and fails in non-interactive shells — use `console`/`console-capture` instead.
- `cargo test -p common` and `cargo test -p xtask` run on a plain host toolchain (no esp target
  needed) — use these as the fast feedback loop.

---

*End of handoff. The plan file `docs/plans/16_fix-violation-1-feature-source-of-truth.md` and the
agent log `.agent/claude/todo.md` contain the same Violation #1 record for cross-reference.*
