# Plan 18 — Minimal Lua Runtime (input + text display)

> **Phase:** 0 — Foundation (runtime integration)
> **Prerequisites:** Plan 04c (CYD boot chain reads ROM from SD) — DONE. Plan 05 (CYD HAL) — DONE.
> **Status:** SHIPPED — Lua 5.4 runtime with screen/color/fs/hw host API verified on CYD hardware 2026-12-20 (self-test suite on SD)
> **Date:** 2026-08-30

---

## 1. Objective

Get a minimal Lua 5.4 runtime working on CYD so a `.lua` file on the SD card can:
- Receive input events (touch → button events)
- Print text to the display at XY coordinates
- Loop: receive events, render, repeat

This is the first end-to-end test of the full pipeline: boot → SD mount → load ROM → execute code → render to screen → respond to input.

**Scope:** Minimal. Only the host functions the user specified:
- `event()` — returns the next input event (or nil)
- `print(...)` — render text at (0,0), variadic args converted to string
- `printAt(x, y, ...)` — render text at pixel coordinates, variadic args converted to string
- `sleep(ms)` — delay
- `screen_w()` / `screen_h()` — get display dimensions

`clear()` is deferred to a later pass. No filesystem API, no tile helpers, no secure storage, no layered compositing. Just enough to prove the pipeline works and start testing.

---

## 2. Design

### 2.1 Lua 5.4 source

Lua 5.4 is a single directory of C files (~30 files, ~30K lines). We vendor it under `vendor/lua-5.4/` (git submodule or direct copy). The `cc` crate compiles it for the target.

### 2.2 Build integration

`firmware/build.rs` uses the `cc` crate to compile Lua 5.4 source files when the `lua` feature is active. Emits `cargo:rustc-link-lib=lua` and `cargo:rustc-link-search=native=...`.

### 2.3 Rust FFI bindings

Minimal `extern "C"` bindings to the Lua C API:
- `luaL_newstate`, `luaL_openlibs`, `luaL_loadstring`, `lua_pcall`
- `lua_pushcfunction`, `lua_setglobal`, `lua_getglobal`
- `lua_pushnumber`, `lua_pushstring`, `lua_pushnil`, `lua_pushboolean`
- `lua_tonumberx`, `lua_tostring`, `lua_type`
- `lua_settop`, `lua_gettop`

These go in `firmware/src/runtime/lua_ffi.rs` (or inline in `lua.rs`).

### 2.4 Host API functions (Lua globals)

Registered as C functions injected into the Lua state:

| Lua global | C function | Description |
|------------|------------|-------------|
| `event()` | `fp_event` | Polls `platform.poll_event()`. Returns event name string ("up", "down", "left", "right", "select", "back") or nil if no event. |
| `print(...)` | `fp_print` | Variadic. Renders text at current cursor or (0,0). Each arg converted to string. |
| `printAt(x, y, ...)` | `fp_print_at` | Variadic. Renders text at pixel (x, y). Each arg after x,y converted to string. |
| `clear()` | `fp_clear` | Clears the screen to black. (Deferred to later pass.) |
| `sleep(ms)` | `fp_sleep` | Calls `platform.sleep_ms(ms)`. |
| `screen_w()` | `fp_screen_w` | Returns `platform.display_width()`. |
| `screen_h()` | `fp_screen_h` | Returns `platform.display_height()`. |

### 2.5 Runtime flow

```
lua::boot(platform) called from cyd_boot()
│
├── 1. lua_State = luaL_newstate()
├── 2. luaL_openlibs(state)
├── 3. Register C functions as globals (event, print, sleep, screen_w, screen_h)
├── 4. Read "app.lua" from SD card root (via fs::read_file_to_vec)
├── 5. luaL_loadstring(state, lua_source)  — or luaL_loadbuffer
├── 6. lua_pcall(state, 0, 0, 0)  — execute top-level (defines functions, sets up state)
├── 7. Call lua global "init" if it exists
├── 8. Event loop:
│     └── loop {
│           event = platform.poll_event()
│           push event name to Lua stack
│           call lua global "on_event" with event arg
│           platform.sleep_ms(50)
│         }
└── 9. Call lua global "shutdown" if it exists (best-effort, never reached in infinite loop)
```

### 2.6 App structure (minimal)

```lua
-- app.lua — minimal test app
function init()
    printAt(10, 10, "FLASHPOINT LUA")
    printAt(10, 30, "Touch the screen!")
end

function on_event(evt)
    if evt == "select" then
        printAt(10, 120, "SELECT PRESSED!")
    elseif evt == "up" then
        printAt(10, 120, "UP              ")
    elseif evt == "down" then
        printAt(10, 120, "DOWN            ")
    elseif evt == "left" then
        printAt(10, 120, "LEFT            ")
    elseif evt == "right" then
        printAt(10, 120, "RIGHT           ")
    end
end
```

