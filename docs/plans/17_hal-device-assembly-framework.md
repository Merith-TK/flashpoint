# Plan 17 — HAL Device/Assembly Framework (CYD vertical slice)

> **Phase:** 0 — Foundation (architecture)
> **Prerequisites:** Plan 16 (single source of truth for capabilities) — this plan builds on its
>   "feature flag present only if a HAL implements it" rule. Plan 05 (CYD HAL) is the code being
>   restructured.
> **Status:** PARTIALLY SHIPPED — hal/cyd + hal/qemu Platform impls exist and run on hardware; assembly framework beyond that remains proposed
> **Date:** 2026-07-19

---

## 1. Objective

Introduce the **device / assembly** HAL architecture described in the user's brief:

- A **device HAL** implements one specific hardware feature (a display controller, a touch
  controller, an SD card, an RGB LED, an NVS store, a WiFi chip). Its wiring (pins, bus, chip
  model) is baked in at compile time. It exposes **capability constants** (what it can do) and
  **functions** (what you can do with it).
- An **assembly** is a board: a named collection of device HALs compiled into the flash-rom. The
  assembly is the unit that gets built and flashed. It aggregates device capabilities into the
  board's feature bitmask and presents the composed surface to the boot-rom.
- The boot-rom (kernel) consumes the composed HAL surface. The flash-rom boots the boot-rom from
  the SD card as today.

**Scope of THIS plan (per user decision): Framework + one device, CYD as proof.** We restructure
the existing CYD HAL into composable device HALs + a CYD assembly, proving the pattern with a
vertical slice. We do **not** rewrite the kernel/recovery/gfx consumers — the assembly still
presents the existing `Platform` facade so nothing above the HAL boundary changes. QEMU is kept
working by leaving its `Platform` impl intact (or wrapping it in a trivial assembly — see §6).

This is the lowest-risk way to validate the device/assembly design before porting more boards
(Xteink X4) or more devices (WiFi, USB).

---

## 2. Design

### 2.1 Layering (matches the brief)

```
flash-rom (burned once)
├── Assembly: CydAssembly            ← board = collection of HALs
│     ├── DisplayDevice  (ILI9341, SPI2, pins baked in)
│     ├── TouchDevice    (XPT2046, bit-bang SPI, pins baked in)
│     ├── SdDevice       (SPI3, embedded-sdmmc, pins baked in)
│     ├── LedDevice      (RGB, active-low, pins baked in)
│     └── NvsDevice      (ESP-IDF NVS, namespace "fp-hal")
└── Stage 1 loader → boots boot-rom from SD
        boot-rom calls the Platform facade (unchanged)
```

The `Platform` trait (in `common`) remains the **kernel-facing contract**. `CydAssembly` *implements*
`Platform` by delegating each method to the relevant device HAL. This keeps the feature-bitmask
gate, recovery menu, and gfx helpers exactly as they are today (Plan 16's single-source-of-truth
rule still holds: the assembly's feature bits are the OR of its device HALs' capability bits).

### 2.2 Device HAL shape (the pattern to prove)

Each device HAL is a struct with:
- **Compile-time capability constants** (associated `const`s) — what the device *is*:
  - Display: `DISP_TYPE` (Color/Mono/Eink/Chars), `DISP_SIZE` (w,h), `DISP_BITS` (bit depth),
    `DISP_CHAR` (char cols,rows — chars-only).
  - Touch: `TOUCH_KIND` (Resistive/Capacitive), `TOUCH_CALIBRATABLE` (bool — recovery menu does
    region calibration).
  - Sd: `SD_SECTOR_SIZE` (512), `SD_REQUIRES_INIT` (bool).
  - Led: `LED_HAS_RGB` (bool).
  - Nvs: `NVS_NS` (namespace string).
