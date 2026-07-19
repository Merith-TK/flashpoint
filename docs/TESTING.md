# Flashpoint Testing Guide

## Boot Chain Architecture

```
ESP32 ROM Bootloader  (chip-level, immutable — Espressif owns this)
  └─► Flashpoint Firmware / Flash-ROM
        Crate: firmware
        Burned once to ESP32 internal flash. Contains Stage 1 + HAL.
        Build cmd: cargo xtask build-flash --board esp32-cyd
        └─► Flashpoint Software / Boot-ROM   (flashpoint.rom)
              Crate: kernel, packed by xtask
              Loaded at runtime from SD card (or embedded in firmware).
              Contains the Flashpoint OS. Hardware-agnostic.
              Build cmd: cargo xtask build-boot
```

Key rule: **the firmware never changes once flashed**. All OS updates ship
as a new `flashpoint.rom` copied to the SD card.

---

## QEMU Testing (no hardware needed)

All three commands use `cargo xtask` via `cargo run -p xtask --`.

### Full boot in one command
```sh
cargo xtask emu-run
```
This builds the kernel, packs it as `flashpoint.rom`, compiles firmware with
the ROM embedded (board-qemu feature), merges a flash image, and launches QEMU.

### Step-by-step
```sh
# Build the kernel and pack it
cargo xtask build-boot

# Verify the output
cargo xtask verify flashpoint.rom

# Build the QEMU flash image (embeds flashpoint.rom into firmware)
cargo xtask emu-build

# Launch QEMU (uses the image from emu-build)
cargo xtask emu-run
```

### Expected serial output (QEMU)
```
================================
  FLASHPOINT  v0.1.0  [QEMU]
================================
[stage1] header OK — payload at offset 64
[stage1] checksum OK
[stage1] jumping to kernel...
================================
[display] clear
[display] scanline y=0
[display] scanline y=60
[display] scanline y=120
[display] scanline y=180
```

---

## CYD Hardware Testing

**Hardware:** ESP32-2432S028R ("Cheap Yellow Display"), connected via USB.  
**Port:** `/dev/ttyUSB0` (CH340 adapter — auto-resets into flash mode).

### Check the device is reachable
```sh
# Auto-detect the ESP32 port (lists serial ports, identifies ESP32)
cargo xtask detect

# Or check a specific port directly
espflash board-info --port /dev/ttyUSB0
```
Expected: `Chip type: esp32 (revision v3.1)`, `Flash size: 4MB`, `Security features: None`.

All port-taking commands (`flash`, `console`, `console-capture`, `monitor`,
`flash-monitor`) **auto-detect** the ESP32 port when `--port` is omitted, so
you usually don't need to specify it.

### Flash the firmware (Stage 1 + HAL)
```sh
cargo xtask flash --port /dev/ttyUSB0 --board esp32-cyd
```

### Open the console

Two ways to talk to the device over serial:

```sh
# Interactive console (minicom) — for you, needs a real terminal
cargo xtask console --port /dev/ttyUSB0
# Ctrl+A then Q to quit

# Non-interactive capture — for the agent / CI, no TTY required
cargo xtask console-capture --port /dev/ttyUSB0 --duration 12
# add --no-reset to skip the EN reset pulse; --log file.log to tee to a file

# Flash, then immediately open the interactive console
cargo xtask flash-monitor --port /dev/ttyUSB0 --board esp32-cyd
```

`monitor` (espflash) is kept for parity but requires an interactive TTY and
fails in non-interactive shells; prefer `console` (interactive) or
`console-capture` (automated).

### Serial port permissions

The CH340 shows up as `/dev/ttyUSB0` owned by `root:uucp` (0660). To avoid
needing `sudo`/`sg uucp` on every command:

```sh
# One-time (as root): install the udev rule so the 'uucp' group owns the port
sudo cp scripts/99-flashpoint.rules /etc/udev/rules.d/
sudo udevadm control --reload && sudo udevadm trigger
# then replug the device (or log out/in)
```

If you are already in the `uucp` group but the shell session hasn't picked it
up, wrap the command: `sg uucp -c "cargo xtask console-capture ..."`.

### Expected serial output (current firmware — stub boot path)
```
I (390) firmware: ================================
I (400) firmware:   FLASHPOINT  v0.1.0  [CYD]
I (400) firmware: ================================
I (410) gpio: GPIO[0]| InputEn: 1| OutputEn: 0| Pullup: 1 ...
[stage1] recovery gate: press any key within 5s to enter recovery
[stage1] recovery gate: 5s elapsed, no input — continuing boot
```
The firmware boots (ESP-IDF v5.3.2 loader → `FLASHPOINT [CYD]` banner),
initializes the feature gate, then runs the **GRUB-style recovery gate**: it waits
5 s for any UART byte / hardware input. If you press a key (or hold the BOOT button),
it drops into the recovery menu; otherwise it logs `5s elapsed, no input — continuing
boot` and proceeds. It then stops: `cyd_boot` is the stub path (Violation #2 —
SD-probe → validate → dispatch is not yet implemented on hardware). The QEMU path
(`emu-run`) is where the full chain currently lives. Verified on CYD rev3.1.

