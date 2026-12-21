/// Flashpoint UART console handler — device side.
///
/// Runs as the primary interface when the device boots into recovery/protocol
/// mode.  Reads text commands from UART, dispatches to handlers.  `lua`
/// enters a raw Lua REPL that takes over the UART until `:exit`.
///
/// The binary packet protocol (used by `flashpoint list/push/pull`) is still
/// available — the handler auto-detects sync bytes (`0xAA 0x55`) and
/// switches to packet mode transparently.

use common::Platform;

mod console;
mod editor;
pub mod framing;
mod lua;
mod packet;
mod packet_fs;
mod util;

use console::dispatch_line;
use packet::handle_packet_mode;
use util::{push_byte, uart_write, wait_for_byte};

// ─── Public entry point ─────────────────────────────────────────────────────

/// Enter the UART console loop.  Never returns.
pub fn handler_loop(platform: &dyn Platform) -> ! {
    // Blank the screen to black on entry
    let _ = platform.display_clear();

    // Send a banner so the host knows we're here
    uart_write(platform, b"\r\n");
    uart_write(platform, b"FLASHPOINT v0.1.0\r\n");
    uart_write(platform, b"Type 'help' for commands.\r\n\r\n");

    let mut line_buf = [0u8; 256];
    let mut line_pos: usize;

    loop {
        // Print prompt
        uart_write(platform, b"> ");

        // Read a line
        line_pos = 0;
        loop {
            let byte = match platform.uart_poll_byte() {
                Some(b) => b,
                None => {
                    platform.sleep_ms(1);
                    continue;
                }
            };

            // Auto-detect binary packet protocol (sync bytes)
            if line_pos == 0 && byte == 0xAA {
                // Might be a protocol packet — peek for 0x55
                let second = wait_for_byte(platform, 100);
                if second == Some(0x55) {
                    // It's a packet — switch to packet mode
                    handle_packet_mode(platform, byte);
                    // After packet is processed, back to console
                    break;
                }
                // Not a packet — treat 0xAA as normal input
                if let Some(b) = second {
                    push_byte(b, &mut line_pos, &mut line_buf, platform);
                }
                continue;
            }

            match byte {
                b'\r' | b'\n' => {
                    uart_write(platform, b"\r\n");
                    break;
                }
                0x7F | 0x08 => {
                    // Backspace / DEL
                    if line_pos > 0 {
                        line_pos -= 1;
                        uart_write(platform, b"\x08 \x08");
                    }
                }
                b'\x03' => {
                    // Ctrl+C — cancel line
                    uart_write(platform, b"^C\r\n");
                    line_pos = 0;
                    break;
                }
                b'\x04' => {
                    // Ctrl+D — empty input, ignore
                }
                b' '..=b'~' => {
                    push_byte(byte, &mut line_pos, &mut line_buf, platform);
                }
                _ => {
                    // Ignore other bytes (Ctrl+Q, etc.)
                }
            }
        }

        // Parse and execute
        if line_pos > 0 {
            let line = core::str::from_utf8(&line_buf[..line_pos])
                .unwrap_or("")
                .trim()
                .to_owned();
            dispatch_line(platform, &line);
        }
    }
}