- **Functions** — what you can *do* (the brief's `wifi.setPins` / `wifi.getConn` style):
  - Display: `flush(&self, buf)`, `clear(&self)`, `width()`, `height()`, plus a generalized
    layered draw helper (see §2.4).
  - Touch: `sample(&self) -> Option<(u16,u16)>`, `map_to_event(...)`, `set_calibration(...)`.
  - Sd: `read_sectors`, `write_sectors`, `sector_count`.
  - Led: `set_rgb(r,g,b)`.
  - Nvs: `read/write/delete(ns,key)`.

For the WiFi example from the brief (documented here, **not implemented this pass**):
`WIFI_BAND` (2.4g/5g/both), `WIFI_SECU` (NONE/WEP/WPA/WPA2/WPA3), `WIFI_MODE` (client/host/both);
functions `set_pins(...)`, `get_conn()`, `set_conn(ap, sec, pw)`, `set_band(...)`. A multi-card
device uses a separate `MultiChannel` HAL; a single-card HAL must be selectable at compile time on
a multi-card board. This is recorded as the target shape for Plan 15 (polish/ports) WiFi work.

### 2.3 Capability exposure (compile-time, per user)

Capabilities are **associated consts baked into the device HAL at compile time** (pins, display
size, supported bands). Runtime functions handle stateful ops (`get_conn`, `set_conn`). The
assembly ORs device capability bits into `BOARD_FEATURES` so the existing gate works unchanged.

### 2.4 Generalized display drawing (brief: "layers built up then drawn")

Add a small, optional layered-draw helper in `common/src/gfx.rs` (or a new `common/src/draw.rs`):
- A `DrawLayer` is an off-screen buffer (RGB565) with a position + dirty flag.
- `compose(layers) -> FrameBuffer` blits layers bottom-to-top into a single frame, then the
  assembly's display device `flush`es it.
- No UIX framework for initial support (per brief). Keep it minimal: just layer compositing.
- This is additive; the existing `display_flush(FrameBuffer)` path stays as the primitive.

---

## 3. Affected modules

| Module | Change |
|--------|--------|
| `hal/cyd/src/lib.rs` | Split `CydPlatform` into `CydAssembly` owning device HAL structs; `impl Platform for CydAssembly` delegates. Move pin constants to device modules. |
| `hal/cyd/src/display.rs` | **NEW** — `DisplayDevice` (ILI9341) with capability consts + flush/clear/width/height. (Currently inline in `lib.rs`.) |
| `hal/cyd/src/touch.rs` | **NEW** — `TouchDevice` (XPT2046) with capability consts + sample/map/set_calibration. (Currently `input.rs`.) |
| `hal/cyd/src/sd.rs` | **NEW** — `SdDevice` with capability consts + read/write/sector_count. (Currently `storage.rs` + inline in `lib.rs`.) |
| `hal/cyd/src/led.rs` | **NEW** — `LedDevice` with `LED_HAS_RGB` + `set_rgb`. (Currently inline in `lib.rs`.) |
| `hal/cyd/src/nvs.rs` | **NEW** — `NvsDevice` wrapping ESP-IDF NVS, namespace `fp-hal`. (Currently `storage.rs`.) |
| `common/src/hal.rs` | **NEW** — shared device-HAL trait *templates* / capability const conventions (e.g. `DisplayCaps`, `TouchCaps` marker traits or just doc'd associated-const pattern). Keep minimal; the `Platform` facade stays in `io.rs`. |
| `common/src/draw.rs` | **NEW (optional)** — layered compositing helper. |
| `firmware/src/hal/mod.rs` | Re-export `CydAssembly as ActivePlatform` (was `CydPlatform`). `BOARD_FEATURES` now derived from assembly's aggregated device bits. |
| `docs/spec/flashpoint-spec-v0.2.md` | Add §5.x "Device / Assembly HAL model" describing devices, assemblies, capability consts, and the WiFi multi-channel note. Update §11.2 repo structure. |
| `docs/plans/.index.md` | Add Plan 17 entry. |

**Unchanged (intentionally):** `common/src/io.rs` `Platform` trait, `common/src/gfx.rs`,
`common/src/recovery.rs`, kernel, stage1 boot logic, feature-bitmask gate. This is what makes the
slice safe.

---

## 4. Implementation steps

1. **Scaffold `common/src/hal.rs`** — define the device-HAL convention: a `Device` marker and
   capability const patterns (documented associated consts; no forced trait yet to avoid over-
   engineering). Add `DisplayCaps`/`TouchCaps`/`SdCaps`/`LedCaps`/`NvsCaps` as plain `const`
   groups or tiny structs used by device HALs. Keep it small.
2. **Create `hal/cyd/src/display.rs`** — move ILI9341 init + `display_flush/clear/width/height`
   out of `lib.rs`. Add `DISP_TYPE = Color`, `DISP_SIZE = (240,320)`, `DISP_BITS = 16`,
   `DISP_CHAR = None`. Keep the `FrameBuffer` flush primitive.
3. **Create `hal/cyd/src/touch.rs`** — move `TouchBitbang` + `TouchCal` from `input.rs`. Add
   `TOUCH_KIND = Resistive`, `TOUCH_CALIBRATABLE = true`. Keep `sample`/`map_to_event`/
   `set_calibration`.
4. **Create `hal/cyd/src/sd.rs`** — move `embedded-sdmmc` wiring. Add `SD_SECTOR_SIZE = 512`,
   `SD_REQUIRES_INIT = true`. Keep read/write/sector_count.
5. **Create `hal/cyd/src/led.rs`** — move RGB LED. Add `LED_HAS_RGB = true`, `set_rgb`.
6. **Create `hal/cyd/src/nvs.rs`** — move NVS get/set/erase; namespace `fp-hal`.
7. **Rewrite `hal/cyd/src/lib.rs`** — define `CydAssembly { display, touch, sd, led, nvs }`.
   `CydAssembly::new(peripherals)` constructs each device with its baked-in pins. `impl Platform
   for CydAssembly` delegates each method. `CYD_FEATURES` becomes the OR of device capability bits
   (display→`FEAT_DISP_TFT`, touch→`FEAT_INPUT_TOUCH`, led→none new, nvs→none new, sd→none new
   yet; battery stays a stub returning 100).
8. **Update `firmware/src/hal/mod.rs`** — `pub use hal_cyd::CydAssembly as ActivePlatform;`
   `pub use hal_cyd::CYD_FEATURES as BOARD_FEATURES;` (unchanged names, so stage1/gate need no edit).
9. **(Optional) `common/src/draw.rs`** — layered compositing helper; wire one recovery/test path
   through it to prove the "layers built up then drawn" idea. Keep minimal.
10. **Docs** — add §5.x to spec, update repo structure, add Plan 17 to index.

---

## 5. Verification

- `cargo build -p firmware --release` (board-cyd) compiles; no `unimplemented!()` left.
- `cargo test -p common` — feature-bitmask gate + `missing_features` tests still pass (Plan 16).
- `cargo test -p firmware --no-default-features` — UART-only path still builds.
- `cargo xtask emu-run` — QEMU boot still works (QEMU assembly left intact or trivially wrapped).
- Manual/CYD: display test + touch test in recovery menu still function (delegation preserves
  behavior). Confirm `CYD_FEATURES` equals the previous `FEAT_DISP_TFT | FEAT_INPUT_TOUCH |
  FEAT_BATTERY` so the gate is byte-identical (no regression in Plan 16's single source of truth).
- Grep audit: ensure no code still references `CydPlatform` by old name; only `CydAssembly`.

---

## 6. Risks / open questions

- **QEMU assembly:** QEMU's `EmulatorPlatform` is a single `Platform` impl, not yet split into
  devices. For this slice we leave it as-is and only wrap it (or leave `BOARD_FEATURES` pointing at
  `QEMU_FEATURES`). Full QEMU device split is a follow-up.
- **Battery:** CYD has no battery; `battery_percent()` stays a stub returning 100. No `FEAT_BATTERY`
  capability const needed yet — record as a device HAL to add when a battery-backed board exists.
- **SD as "filesystem HAL":** per brief, SD is compile-time config + treated like a filesystem.
  The `SdDevice` exposes raw sector I/O only; FatFS mounting stays in the kernel (unchanged).
- **Multi-channel WiFi:** explicitly deferred to Plan 15; recorded here as the canonical example
  of a `MultiChannel` HAL and compile-time card selection.
- **Over-engineering guard:** do NOT introduce a forced `Device` trait with vtables yet. Associated
  consts + plain structs prove the pattern with less complexity. Revisit if a board needs runtime
  device swapping (it won't for burned-once flash-roms).
- **Naming:** `CydAssembly` vs keeping `CydPlatform`. We keep the `ActivePlatform`/`BOARD_FEATURES`
  re-exports so the rest of the tree is untouched — the rename is internal to `hal/cyd`.

---

## 7. Follow-ups (out of scope this pass)

- Split QEMU HAL into device HALs + `QemuAssembly`.
- Add `WifiDevice` + `MultiChannel` HAL (Plan 15 WiFi extension).
- Add `BatteryDevice` for battery-backed boards.
- Port Xteink X4 as a second assembly (eInk display device + button device).
- Expose capability consts to the boot-rom header (so a ROM can require e.g. `DISP_BITS >= 16`).