---

## 3. Affected modules

| Module | Change |
|--------|--------|
| `vendor/lua-5.4/` | **NEW** — Lua 5.4 source (git submodule or vendored copy) |
| `firmware/Cargo.toml` | Add `cc` build-dependency. Add `lua` feature that gates `dep:cc` + Lua compilation. |
| `firmware/build.rs` | Add Lua compilation block: glob `vendor/lua-5.4/*.c`, compile via `cc::Build`, emit link directives. |
| `firmware/src/runtime/lua.rs` | **REWRITE** — replace stub with full Lua runtime: FFI bindings, host API, event loop. |
| `firmware/src/runtime/lua_ffi.rs` | **NEW (optional)** — extracted Lua C API bindings if the file gets too large. |
| `firmware/src/main.rs` | Ensure `lua` feature is wired (may just be on by default for board-cyd). |
| `firmware/src/stage1/cyd.rs` | No change needed — already dispatches `"lua"` to `crate::runtime::lua::boot()`. |
| `test app.lua` | **NEW** — minimal test file to place on SD card root. |

**Unchanged:** `common`, `hal/cyd`, `hal/qemu`, kernel, recovery, stage1 boot logic.

---

## 4. Implementation steps

1. **Vendor Lua 5.4 source** — download or git submodule `lua-5.4` into `vendor/`. Exclude `lua.c` and `luac.c` (standalone interpreter/compiler — we only need the library).
2. **Add `cc` build-dependency** to `firmware/Cargo.toml`.
3. **Extend `firmware/build.rs`** — when `cfg(feature = "lua")`, glob `vendor/lua-5.4/*.c` (excluding `lua.c`, `luac.c`), compile via `cc::Build`, emit `cargo:rustc-link-lib=lua` + search path.
4. **Write Lua FFI bindings** in `firmware/src/runtime/lua.rs` (or `lua_ffi.rs`):
   - `extern "C"` declarations for the Lua C API functions we need.
   - Safe Rust wrappers (thin, just calling the C functions).
5. **Implement host API functions** (C functions callable from Lua):
   - `fp_event(L) -> c_int` — push event name string or nil
   - `fp_print(L) -> c_int` — pop x, y, text, fg, bg; call display_text
   - `fp_sleep(L) -> c_int` — pop ms; call platform.sleep_ms
   - `fp_screen_w(L) -> c_int` — push display_width
   - `fp_screen_h(L) -> c_int` — push display_height
6. **Implement `lua::boot(platform)`**:
   - Create Lua state, open std libs
   - Register host functions as globals
   - Load `app.lua` from SD card root via `fs::read_file_to_vec`
   - Execute the script (defines init/on_event/shutdown)
   - Call `init()` if it exists
   - Enter event loop: poll → push event → call `on_event(evt)` → sleep 50ms
7. **Write test `app.lua`** — the minimal input→display test from §2.6.
8. **Test on QEMU** — create a `flashpoint.rom` containing a Lua payload (via `cargo xtask pack --payload-type luac54`), boot in QEMU to verify the pipeline (QEMU has display stubs, so we'd see logs but not real rendering).
9. **Test on CYD** — flash firmware, place `app.lua` on SD card, verify touch input renders text.

---

## 5. Verification

- `cargo build -p firmware --release` (board-cyd with lua feature) compiles.
- `cargo test -p common` still passes (no changes to common).
- QEMU: `cargo xtask emu-build && cargo xtask emu-run` — ROM loads, Lua state created, `init()` called, event loop runs (visible in UART logs).
- CYD: place `app.lua` on SD, boot device → see "FLASHPOINT LUA" text on screen, touch zones show event names.

---

## 6. Risks / notes

- **Lua source compilation on xtensa:** Lua is pure C99, should compile cleanly with the xtensa GCC. If the `cc` crate has issues with xtensa, we may need to adjust flags.
- **Memory:** Lua 5.4 is ~200KB compiled. CYD has 520KB SRAM. The 64KB `lua_heap_limit()` from Platform may need adjustment if Lua needs more. Start with the existing limit and bump if needed.
- **ROM format:** The test `app.lua` can be loaded directly from SD as a raw file (no Flashpoint header needed for initial testing). The `pack --payload-type luac54` path creates a proper Flashpoint ROM, but for rapid iteration, loading the raw `.lua` file is simpler. We can support both: raw file for dev, packed ROM for distribution.
- **Blocking event loop:** The minimal runtime uses a synchronous poll loop. No threads, no async. Simple and correct for this class of device.
- **Error handling:** Lua errors (syntax, runtime) should be caught via `lua_pcall` and logged over UART. The device should not crash on bad Lua code.
