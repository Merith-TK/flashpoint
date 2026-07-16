# residual-overview — flashpoint

## orientation
project:   flashpoint
root:      flashpoint-main/ (reviewed from uploaded zip; project root ambiguity: none — workspace Cargo.toml at top)
stack:     Rust (2021), cargo workspace, esp-idf-svc/embuild for device targets, xtask for orchestration
shared:    common/ — no_std-capable library: Platform trait, header format, feature flags, gfx, recovery UI
binaries:  firmware (flash-rom, per-board features board-cyd/board-qemu), kernel (boot-rom payload), xtask (host CLI)
config:    none on host; on-device config = SD-backed tinykv files `nvs-<ns>.bin` at SD root (firmware/src/sd_config.rs)
aesthetic: recovery UI palette defined in common/src/recovery.rs (green-on-black retro terminal); no project-wide style doc
test cmd:  cargo test -p common && cargo test -p xtask && cargo test -p firmware --no-default-features   (per docs/spec §13.5)
build cmd: cargo xtask build-flash --board esp32-cyd  (device) / cargo xtask emu-build (QEMU) / cargo build -p common -p xtask (host)

## derived rules
- Canonical spec: docs/spec/flashpoint-spec-v0.2.md. Key invariants stated there:
  - HAL (`Platform` trait) is the ONLY hardware-aware code; kernel/boot-rom is fully portable.
  - Feature check `(device_features & required) == required` runs before any ROM code executes.
  - Security-sensitive data never leaves internal flash (KernelFS = ESP-IDF NVS on chip).
  - Stage 1 cannot brick the device; every validation failure falls back.
  - Boot priority: recovery key → SD flashpoint.rom → flashpoint_user slot → flashpoint_rom slot → recovery menu.
  - DRAM is not executable on ESP32; native ROMs run via XIP from flash only.
- Board selection is by cargo feature (`board-cyd` default, `board-qemu`); one HAL crate per board under hal/.
- FS backends (fat, exfat) are only reachable through `common::FileSystem`; never imported above firmware/src/fs/.
- Licensing: LICENSE-FLASH (AGPL-3.0) covers firmware; LICENSE-BOOT (MIT) covers kernel/boot-rom.

## assumptions
- Uploaded zip == current main. No .git history available.
- HANDOFF.md referenced by the spec (§13.5) is absent from the tree; treated as missing doc.
- Rust toolchain could not be installed in the review sandbox (rustup.rs not network-allowed), so build/test claims are static analysis only — affects findings marked "suspected".
- Spec §13.5 test-command list is taken as the authoritative host test suite definition.
- "QEMU mirrors these for test parity" comment (firmware/src/main.rs:15) is taken as an intended invariant.

## review scope
Full audit of the uploaded tree: workspace manifests, common, firmware (stage1/fs/runtime/sd_*), hal/cyd, hal/qemu, kernel, xtask, scripts, devcontainer, docs (spec, plans index, TESTING), agent-instruction files. Excluded: Cargo.lock contents, docs/plans/01–15 bodies (index cross-checked only).

## verification log
- build: NOT RUN — no Rust toolchain in sandbox; rustup install blocked (sh.rustup.rs returns 403 via egress proxy)
- tests: NOT RUN — same reason. `cargo test -p firmware --no-default-features` is additionally suspected to FAIL to compile (see finding on optional `log` dep).

## appended findings context (2026-07-15)
- Capability truth is triple-sourced: firmware/src/main.rs DEVICE_FEATURES const (gate), Platform::features() per HAL (self-report), and the set of actually-implemented trait methods. All three disagree today; no mechanism links them.
- Spec/code structural drift is pervasive: spec and README name crates (flash-rom, boot-rom, stage1, tools, emulator, flashpoint-common) and files (capabilities.rs, hal/esp32_cyd.rs, partitions_cyd.csv) that do not exist in the tree.
- Agent-instruction files (CLAUDE.md, .github/copilot-instructions.md) are Go-project boilerplate (vendor/, GOPATH) unrelated to this Rust codebase.

--- export from user session with external agent

### summary
The header format, validation, and host tooling are in decent shape. The architecture around them is not: capability truth lives in three unlinked places, the spec's core boot flow (5-step priority, feature-gated chainload) is absent from the hardware path, the stated security model (secrets never leave internal flash) is inverted by the SD-backed NVS redirect, and two xtask build paths are silently or loudly broken. Documentation describes a repository that no longer exists. Build and tests could not be run in this sandbox; several compile-level claims below are static analysis and marked as such.

