# Plan 19: UART Protocol + Host CLI (`flashpoint` binary)

## Goal

Build a bidirectional UART protocol between the device and host computer, plus a
host-side CLI tool (`flashpoint`) that uses it for file transfer, Lua REPL, console
access, and device management.  The on-device recovery UI is replaced by
host-driven protocol commands — the device display shows status/log messages
rendered by the host.

## Scope

| Feature | Description |
|---------|-------------|
| `flashpoint console` | Raw serial passthrough with escape-sequence handling for navigation keys |
| `flashpoint reboot [recovery]` | Reboot device; optionally set NVS flag to enter recovery |
| `flashpoint lua` | Full interactive Lua REPL over UART |
| `flashpoint list [dir]` | List files on the SD card |
| `flashpoint push <local> [device]` | Upload a file from host to device SD card |
| `flashpoint pull <device> [local]` | Download a file from device SD card to host |

## Design Decisions

| Decision | Choice | Rationale |
|----------|--------|-----------|
| CLI location | New `flashpoint-cli` crate | Clean separation from build tooling; `cargo install flashpoint-cli` |
| Recovery UI | Host-side only (device logs status) | Saves ~600 lines of on-device display code; richer host UI |
| Reboot trigger | Both protocol command + DTR/RTS hardware reset | Protocol for normal use; DTR/RTS for unresponsive devices |
| Lua REPL | Full interactive REPL | Multi-line input, prompts, history on host side |
| Chunk size | Start 4096, adaptive negotiation | Max throughput at 115200 baud; auto-downgrade on CRC errors |
| Protocol framing | Binary: `AA 55` + cmd + len(LE) + payload + CRC8 | Compact, efficient, well-proven pattern |
| Port detection | Reuse xtask logic (scan `/dev/ttyUSB*`, probe with espflash) | Already proven, avoids duplication |

---

## Protocol Specification

### Physical Layer

- UART0, 115200 baud (default), 8N1
- CH340 USB-serial bridge on CYD
- DTR/RTS lines connected to EN/IO0 for hardware reset

### Packet Format

```
Offset  Size    Field
------  ------  -----
0       2       Sync bytes: 0xAA 0x55
2       1       Command type (u8)
3       2       Payload length (u16 LE)
5       N       Payload (0..65535 bytes)
5+N     1       CRC-8/MAXIM over [cmd, len_lo, len_hi, payload...]
```

Max packet size: 65540 bytes (2 sync + 1 cmd + 2 len + 65535 payload + 1 CRC).

### CRC-8/MAXIM

Polynomial 0x31, init 0x00, reflect in/out.  Covers cmd byte through last
payload byte (inclusive).  Well-tested, 1-byte overhead, low collision rate.

### Command Types

#### System (0x00–0x0F)

| Cmd | Name | Payload (request) | Response |
|-----|------|-------------------|----------|
| 0x01 | `VERSION` | — | `{ version: u32, protocol: u32, board: [u8;32] }` |
| 0x02 | `REBOOT` | `{ flag: u8 }` (0=normal, 1=recovery) | `OK` then device resets |
| 0x03 | `PING` | — | `OK` (keepalive) |
| 0x04 | `SET_BAUD` | `{ baud: u32 }` | `OK` (device switches UART baud after 100ms delay) |
| 0x05 | `NACK` | `{ reason: u8 }` | — (device→host only: protocol-level rejection) |

#### Filesystem (0x10–0x1F)

| Cmd | Name | Payload (request) | Response |
|-----|------|-------------------|----------|
| 0x10 | `FS_LIST` | `{ path_len: u16, path: [u8] }` | `OK` + `{ count: u32, entries: DirEntry[] }` |
| 0x11 | `FS_STAT` | `{ path_len: u16, path: [u8] }` | `OK` + `{ size: u64, is_dir: bool, mtime: u64 }` |
| 0x12 | `FS_READ` | `{ path_len: u16, path: [u8], offset: u64, len: u32 }` | `DATA` + `{ data: [u8] }` |
| 0x13 | `FS_WRITE` | `{ path_len: u16, path: [u8], size: u64, crc: u32 }` | `OK` (device ready for chunks) |
| 0x14 | `FS_WRITE_CHUNK` | `{ seq: u32, data: [u8] }` | `OK` (device sends per-chunk ACK) |
| 0x15 | `FS_WRITE_DONE` | `{ total_crc: u32 }` | `OK` (transfer complete) |
| 0x16 | `FS_MKDIR` | `{ path_len: u16, path: [u8] }` | `OK` |
| 0x17 | `FS_REMOVE` | `{ path_len: u16, path: [u8] }` | `OK` |

