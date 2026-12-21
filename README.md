# Flashpoint

An open embedded OS platform for ESP32 devices. Boot from SD card, display output, can't brick the device.

## Architecture

```
┌─────────────────────────────────────────────────────────┐
│  SD card / internal flash                               │
│  ┌─────────────────────────────────────────────────┐   │
│  │  flashpoint.rom  (kernel + header)              │   │
│  └─────────────────────────────────────────────────┘   │
└─────────────────────────────────────────────────────────┘
         ↑ loaded by
┌─────────────────────────────────────────────────────────┐
│  firmware  (burned once to internal flash)              │
│  ├── Stage 1 chainloader                               │
│  └── Platform HAL  (display, touch, SD, NVS)           │
└─────────────────────────────────────────────────────────┘
         ↑ shared types
┌─────────────────────────────────────────────────────────┐
│  common  (no_std library)                               │
│  ├── ROM header format + validation                     │
│  ├── Platform trait  (hardware abstraction)             │
│  └── Feature flags, ChipId, Event                      │
└─────────────────────────────────────────────────────────┘
```

### Workspace crates

| Crate      | Role |
|------------|------|
| `common`   | Shared types: ROM header, Platform trait, feature flags, recovery UI |
| `firmware` | Device firmware: Stage 1 chainloader, Lua runtime, UART protocol/console |
| `hal/cyd`  | ESP32-2432S028R (CYD) Platform implementation |
| `hal/qemu` | QEMU Platform implementation |
| `kernel`   | Hardware-agnostic OS kernel, loaded by Stage 1 at runtime (stub) |
| `flashpoint-cli` | Host CLI: file push/pull, Lua exec, console over UART (`flashpoint <cmd>`) |
| `xtask`    | Build orchestration (`cargo xtask <cmd>`), incl. ROM pack/verify |

## Quick Start

### Prerequisites

```bash
# Install Rust + ESP Xtensa toolchain
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
cargo install espup && espup install

# Install flash/build tools
cargo install espflash ldproxy

# Install QEMU (ESP32 fork) — https://github.com/espressif/qemu/releases
# Place qemu-esp-xtensa on your PATH

# Activate the ESP toolchain env (run once per shell)
source scripts/export-esp.sh

# Verify everything is ready
cargo xtask setup
```

### Build & run in the emulator (QEMU)

```bash
cargo xtask emu-run
```

### Build the kernel ROM (for SD card)

```bash
cargo xtask build-boot --platform esp32 --version 0.1.0
# → flashpoint.rom  (copy this to the root of your SD card)
```

### Build and flash device firmware

```bash
# First flash (burns Stage 1 + HAL to internal flash)
cargo xtask flash --port /dev/ttyUSB0 --board esp32-cyd

# With kernel embedded in flash (no SD card needed)
cargo xtask flash --port /dev/ttyUSB0 --board esp32-cyd --embed-boot
```

### All xtask commands

```
cargo xtask setup                     # check deps
cargo xtask build-boot                # compile kernel → flashpoint.rom
cargo xtask build-flash               # compile firmware ELF
cargo xtask build-flash --embed-boot  # firmware + embedded kernel
cargo xtask build-image               # merged flash binary (espflash/QEMU ready)
cargo xtask emu-build                 # build QEMU firmware image
cargo xtask emu-run                   # emu-build + launch QEMU
cargo xtask flash --port /dev/ttyUSBx # build + flash to device
cargo xtask detect                    # find connected ESP32 serial port
cargo xtask console-capture           # capture serial output (no TTY needed)
cargo xtask pack / verify             # wrap / validate a flashpoint.rom
```

Host-side file transfer and Lua execution against a running device use the
separate `flashpoint-cli` binary (`flashpoint list|push|pull|exec|edit ...`),
which speaks the UART packet protocol with baud-rate negotiation for bulk
transfers (`--no-negotiate` for fixed-rate serial bridges).

## Documentation

- [`docs/spec/flashpoint-spec-v0.2.md`](docs/spec/flashpoint-spec-v0.2.md) — canonical design + ROM format specification
- [`docs/flashpoint/recovery-mode.md`](docs/flashpoint/recovery-mode.md) — recovery console behavior
- [`docs/TESTING.md`](docs/TESTING.md) — on-device verification
- [`docs/plans/`](docs/plans/) — implementation phase plans

## Supported Hardware

| Board | Status |
|-------|--------|
| ESP32-2432S028R (CYD) | working — verified on hardware (ILI9341, SD, touch, Lua, UART protocol) |
| Emulator (QEMU esp32) | working |

## License

- `firmware/`, `hal/` — AGPL-3.0 (see `LICENSE-FLASH`)
- `kernel/`, apps — MIT (see `LICENSE-BOOT`)