### violations
- [VIOLATION] `firmware/src/main.rs:17`, `hal/cyd/src/lib.rs:402`, `hal/qemu/src/lib.rs:62` — single source of truth — device capabilities are declared three ways that disagree: the boot gate uses `DEVICE_FEATURES = TFT|TOUCH`, CYD's `features()` returns `TFT|TOUCH|WIFI|BLE`, QEMU's returns `TFT` only while its gate still uses the CYD const. WIFI/BLE are advertised with zero backing trait surface. — one per-board declaration (in the HAL crate) that both the gate and `features()` derive from; delete the firmware-level const.
- [VIOLATION] `firmware/src/stage1/cyd.rs:26-51` — spec §3.1 / §13.3 — the hardware boot path implements none of the chainload architecture: no `flashpoint.rom` probe, no header validation, no feature check, no ROM slots. It reads a `boot-mode` string and jumps into a stub runtime. The project's central invariant ("feature check happens before any boot-rom code runs") only exists on the QEMU path. — implement the SD probe → `validate_header`/`verify_crc32` → dispatch sequence in `cyd_boot`, sharing the logic already proven in `qemu.rs`; or amend the spec if the design changed.
- [VIOLATION] `firmware/src/sd_platform.rs:33-43`, `hal/cyd/src/storage.rs:1-18` — spec §1.1/§7 security model — "security-sensitive data never leaves internal flash" is inverted: hal-cyd's real NVS is stubbed to `Err`, and `SdPlatform` redirects all `nvs_*` to plaintext hex files on the untrusted SD card (`nvs-<ns>.bin`). The KernelFS trust boundary does not exist. — either restore ESP-IDF NVS for secure namespaces and reserve SD tinykv for non-sensitive config, or rewrite spec §7 to match reality.
- [VIOLATION] `xtask/src/main.rs:414` vs `firmware/src/stage1/qemu.rs:5` — correctness — xtask sets env `FLASHPOINT_ROM`; the source reads `env!("FLASHPOINT_ROM_PATH")`. Nothing maps one to the other, so `cargo xtask emu-build` / `emu-run` cannot compile the board-qemu firmware (static analysis; unverified). Spec §13.5 nonetheless claims QEMU E2E is complete. — align the variable name on one side.
- [VIOLATION] `xtask/src/main.rs:358` — silent no-op flag — `--embed-boot` builds a kernel ROM and sets `BOOTROM_BIN`, but `firmware/build.rs` only calls `embuild::espidf::sysenv::output()`; no code consumes `BOOTROM_BIN` or embeds anything. The command succeeds and produces a firmware with no embedded ROM. Spec §4.2's build.rs was never carried over. — either implement the embed path (rustc-env + include_bytes + partition write) or remove the flag until it exists; a flag that lies is worse than no flag.
- [VIOLATION] `firmware/src/fs/exfat.rs:55` — correctness — `open()` moves the entire filesystem into the returned file (`self.inner.take()`) and nothing restores it on drop; after one successful open, every later `open` returns `Unsupported` and `exists()` returns false for the rest of the session. On an exFAT card, the second `nvs_*` call (e.g. recovery reading `boot-mode` then writing `touch-cal`) permanently fails. — restore `inner` when the file is dropped (Drop impl handing the FS back), or hold the FS behind `RefCell`/`Option` re-insertion.
- [VIOLATION] `common/src/recovery.rs:161`, `common/src/recovery.rs:457-489` — feature-gating consistency / lockup — `TouchCalib` is added whenever a display exists, not gated on `FEAT_INPUT_TOUCH`; `recovery_cal_sample` loops forever on `poll_touch_xy()`, whose default is `None`. A display-plus-buttons port (the stated X4 production target) that selects it hangs recovery with no exit. — gate the item on `FEAT_INPUT_TOUCH` and give the sample loop a cancel path (Back event / timeout).
- [VIOLATION] `common/src/recovery.rs:575` + `hal/cyd/src/input.rs:36` — dead user-facing feature — the calibration wizard writes `fp-hal/touch-cal`, but `TouchCal::from_bytes` has zero callers; `CydPlatform::new` (lib.rs:173) always uses defaults. Calibration is collected, saved, confirmed to the user ("SAVED — rebooting to apply"), and never applied. — load the blob during CYD boot (after `SdPlatform` exists) and inject it into `TouchBitbang`; the `fp-hal`/`touch-cal` strings and 8-byte layout should be shared constants, not literals duplicated across two crates.
- [VIOLATION] `firmware/src/stage1/helpers.rs:11,17` — spec §13.2 ("DRAM is not executable on ESP32") — `try_boot_from_buffer` returns `0x3FFB_8000 + offset` (a DRAM address) as the boot address for a validated ROM, a jump the spec itself declares impossible for native payloads on this chip. `flash_xip_addr` (line 14) is defined and never called. — route native payloads through XIP partition addresses; delete or use `flash_xip_addr`.
- [VIOLATION] `CLAUDE.md:56-58`, `.github/copilot-instructions.md` — wrong-project instructions — both agent-onboarding files are duplicated Go-project boilerplate ("All Go dependencies are vendored under `vendor/`… never reach out to GOPATH"), referencing `.copilot/notes.md` and `.mcp.json` that don't exist here. This is the file the build agent reads first, and it describes a different codebase. — replace with Flashpoint-specific orientation (crate map, board features, test commands, the spec's invariants); keep one file and have the other reference it.
- [VIOLATION] `docs/spec/flashpoint-spec-v0.2.md §11.2` and `README.md:31-40` — documentation truthfulness — both describe crates that don't exist (`flash-rom`, `boot-rom`, `stage1`, `tools`, `emulator`, `flashpoint-common`) and files that don't exist (`capabilities.rs`, `hal/esp32_cyd.rs`, `partitions_cyd.csv`, `HANDOFF.md`). `docs/plans/.index.md` marks Plan 03 (the BOOTROM_OFFSET build.rs) ✅ complete while the artifact is gone, and Plan 05 (CYD HAL) ⬜ not-started while `hal/cyd` is fully implemented. An agent treating any of these as ground truth is guaranteed to build against phantom structure. — one pass updating spec §11.2, README's crate table, and the plans index to the real tree; the spec's design content is good, its map is wrong.

