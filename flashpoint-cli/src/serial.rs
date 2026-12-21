/// Serial port management: auto-detect, open, read/write.

use crate::protocol;
use crate::protocol::{Cmd, Packet, MAX_PACKET};
use serialport::{DataBits, FlowControl, Parity, StopBits};
use std::io::{Read, Write};
use std::time::{Duration, Instant};

pub struct SerialConnection {
    port: Box<dyn serialport::SerialPort>,
}

impl SerialConnection {
    /// Open a serial port at the given baud rate.
    pub fn open(port: &str, baud: u32) -> Result<Self, Box<dyn std::error::Error>> {
        let port = serialport::new(port, baud)
            .data_bits(DataBits::Eight)
            .parity(Parity::None)
            .stop_bits(StopBits::One)
            .flow_control(FlowControl::None)
            .timeout(Duration::from_millis(100))
            .open()?;
        Ok(Self { port })
    }

    /// Wait for the device version banner ("Flashpoint ..." or "FLASHPOINT ...").
    /// Returns Ok(true) if banner was found, Ok(false) if timed out (device
    /// may already be in protocol mode from a previous connection).
    pub fn wait_for_banner(&mut self, timeout: Duration) -> Result<bool, Box<dyn std::error::Error>> {
        let deadline = Instant::now() + timeout;
        let mut buf = [0u8; 512];
        let mut accumulated = Vec::new();

        while Instant::now() < deadline {
            match self.port.read(&mut buf) {
                Ok(n) if n > 0 => {
                    accumulated.extend_from_slice(&buf[..n]);
                    let s = String::from_utf8_lossy(&accumulated).to_lowercase();
                    if s.contains("flashpoint") {
                        return Ok(true);
                    }
                }
                _ => {}
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        Ok(false)
    }

    /// Send a Ping command and wait for Ok — confirms the device is in
    /// protocol mode and ready.  Used as a handshake after connecting.
    pub fn handshake(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        self.send_command(protocol::Cmd::Ping, &[])?;
        match self.recv_response(Duration::from_secs(2)) {
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Ok => Ok(()),
            Ok(Some(pkt)) => Err(format!("unexpected response: {:?}", pkt.cmd).into()),
            Ok(None) => Err("no response to Ping".into()),
            Err(e) => Err(e),
        }
    }

    /// Change the local baud rate (device side via SetBaud command).
    pub fn set_baud_rate(&mut self, baud: u32) -> Result<(), Box<dyn std::error::Error>> {
        self.port.set_baud_rate(baud)?;
        Ok(())
    }

    /// Send a raw packet.
    pub fn send_packet(&mut self, pkt: &Packet) -> Result<(), Box<dyn std::error::Error>> {
        let encoded = pkt.encode();
        self.port.write_all(&encoded)?;
        self.port.flush()?;
        Ok(())
    }

    /// Send a command with payload.
    pub fn send_command(&mut self, cmd: Cmd, payload: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
        self.send_packet(&Packet::with_payload(cmd, payload))
    }

    /// Receive one packet (blocking with timeout).
    pub fn recv_packet(&mut self, timeout: Duration) -> Result<Packet, Box<dyn std::error::Error>> {
        let deadline = Instant::now() + timeout;
        let mut buf = [0u8; MAX_PACKET];
        let mut accum = Vec::new();

        loop {
            if Instant::now() >= deadline {
                return Err("Timeout waiting for packet".into());
            }

            match self.port.read(&mut buf) {
                Ok(0) => {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                Ok(n) => {
                    accum.extend_from_slice(&buf[..n]);
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut => {
                    continue;
                }
                Err(e) => return Err(e.into()),
            }

            // Try to parse a packet from accumulated data
            if let Some(pos) = accum.windows(2).position(|w| w == crate::protocol::SYNC) {
                // Skip garbage before sync
                if pos > 0 {
                    accum.drain(..pos);
                }

                // Need at least: sync(2) + cmd(1) + len(2) + crc(1) = 6 bytes
                if accum.len() < 6 {
                    continue;
                }

                let cmd_byte = accum[2];
                let len_lo = accum[3] as u16;
                let len_hi = accum[4] as u16;
                let payload_len = len_lo | (len_hi << 8);
                let total = 2 + 1 + 2 + payload_len as usize + 1; // sync + cmd + len + payload + crc

                if accum.len() < total {
                    continue;
                }

                // Verify CRC
                use crc::{Crc, CRC_8_MAXIM_DOW};
                const CRC8: Crc<u8> = Crc::<u8>::new(&CRC_8_MAXIM_DOW);
                let data = &accum[2..2 + 1 + 2 + payload_len as usize];
                let expected_crc = CRC8.checksum(data);
                let actual_crc = accum[total - 1];

                let packet_bytes: Vec<u8> = accum.drain(..total).collect();

                if expected_crc != actual_crc {
                    // CRC mismatch — skip sync and retry
                    continue;
                }

                let cmd = Cmd::from_byte(cmd_byte)
                    .ok_or_else(|| format!("Unknown command byte: 0x{:02X}", cmd_byte))?;
                let mut pkt = Packet::new(cmd);
                pkt.payload = packet_bytes[5..5 + payload_len as usize].to_vec();
                return Ok(pkt);
            }
        }
    }

    /// Receive a response packet, returning Ok(Some) or None on timeout.
    pub fn recv_response(
        &mut self,
        timeout: Duration,
    ) -> Result<Option<Packet>, Box<dyn std::error::Error>> {
        match self.recv_packet(timeout) {
            Ok(pkt) => Ok(Some(pkt)),
            Err(e) => {
                if e.to_string().contains("Timeout") {
                    Ok(None)
                } else {
                    Err(e)
                }
            }
        }
    }

    /// Read raw bytes (for console passthrough).
    pub fn try_read(&mut self) -> Result<Option<Vec<u8>>, Box<dyn std::error::Error>> {
        let mut buf = [0u8; 512];
        match self.port.read(&mut buf) {
            Ok(0) => Ok(None),
            Ok(n) => Ok(Some(buf[..n].to_vec())),
            Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Write raw bytes (for console passthrough).
    pub fn write_all(&mut self, data: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
        self.port.write_all(data)?;
        self.port.flush()?;
        Ok(())
    }
}

/// Auto-detect a serial port.
pub fn resolve_port(name: Option<&str>) -> Result<String, Box<dyn std::error::Error>> {
    if let Some(n) = name {
        return Ok(n.to_string());
    }

    let ports = serialport::available_ports()?;
    for p in &ports {
        let name = p.port_name.to_lowercase();
        // Common USB-serial chips
        if name.contains("usbserial")
            || name.contains("usbmodem")
            || name.contains("ch340")
            || name.contains("cp210")
            || name.contains("ftdi")
            || name.contains("ttyusb")
            || name.contains("ttyacm")
        {
            return Ok(p.port_name.clone());
        }
    }

    if !ports.is_empty() {
        return Ok(ports[0].port_name.clone());
    }

    Err("No serial ports found".into())
}