`DirEntry`: `{ name_len: u16, name: [u8], size: u64, is_dir: bool }`

#### Display (0x20–0x2F)

| Cmd | Name | Payload (request) | Response |
|-----|------|-------------------|----------|
| 0x20 | `DISP_CLEAR` | — | `OK` |
| 0x21 | `DISP_TEXT` | `{ x: u16, y: u16, fg: u16, bg: u16, text_len: u16, text: [u8] }` | `OK` |
| 0x22 | `DISP_SIZE` | — | `{ w: u16, h: u16 }` |
| 0x23 | `DISP_STATUS` | `{ text_len: u16, text: [u8] }` | `OK` (render status line at bottom) |

#### Lua (0x30–0x3F)

| Cmd | Name | Payload (request) | Response |
|-----|------|-------------------|----------|
| 0x30 | `LUA_PING` | — | `OK` (Lua runtime alive) |
| 0x31 | `LUA_EVAL` | `{ code_len: u32, code: [u8] }` | `DATA` + `{ result_len: u32, result: [u8] }` or `ERR` + `{ msg: [u8] }` |
| 0x32 | `LUA_RESET` | — | `OK` (destroy and re-create Lua state) |
| 0x33 | `LUA_EVENT` | — | `{ event_len: u16, event: [u8] }` or empty (non-blocking poll) |

### Adaptive Chunk Size

- Initial chunk size: 4096 bytes
- On CRC error: halve chunk size (min 256 bytes)
- On N consecutive successful transfers (N=10): attempt doubling (max 4096)
- Host tracks error rate; device just ACKs what it receives

### Transfer Flow: `push` (host → device)

```
Host                              Device
  │── FS_WRITE {path, size, crc} ──▶│  (open file for writing)
  │◀──── OK ────────────────────────│
  │── FS_WRITE_CHUNK {0, data} ────▶│  (write chunk)
  │◀──── OK ────────────────────────│
  │── FS_WRITE_CHUNK {1, data} ────▶│
  │◀──── OK ────────────────────────│
  │        ... (repeat) ...          │
  │── FS_WRITE_DONE {total_crc} ──▶│  (verify + flush)
  │◀──── OK ────────────────────────│
```

### Transfer Flow: `pull` (device → host)

```
Host                              Device
  │── FS_READ {path, offset, len} ─▶│
  │◀──── DATA {data} ──────────────│  (may be chunked for large files)
  │── FS_READ {path, offset+N, len}▶│
  │◀──── DATA {data} ──────────────│
  │        ... (repeat) ...          │
```

For files > chunk_size, host sends multiple FS_READ requests with offset.
For files that fit in one packet, single DATA response.

---

## File Tree (new/modified)

```
flashpoint-cli/                          # NEW — host CLI crate
├── Cargo.toml
├── src/
│   ├── main.rs                          # CLI entry, clap parser
│   ├── protocol.rs                      # Packet framing, CRC, send/recv
│   ├── serial.rs                        # Serial port management, auto-detect
│   ├── commands/
│   │   ├── mod.rs
│   │   ├── console.rs                   # flashpoint console (raw passthrough)
│   │   ├── reboot.rs                    # flashpoint reboot [recovery]
│   │   ├── lua.rs                       # flashpoint lua (interactive REPL)
│   │   ├── list.rs                      # flashpoint list [dir]
│   │   ├── push.rs                      # flashpoint push <local> [device]
│   │   └── pull.rs                      # flashpoint pull <device> [local]
│   └── transfer.rs                      # Adaptive chunk transfer engine

firmware/src/
├── runtime/
│   ├── mod.rs                           # ADD: pub mod protocol;
│   ├── protocol/
│   │   ├── mod.rs                       # NEW — protocol handler entry
│   │   ├── framing.rs                   # NEW — packet parse state machine
│   │   ├── commands.rs                  # NEW — command dispatch
│   │   └── fs.rs                        # NEW — filesystem command handlers
│   └── lua.rs                           # MODIFY — use protocol for display

common/src/
├── fs.rs                                # MODIFY — add list_dir() to FileSystem trait
├── protocol.rs                          # NEW — shared protocol constants/types
├── io.rs                                # MODIFY — add uart_write_bytes() to Platform

firmware/src/fs/
├── fat.rs                               # MODIFY — implement list_dir()
├── exfat.rs                             # MODIFY — implement list_dir()

firmware/src/stage1/
├── cyd.rs                               # MODIFY — replace recovery menu with protocol handler
├── mod.rs                               # no changes

common/src/recovery.rs                   # MODIFY — gut recovery UI, keep boot gate + NVS
```