### issues
- [ISSUE] `common/src/io.rs:37-120` — contract enforcement — every `Platform` method has a permissive default (`NotSupported`/`0`/`None`), so an incomplete HAL compiles clean and fails at runtime — the inverse of the project's fail-before-load philosophy. — split into required core methods (no defaults) plus capability extensions whose presence is tied to the feature bits; make "declares X" and "implements X" inseparable.
- [ISSUE] `firmware/src/fs/mod.rs:36-77` vs spec §2.3 — the mounter parses MBR entry 0 and expects FAT32/exFAT there, but the spec's own SD layout puts the raw `card-ram` partition (type 0xDA) first and FAT32 second; a spec-formatted card falls through to `mount_fat` → `VolumeIdx(0)` → the raw partition → mount failure. The firmware cannot mount the card layout its own spec mandates. — scan all four MBR entries for the first FAT/exFAT type, or update spec §2.3.
- [ISSUE] `kernel/src/main.rs:20`, `common/src/constants.rs:36`, `firmware/src/stage1/qemu.rs:44-46` — soundness hazard — the cross-binary handoff passes a `&dyn Platform` fat pointer through fixed address `0x3FFB_0000`, which (a) the code itself notes overlaps the FreeRTOS heap, (b) assumes trait-object vtable layout is stable across two independently compiled binaries, which Rust does not guarantee, and (c) plants an ESP32-specific DRAM address in the hardware-agnostic `common` crate. — define an explicit `#[repr(C)]` function table for the ABI boundary and carve out a reserved region in the linker script; move the address constant out of `common`.
- [ISSUE] `hal/cyd/src/lib.rs:330,342` — silent truncation — `sd_read_sectors`/`sd_write_sectors` compute `buf.len() / 512`; a buffer that isn't a multiple of 512 silently reads/writes fewer bytes with `Ok(())`. — reject non-multiple lengths with an error.
- [ISSUE] `firmware/src/sd_config.rs:52-72` — silent data loss — any corrupt/oversized store loads as an empty `TinyKV` via `unwrap_or_else(TinyKV::new)` with no log; the next write persists the empty store, destroying all keys in that namespace. Also violates "more than nothing": the failure names neither file nor cause. — log path + reason on parse failure, and refuse to overwrite an existing-but-unparsable store.
- [ISSUE] `firmware/src/sd_config.rs:96-99` — error granularity — key-not-found and genuine I/O failure both map to `NvsError`; `stage1/cyd.rs:41-44` then treats real SD errors as "default to wasm". Callers cannot distinguish absence from failure. — distinct `NotFound` variant.
- [ISSUE] `xtask/src/main.rs:334`, `:556-559` — the `esp32s3-xteink` board is accepted by every subcommand, but `cmd_build_flash` never passes a board feature; it builds default `board-cyd` (CYD pin map, ILI9341) for the S3 target. `rp2040`'s `thumbv6m-none-eabi` similarly can't build a kernel that hard-depends on esp-idf-sys. Accepted CLI options that produce wrong or impossible builds. — map board → cargo feature and reject boards without a HAL crate.
- [ISSUE] `common/src/gfx.rs:7` — latent panic — `ROW_BUF` is 640 bytes (320 px × RGB565), and `display_fill`/`display_text` index `row[..w*2]` unchecked; any port with width > 320 panics on first draw. The abstraction also hard-codes 2-byte RGB565 throughout, which cannot express the e-ink production target. — size from a platform-provided max, and revisit the framebuffer model before the X4 HAL (per your earlier tiered-display discussion).
- [ISSUE] `scripts/export-esp.sh:1-2` vs `xtask/src/main.rs:583-597` — duplication + drift — toolchain paths are hardcoded with exact dated versions (`esp-20.1.1_20250829`, `esp-15.2.0_20250920`) in the script while xtask independently glob-detects the same paths; `.env.sh` is a third layer. First toolchain update breaks the script silently. — make the script use the same glob discovery, or delete it and let xtask own env detection.
- [ISSUE] `hal/qemu/src/display.rs:15-19` vs `firmware/src/main.rs:15` — "QEMU mirrors these for test parity" — QEMU reports 320×240; CYD is 240×320. Orientation-dependent rendering tested under emulation exercises the wrong geometry. — swap to 240×320.