> **Disabling the gate:** set NVS `flashpoint` / `boot-gate-ms` to `0` (e.g. via the
> recovery menu's SET BOOT MODE path, or by writing the key) to skip the 5 s wait on
> headless / automated devices. Any non-zero value overrides the default 5000 ms.
>
> **Keep display on reboot:** set NVS `flashpoint` / `no-reset-disp` (any value) to
> leave the last frame on screen across a reset. By default every reboot blanks the
> display first (universal display-capable-HAL behaviour).

### exFAT boot-loop guard (anti-crash-loop)

If `cyd_boot()` HardFaults in the SD/exFAT mount path (e.g. `exfat-slim`
crashing on a real exFAT card), the chip would otherwise reboot and crash
again forever. To prevent that, `cyd_boot` writes a magic value
(`"FLPT"`) into **RTC slow memory** (`0x50000000`) right after the recovery
gate passes, and clears it only after `flashpoint.rom` validates and is
dispatched. RTC slow memory survives a software reset but is wiped on a
power cycle.

- **Normal boot:** flag set → ROM dispatched → flag cleared → next reset is clean.
- **Crash during mount/ROM read:** flag stays set → next reset sees it and drops
  straight into recovery with the status `BOOT CRASHED - HOLD BOOT BTN TO RECOVER`
  instead of looping. Power-cycling the device also clears the flag.

Two layers of protection sit in front of `exfat-slim::mount()`:

1. **exFAT boot-sector pre-check** (`firmware/src/fs/mod.rs::exfat_boot_sector_valid`)
   reads one sector at the partition LBA and verifies the `"EXFAT   "` OEM name
   and `0x55AA` boot signature *before* calling the library. A card that isn't
   actually exFAT returns `FsError::InvalidFilesystem` → clean recovery, never a
   HardFault from garbage data.
2. **`MAX_ROM_SIZE` cap** (`common::MAX_ROM_SIZE`, 8 MiB) in `read_file_to_vec`
   turns a corrupt on-card file size into `FsError::TooLarge` instead of an
   unbounded `vec![]` allocation / OOM.

#### Diagnosing a real exFAT HardFault

If the device still crashes *with* a valid exFAT signature (pre-check passes but
`[fs/exfat] calling exfat_slim mount...` is the last line before `Backtrace:`),
capture the **full** serial from the very first line — we need the
`Guru Meditation Error: Core 0 panic'ed (LoadProhibited / StoreProhibited /
IllegalInstruction / StackCanary)` line above `Backtrace:` to name the exception.
Also keep the built ELF (`firmware/target/xtensa-esp32-espidf/release/firmware`)
so the faulting PC can be resolved with:

```sh
xtensa-esp32-elf-addr2line -e firmware/target/xtensa-esp32-espidf/release/firmware \
    -aCfipe <PC-from-backtrace>
```

- `StackCanary` → raise `CONFIG_ESP_MAIN_TASK_STACK_SIZE` in `firmware/sdkconfig.defaults`
  (currently 16384) or move the SD mount into a dedicated larger-stack task.
- `LoadProhibited` / `IllegalInstruction` → bad-pointer / illegal access inside
  `exfat-slim` 0.4.1 on Xtensa; may need a patch or a different version.

### SD card boot (requires Plan 05 CYD HAL — not yet implemented)
```sh
# Build the kernel
cargo xtask build-boot

# Copy to SD card root (FAT32)
cp flashpoint.rom /path/to/sdcard/

# Eject SD card, insert into CYD, power cycle
# Monitor output:
cargo xtask monitor --port /dev/ttyUSB0
```
Expected:
```
[stage1] CYD boot — checking SD card
[stage1] SD card ready — loading flashpoint.rom
[stage1] SD ROM valid — jumping to 0x3FFB8040
[display] clear
[display] scanline y=0
...
```

### Embedded ROM boot (kernel baked into firmware)
```sh
cargo xtask flash --port /dev/ttyUSB0 --board esp32-cyd --embed-boot
```
Removes the SD card dependency — the kernel is stored in internal flash.

---

## Command Reference

| Command | What it does |
|---------|-------------|
| `cargo xtask setup` | Check all build dependencies |
| `cargo xtask detect` | List serial ports and identify the connected ESP32 |
| `cargo xtask build-boot` | Build kernel → pack as `flashpoint.rom` |
| `cargo xtask build-flash --board esp32-cyd` | Build CYD firmware (Stage 1 + HAL stubs) |
| `cargo xtask build-flash --board esp32-cyd --embed-boot` | Same + embed kernel |
| `cargo xtask flash --port /dev/ttyUSB0` | Build + flash CYD firmware |
| `cargo xtask flash --port /dev/ttyUSB0 --embed-boot` | Build + flash with embedded kernel |
| `cargo xtask console --port /dev/ttyUSB0` | Interactive serial console (minicom) |
| `cargo xtask console-capture --port /dev/ttyUSB0 [--duration 12] [--no-reset] [--log f]` | Non-interactive capture (no TTY) |
| `cargo xtask flash-monitor --port /dev/ttyUSB0` | Flash, then open interactive console |
| `cargo xtask monitor --port /dev/ttyUSB0` | espflash monitor (needs interactive TTY) |
| `cargo xtask emu-build` | Build QEMU flash image |
| `cargo xtask emu-run` | Full QEMU boot (build + run) |
| `cargo xtask verify <file>` | Parse and validate a `.rom` file |
| `cargo xtask pack ...` | Manually pack a binary as `flashpoint.rom` |

---

## Validating a ROM File

```sh
cargo xtask verify flashpoint.rom
```

Output shows magic, platform, API version compatibility, required features,
payload size, and SHA-256 checksum verification.

---

## Running Tests

```sh
# All host tests (common + firmware stage1 logic + xtask rom)
cargo test -p common
cargo test -p firmware --no-default-features   # stage1 logic is board-agnostic
cargo test -p xtask
```

All 28 tests run on the host — no hardware or QEMU needed.
