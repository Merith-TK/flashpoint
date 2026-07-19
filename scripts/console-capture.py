#!/usr/bin/env python3
"""console-capture.py — non-interactive serial capture for Flashpoint devices.

Opens a serial port, optionally pulses EN to reset the chip, and streams the
device output to stdout (and optionally a log file). No TTY is required, so this
works for automated capture / CI / agent use where `espflash monitor` (which
needs an interactive terminal) cannot.

The CYD (ESP32-2432S028R) uses a CH340 USB-serial bridge. The reset pulse uses
the esptool convention: EN is driven by RTS, BOOT (GPIO0) by DTR. To reset into
a normal boot we hold EN low briefly while BOOT stays high.

Usage:
    python3 console-capture.py [--port /dev/ttyUSB0] [--baud 115200]
                               [--duration 12] [--reset 1|0] [--log path]

Requires: pyserial (pip install pyserial  /  pacman -S python-pyserial)
"""

import argparse
import sys
import time

try:
    import serial
except ImportError:
    sys.stderr.write(
        "ERROR: pyserial is not installed. Install it with:\n"
        "    pip install pyserial\n"
        "  or (Arch): pacman -S python-pyserial\n"
    )
    sys.exit(1)


def reset_chip(ser: "serial.Serial") -> None:
    """Pulse EN (RTS) low to reset the chip into a normal boot."""
    # Idle: both control lines high (esptool convention).
    ser.dtr = False
    ser.rts = False
    time.sleep(0.05)
    # Hold EN low briefly.
    ser.rts = True
    time.sleep(0.10)
    ser.rts = False
    time.sleep(0.20)


def main() -> int:
    parser = argparse.ArgumentParser(description="Non-interactive Flashpoint serial capture")
    parser.add_argument("--port", default="/dev/ttyUSB0", help="Serial port (default: /dev/ttyUSB0)")
    parser.add_argument("--baud", type=int, default=115200, help="Baud rate (default: 115200)")
    parser.add_argument("--duration", type=int, default=12, help="Capture duration in seconds")
    parser.add_argument("--reset", type=int, default=1, choices=[0, 1],
                        help="Pulse EN to reset the chip before capturing (default: 1)")
    parser.add_argument("--log", default=None, help="Also append output to this file")
    args = parser.parse_args()

    try:
        ser = serial.Serial(args.port, args.baud, timeout=0.3)
    except Exception as exc:  # noqa: BLE001 - surface a clear message
        sys.stderr.write(f"ERROR: cannot open {args.port}: {exc}\n")
        sys.stderr.write(
            "If permission is denied, you may need to be in the 'uucp' group\n"
            "or install the Flashpoint udev rule (scripts/99-flashpoint.rules).\n"
        )
        return 1

    logfh = None
    if args.log:
        logfh = open(args.log, "a", buffering=1)

    if args.reset:
        reset_chip(ser)

    deadline = time.time() + args.duration
    try:
        while time.time() < deadline:
            chunk = ser.read(4096)
            if chunk:
                sys.stdout.buffer.write(chunk)
                sys.stdout.buffer.flush()
                if logfh:
                    logfh.buffer.write(chunk)
                    logfh.buffer.flush()
    except KeyboardInterrupt:
        pass
    finally:
        ser.close()
        if logfh:
            logfh.close()

    sys.stderr.write(f"\n=== capture finished ({args.duration}s) ===\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
