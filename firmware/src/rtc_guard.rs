//! Anti-boot-loop guard for the CYD boot path.
//!
//! Problem: if `cyd_boot()` HardFaults (e.g. inside `exfat-slim::mount()` on a
//! real exFAT card), the chip reboots and immediately HardFaults again — an
//! infinite boot loop with no way to recover without reflashing.
//!
//! Fix: stash a magic value in **RTC slow memory** (`0x50000000`) which
//! survives a software reset (`esp_restart`) but is cleared on a power cycle.
//! We set the flag after the recovery gate passes and clear it only after the
//! ROM has been successfully dispatched. On entry, if the flag is already set,
//! the previous boot crashed → drop straight into recovery instead of looping.
//!
//! RTC slow memory is accessed as a raw `u32` pointer. The address
//! (`SOC_RTC_DATA_LOW == 0x50000000`) is reserved by the hardware and is never
//! touched by the C runtime or the firmware's `.bss`/`.data`, so it is safe to
//! use as a 4-byte scratch cell.

#[cfg(feature = "board-cyd")]
pub mod rtc_guard {
    /// Base of RTC slow memory on the ESP32 (SOC_RTC_DATA_LOW).
    const RTC_SLOW_MEM_BASE: *mut u32 = 0x5000_0000 as *mut u32;

    /// We use the very first word of RTC slow memory as our boot-attempt cell.
    const SLOT: isize = 0;

    /// Magic written once the boot sequence has started (gate passed, before
    /// the risky SD mount). If we see this on entry, the last boot never
    /// reached `clear_boot_started()` → it crashed.
    const BOOT_STARTED_MAGIC: u32 = 0x464C_5054; // "FLPT"

    /// Write the boot-started magic into RTC slow memory.
    pub fn mark_boot_started() {
        // Safe: RTC slow memory is a dedicated hardware scratch region; we own
        // the first word and only ever write a single aligned u32.
        unsafe {
            RTC_SLOW_MEM_BASE.offset(SLOT).write_volatile(BOOT_STARTED_MAGIC);
        }
    }

    /// Clear the boot-attempt cell. Called after the ROM has been successfully
    /// dispatched, so a normal boot does not trip the guard on the next reset.
    pub fn clear_boot_started() {
        unsafe {
            RTC_SLOW_MEM_BASE.offset(SLOT).write_volatile(0);
        }
    }

    /// True if the boot-started magic is present — i.e. the previous boot
    /// started but never finished (it crashed before clearing the flag).
    pub fn previous_boot_crashed() -> bool {
        let v = unsafe { RTC_SLOW_MEM_BASE.offset(SLOT).read_volatile() };
        v == BOOT_STARTED_MAGIC
    }
}