---

## Implementation Steps

### Phase 1: Protocol Foundation

#### Step 1.1: Shared protocol constants (`common/src/protocol.rs`)
- Define command type enums (System, Filesystem, Display, Lua)
- Define packet constants (SYNC bytes, max payload, error codes)
- CRC-8/MAXIM implementation (or pull in a tiny crc8 crate)
- Both device and host import these for wire compatibility

#### Step 1.2: Platform UART write (`common/src/io.rs`)
- Add `fn uart_write_bytes(&self, data: &[u8])` to Platform trait
- Default impl: write to fd 1 (stdout) via ESP-IDF `write()` syscall
- Non-ESP-IDF: no-op (same pattern as `uart_poll_byte`)
- CYD HAL: no override needed (fd 1 is UART0)

#### Step 1.3: Device protocol handler skeleton (`firmware/src/runtime/protocol/`)
- `framing.rs`: Packet parse state machine (Sync → Cmd → Len → Payload → CRC)
- `mod.rs`: Main handler loop: poll UART → parse → dispatch → respond
- `commands.rs`: Command dispatch table (placeholder handlers returning OK)
- `fs.rs`: Filesystem command implementations (see Step 2.x)

#### Step 1.4: Host protocol client (`flashpoint-cli/src/protocol.rs`)
- Packet builder: assemble + CRC compute
- Packet reader: parse incoming packets from serial
- Timeout/retry logic
- Adaptive chunk size tracking

#### Step 1.5: Host CLI skeleton (`flashpoint-cli/src/main.rs`)
- Clap parser with subcommands: `console`, `reboot`, `lua`, `list`, `push`, `pull`
- Serial port detection (reuse xtask logic + `serialport` crate)
- Common `connect()` function that opens port, sends PING, waits for VERSION

### Phase 2: Filesystem Commands

#### Step 2.1: FileSystem trait extension (`common/src/fs.rs`)
- Add `fn list_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, FsError>`
- Add `DirEntry` struct: `{ name: String, size: u64, is_dir: bool }`
- Add `fn mkdir(&mut self, path: &str) -> Result<(), FsError>` (default: Unsupported)
- Add `fn remove(&mut self, path: &str) -> Result<(), FsError>` (default: Unsupported)

#### Step 2.2: FAT32 list_dir (`firmware/src/fs/fat.rs`)
- Use `mgr.iterate_dir(raw_root, |entry| { ... })` to enumerate
- Filter `.` and `..` entries
- Return `DirEntry` list

#### Step 2.3: exFAT list_dir (`firmware/src/fs/exfat.rs`)
- Use `fs.read_dir(path)` → `DirectoryIterator::next_entry()` loop
- Handle the `&mut` aliasing via the existing Option-take pattern

#### Step 2.4: Device filesystem command handlers (`firmware/src/runtime/protocol/fs.rs`)
- FS_LIST: mount FS → list_dir → serialize entries → send DATA
- FS_STAT: mount FS → open file → get size → send DATA
- FS_READ: mount FS → open file → seek → read → send DATA
- FS_WRITE: mount FS → open for write → ACK → await chunks → write → verify CRC
- FS_WRITE_CHUNK: receive chunk → write to file → ACK
- FS_WRITE_DONE: verify total CRC → close file → ACK
- FS_MKDIR: mount FS → mkdir → ACK
- FS_REMOVE: mount FS → remove → ACK

#### Step 2.5: Host list command (`flashpoint-cli/src/commands/list.rs`)
- Send FS_LIST, parse DirEntry array, format as table (name, size, type)

#### Step 2.6: Host push command (`flashpoint-cli/src/commands/push.rs`)
- Read local file → send FS_WRITE with path+size → send chunks → send FS_WRITE_DONE
- Progress bar with transfer speed

#### Step 2.7: Host pull command (`flashpoint-cli/src/commands/pull.rs`)
- Send FS_STAT to get size → send FS_READ requests → assemble file locally
- Progress bar

### Phase 3: Display + Lua REPL + Console

#### Step 3.1: Device display commands (`firmware/src/runtime/protocol/`)
- DISP_CLEAR: call `platform.display_clear()`
- DISP_TEXT: call `common::gfx::display_text(platform, x, y, text, fg, bg)`
- DISP_SIZE: return `platform.display_width()`, `platform.display_height()`
- DISP_STATUS: render status text at bottom of display

