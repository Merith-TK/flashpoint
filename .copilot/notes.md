# Agent Notes — Flashpoint

## Lessons

### exFAT boot-loop on CYD (2026-07-19) — ROOT CAUSE FOUND
- **Symptom:** device HardFaults in `exfat-slim::mount()` on a real exFAT card and
  reboots forever. Serial shows `Backtrace:` with NO `panicked at` line → it is a
  CPU exception (HardFault), not a Rust panic. A returned `Err` from mount would
  have logged `[fs/exfat] mount failed` and dropped to recovery; absence of that
  log proves it's an exception, not a handled error.
- **ACTUAL ROOT CAUSE (resolved in 5b2690d):** the HardFault was an **OOM abort**,
  not a stack overflow or bad pointer. addr2line on the faulting PC
  (`0x4010e7e6`) decoded the backtrace:
  `exfat_slim mount → CydPlatform::sd_read_sectors → vec![embedded_sdmmc::Block::new(); num]
   → alloc::raw_vec::handle_error → rust_oom → std::process::abort → HardFault`.
  `sd_read_sectors` did `let num = buf.len()/512; vec![Block::new(); num]` —
  allocating `num` 512-byte blocks on the HEAP up front. When exfat-slim handed it
  a large buffer (or the allocator was tight during mount) this OOM'd and aborted
  the chip → reboot → crash again = boot loop.
- **FIX:** read/write one 512-byte block at a time into a single reused **stack**
  `Block`, looping over `num` sectors. Zero heap allocation on the SD path, so it
  can never OOM regardless of buffer size. Same for `sd_write_sectors`.
- **addr2line workflow that cracked it:** the flashed ELF lives at the WORKSPACE
  `target/xtensa-esp32-espidf/release/firmware` (NOT `firmware/target/` — cargo
  uses the workspace target dir). Build release with the esp toolchain, then
  `xtensa-esp32-elf-addr2line -e <elf> -C -f -p <pc>` (pass the PC WITHOUT a
  `0x` prefix if the tool rejects it; the workspace-path ELF is required — a
  freshly built ELF matches the flashed one only if built from the same source +
  profile). The repeating frame addresses in a backtrace = deep recursion or a
  tight call cycle, but here it was OOM (rust_oom in the trace is the tell).
- **The anti-boot-loop RTC guard (6338004) was essential** to even get a clean
  second-boot capture: without it the device looped too fast to read. With it,
  the 2nd boot printed `BOOT FAILED — previous attempt crashed` and dropped to
  recovery, giving us the full backtrace.
- **`bisync` reality:** `exfat-slim`'s `#[bisync]` in *sync* mode (`bisync_macros`
  `internal_strip_async`) just strips `async`/`await` — it is NOT a generator/state
  machine and does NOT heap-allocate. So `mount()` is a plain recursive blocking fn.
  The upcase table in memory is only `[u16; 128]`; mount reads just 3 sectors. A
  pure data-size stack overflow *inside* mount is therefore unlikely — suspect a
  bad-pointer/illegal access in exfat-slim 0.4.1 on Xtensa, or an SD-read issue.
- **`cfdisk` ≠ format:** `cfdisk` only writes the partition table; it does NOT
  create a filesystem. A card "reformatted with cfdisk" still has garbage at the
  partition LBA unless `mkfs.exfat` was also run. (User confirmed they DID run
  mkfs.exfat, so their card was genuinely exFAT — but this is a classic trap.)
- **RTC slow memory for boot-loop guards:** ESP-IDF v5.3.2 has NO public
  `rtc_mem_write`/`rtc_mem_read`. Use the raw pointer `0x50000000`
  (`SOC_RTC_DATA_LOW`) as a `volatile u32` scratch cell — survives `esp_restart`
  but is cleared on power-cycle. Perfect for an "previous boot crashed" flag.
- **Diagnosing Xtensa HardFaults:** always ask for the line ABOVE `Backtrace:`
  (`Guru Meditation Error: Core 0 panic'ed (LoadProhibited/StoreProhibited/
  IllegalInstruction/StackCanary)`) and keep the built ELF for
  `xtensa-esp32-elf-addr2line -e <elf> -aCfipe <pc>`. StackCanary → raise
  `CONFIG_ESP_MAIN_TASK_STACK_SIZE`; LoadProhibited/IllegalInstruction → lib bug.

### Build/test environment
- ESP toolchain is at `~/.rustup/toolchains/esp/bin/cargo` (NOT a `+esp` shim).
  Build firmware with `export PATH="$HOME/.rustup/toolchains/esp/bin:$PATH"` and
  `-Zbuild-std=std,panic_abort --target xtensa-esp32-espidf` from the `firmware/`
  dir (so `firmware/.cargo/config.toml` ldproxy linker is used).
- board-qemu REQUIRES `FLASHPOINT_ROM_PATH` at compile time (include_bytes!). Set
  it to `../flashpoint.rom` (or any file) for a check build.
- `cargo test -p common` (host, 19 tests) and `cargo test -p xtask` (12 tests) run
  without the esp toolchain. `cargo check -p firmware --no-default-features
  --features board-cyd` verifies the on-device build.
- No device in the sandbox; all on-device verification is the user's. Console is
  non-interactive via `cargo xtask console-capture` (pyserial); `espflash monitor`
  needs an interactive TTY and fails here.