### smells
- [SMELL] `hal/qemu/refactor_qemu.py` — a one-off codegen script committed inside the crate, embedding stale copies of the crate's own source files as Python strings. Two sources of truth for the same code; the copies have already drifted from intent (see display dims). Delete it.
- [SMELL] `common/src/recovery.rs` (721 lines) — the "hardware-agnostic" shared crate contains a full interactive application: palette, renderer, XPT2046-specific calibration wizard (comment at :529 names the touch controller), and NVS key layout for a specific HAL. Board knowledge has leaked above the HAL boundary the spec declares absolute. Recovery UI belongs in its own crate or firmware layer.
- [SMELL] `common/src/recovery.rs:582` — failure message `"SD FAILED"` for an `nvs_write` error — `common` has no business knowing NVS is SD-backed; the message is wrong on any platform with real NVS and names neither namespace nor cause.
- [SMELL] `firmware/src/sd_platform.rs` — a 20-method hand-written forwarding proxy over `&dyn Platform`. Every future trait method with a default will silently *not* forward (the default fires instead of the inner impl) — an invisible bug class each time the trait grows. A macro-generated delegate or composition-over-trait would remove the hazard.
- [SMELL] `hal/cyd/src/lib.rs:107-360` — six `mem::transmute` calls to fabricate `'static` lifetimes; only the first carries a SAFETY comment. The pattern may be justified, but each unsafe site needs its own justification per the project's own senior-standards instruction.
- [SMELL] `hal/cyd/src/input.rs:57-58` — `debounce_ms` is written (0/50) and never read; the field name promises timing behavior that doesn't exist. `map_to_event` returns `Option` but never `None`. Dead state and a misleading signature.
- [SMELL] `hal/cyd/src/lib.rs:307-326` — `led_rgb(r,g,b)` takes `u8` intensities but thresholds each channel to on/off (`v == 0`); an interface implying 24-bit color delivers 3-bit. Either take three `bool`s or document the truncation at the trait.
- [SMELL] `common/src/constants.rs:30` — `HEADER_V1_SIZE` names the v2 header (spec §4.1 explicitly calls it v2, and the changelog documents v1→v2). The constant name misdirects anyone diffing spec against code.
- [SMELL] `hal/cyd/src/lib.rs:170-172` — comment claims calibration lives at `/.flashpoint/nvs/fp-hal.bin`; the implementation writes `nvs-fp-hal.bin` at SD root. Comment describes a path that never existed in this code.

### notes
- [NOTE] `docs/spec` front matter says "License TBD" while §13.4 marks licensing DECIDED (and LICENSE-BOOT=MIT / LICENSE-FLASH=AGPL exist, matching the decision). Internal spec inconsistency only.
- [NOTE] `cargo test -p firmware --no-default-features` (the spec's documented test command) is suspected not to compile: `firmware/src/fs/mod.rs` and `runtime/*.rs` invoke `log::` macros unconditionally, but `log` is an optional dependency enabled only by board features. Unverified — no toolchain in sandbox — but if true, the "34 host tests pass" claim in spec §13.5 is stale.
- [NOTE] `common/src/crc.rs` uses the pure-Rust `crc` crate everywhere; spec §4.1 says hardware uses `esp_rom_crc32_le()`. Functionally equivalent, but the spec describes an optimization that isn't implemented.
- [NOTE] Spec §3.1 says recovery is triggered by "touch held during boot"; the code samples the BOOT button (GPIO0) and the on-screen hint says "HOLD BOOT TO RECOVER". Code is self-consistent; spec is stale.
- [NOTE] The `no-uart-recovery` feature exists in `common/Cargo.toml` but no crate in the workspace enables it; untested configuration.

### verification
- build: NOT RUN — no Rust toolchain in the review sandbox; rustup install blocked by egress policy (sh.rustup.rs → 403)
- tests: NOT RUN — same; `common`/`xtask` suites are expected to pass on their own, `firmware --no-default-features` is suspected to fail per the note above

---

The scoping document (`residual-overview.md`) is linked above — drop it in your repo root. The shortest path through this list: the first three violations are one root cause wearing three hats (capability truth has no home), and fixing that unblocks the honest version of everything else. The doc-drift violation is the cheapest with the highest agent-productivity payoff.