#### Step 3.2: Device Lua REPL commands (`firmware/src/runtime/protocol/`)
- LUA_PING: check Lua state exists (or create if not)
- LUA_EVAL: `luaL_loadbuffer` + `lua_pcall` → capture output → return result
- LUA_RESET: `lua_close` + `luaL_newstate` → fresh state
- LUA_EVENT: non-blocking `platform.poll_event()` → return event name or empty

#### Step 3.3: Host Lua REPL (`flashpoint-cli/src/commands/lua.rs`)
- Interactive line editor (rustyline or similar)
- Send LUA_EVAL for each line
- Handle multi-line: detect incomplete input (function/if/for without end)
- Display prompt `lua> `
- Send LUA_EVENT periodically for hardware input passthrough

#### Step 3.4: Host console command (`flashpoint-cli/src/commands/console.rs`)
- Enter raw terminal mode (termios)
- Forward all bytes bidirectionally
- Special host-side handling: Ctrl+C → send 0x03, Ctrl+D → exit
- Arrow keys → send ANSI escape sequences (device can interpret for menu nav)

#### Step 3.5: Host reboot command (`flashpoint-cli/src/commands/reboot.rs`)
- Send REBOOT command with flag (0=normal, 1=recovery)
- Also support DTR/RTS pulse for hardware reset
- `--recovery` flag sets NVS boot-mode to "lua" then reboots

### Phase 4: Integration + Cleanup

#### Step 4.1: Wire protocol handler into recovery entry
- `firmware/src/stage1/cyd.rs`: replace recovery menu dispatch with protocol handler
- Boot gate stays (GRUB-style 5s timeout)
- Recovery logs status to UART while waiting for host connection
- On protocol PING: enter protocol handler loop

#### Step 4.2: Gut on-device recovery UI
- `common/src/recovery.rs`: remove `recovery_display_menu()`, `recovery_console()`
- Keep: `boot_recovery_gate()`, `boot_mode()` NVS read, `recovery_main()` skeleton
- `recovery_main()` now enters protocol handler instead of menu
- Device display shows "FLASHPOINT RECOVERY — waiting for connection..." splash

#### Step 4.3: Lua runtime integration
- `firmware/src/runtime/lua.rs`: when in Lua boot mode, enter protocol-based REPL
  instead of hardcoded event loop
- LUA_EVAL handler creates/reuses Lua state, loads+executes code
- LUA_EVENT handler polls hardware events for Lua `event()` function

#### Step 4.4: Add `flashpoint-cli` to workspace
- Update root `Cargo.toml` to include `flashpoint-cli` in workspace members
- Not in default-members (host-only tool)

---

## Risks & Mitigations

| Risk | Impact | Mitigation |
|------|--------|------------|
| UART data corruption | Transfer failures | CRC-8 per packet; adaptive chunk size; retransmit on timeout |
| Lua REPL state leaks between evals | Unpredictable behavior | LUA_RESET command; detect corrupted state via LUA_PING |
| Large file transfer over slow UART | Minutes for MB-scale files | Adaptive chunk negotiation; progress bar; `--baud` option |
| Protocol deadlock (both sides waiting) | Device hangs | Timeouts on both sides; NACK for unexpected packets; keepalive PING |
| exFAT `&mut` aliasing in list_dir | Compile error or UB | Same Option-take pattern used for file reads |
| Recovery gate race with protocol | Host can't connect in time | Extend gate to 10s; protocol PING during gate extends it |

---

## Testing Strategy

1. **Unit tests** for CRC-8, packet framing, protocol constants (common crate)
2. **QEMU testing** for protocol handler + filesystem commands (no real SD needed)
3. **Host integration test** with QEMU: `flashpoint list`, `flashpoint push/pull`
4. **Lua REPL test**: send eval commands, verify output
5. **Manual CYD testing**: full flow — reboot → recovery → list → push app.lua → lua eval
6. **Stress test**: push 1MB file, verify CRC, pull back, diff

---

## Open Questions

1. **Should `flashpoint console` auto-detect recovery mode?** (i.e., send VERSION first, if device responds differently in recovery vs runtime)
2. **Lua state lifetime**: should the Lua state persist across LUA_EVAL calls (REPL semantics) or reset each time?  (Recommendation: persist — matches interactive REPL expectation)
3. **exFAT write support**: currently `write_file()` returns Unsupported.  Should we implement it for `flashpoint push`?
4. **Baud rate negotiation**: `SET_BAUD` command is defined but when should the host attempt higher speeds?  (Recommendation: after first successful transfer at 115200, offer upgrade to 921600)
