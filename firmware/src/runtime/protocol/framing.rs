/// UART packet framing for the Flashpoint protocol.
///
/// Handles parsing incoming bytes into complete packets and building
/// outgoing packets with CRC-8 integrity checks.

use common::{crc8, Cmd, MAX_PAYLOAD, SYNC};

// ─── Packet representation ──────────────────────────────────────────────────

/// A parsed protocol packet.
///
/// Uses a heap-allocated `Vec<u8>` for payload to keep `Packet` small on the
/// stack (~32 bytes).  The previous `[u8; 65535]` inline array caused stack
/// overflows on the 32 KiB main task.
#[derive(Debug)]
pub struct Packet {
    pub cmd: Cmd,
    payload: Vec<u8>,
}

impl Packet {
    /// Create a packet with no payload.
    pub fn new(cmd: Cmd) -> Self {
        Self {
            cmd,
            payload: Vec::new(),
        }
    }

    /// Create a packet with a payload.
    pub fn with_payload(cmd: Cmd, data: &[u8]) -> Self {
        Self {
            cmd,
            payload: data.to_vec(),
        }
    }

    /// Get the payload as a byte slice.
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    /// Get the payload as a mutable byte slice.
    pub fn payload_mut(&mut self) -> &mut [u8] {
        &mut self.payload
    }

    /// Payload length.
    pub fn payload_len(&self) -> usize {
        self.payload.len()
    }

    /// Write this packet into `buf`, returning the number of bytes written.
    /// `buf` must be at least `self.encoded_len()` bytes.
    pub fn encode(&self, buf: &mut [u8]) -> usize {
        let total = self.encoded_len();
        if buf.len() < total {
            return 0;
        }

        let mut pos = 0;

        // Sync bytes
        buf[pos..pos + 2].copy_from_slice(&SYNC);
        pos += 2;

        // Command
        buf[pos] = self.cmd as u8;
        pos += 1;

        // Payload length (u16 LE)
        let len = self.payload_len() as u16;
        buf[pos] = (len & 0xFF) as u8;
        buf[pos + 1] = ((len >> 8) & 0xFF) as u8;
        pos += 2;

        // Payload
        buf[pos..pos + self.payload_len()].copy_from_slice(self.payload());
        pos += self.payload_len();

        // CRC-8 over cmd + len + payload
        let crc_data = &buf[2..pos];
        buf[pos] = crc8(crc_data);
        pos += 1;

        pos
    }

    /// Total encoded size of this packet.
    pub fn encoded_len(&self) -> usize {
        2 + 1 + 2 + self.payload_len() + 1 // sync + cmd + len + payload + crc
    }
}

// ─── Parser state machine ───────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParseState {
    /// Waiting for first sync byte (0xAA).
    Sync0,
    /// Waiting for second sync byte (0x55).
    Sync1,
    /// Reading command byte.
    Cmd,
    /// Reading payload length low byte.
    LenLo,
    /// Reading payload length high byte.
    LenHi,
    /// Reading payload bytes.
    Payload,
    /// Reading CRC byte.
    Crc,
}

/// Incremental packet parser.  Feed bytes one at a time; when a complete
/// packet is assembled, `feed_into()` returns `Some((Cmd, usize))` with the
/// payload written into the caller-provided buffer.
///
/// The parser itself is small (~20 bytes).  The payload is stored externally
/// to avoid allocating ~65 KiB on the stack or in the struct.
pub struct Parser {
    state: ParseState,
    cmd: u8,
    len: u16,
    payload_pos: usize,
    crc: u8,
}

impl Parser {
    pub fn new() -> Self {
        Self {
            state: ParseState::Sync0,
            cmd: 0,
            len: 0,
            payload_pos: 0,
            crc: 0,
        }
    }

    /// Reset the parser to the initial state (e.g., after a timeout or error).
    pub fn reset(&mut self) {
        self.state = ParseState::Sync0;
        self.cmd = 0;
        self.len = 0;
        self.payload_pos = 0;
        self.crc = 0;
    }

    /// Feed one byte into the parser, writing the payload into `payload_buf`.
    /// Returns `Some((Cmd, payload_len))` when a complete, valid packet has
    /// been received.  Returns `None` for incomplete or invalid input.
    pub fn feed_into(&mut self, byte: u8, payload_buf: &mut [u8]) -> Option<(Cmd, usize)> {
        match self.state {
            ParseState::Sync0 => {
                if byte == SYNC[0] {
                    self.state = ParseState::Sync1;
                }
                None
            }
            ParseState::Sync1 => {
                if byte == SYNC[1] {
                    self.state = ParseState::Cmd;
                } else if byte == SYNC[0] {
                    // Got AA AA — stay in Sync1 (second AA could be start of new sync)
                } else {
                    self.state = ParseState::Sync0;
                }
                None
            }
            ParseState::Cmd => {
                self.cmd = byte;
                self.len = 0;
                self.payload_pos = 0;
                self.state = ParseState::LenLo;
                None
            }
            ParseState::LenLo => {
                self.len = byte as u16;
                self.state = ParseState::LenHi;
                None
            }
            ParseState::LenHi => {
                self.len |= (byte as u16) << 8;
                if self.len == 0 {
                    self.state = ParseState::Crc;
                } else if self.len as usize > MAX_PAYLOAD {
                    self.state = ParseState::Sync0;
                } else {
                    self.state = ParseState::Payload;
                }
                None
            }
            ParseState::Payload => {
                if self.payload_pos < payload_buf.len() {
                    payload_buf[self.payload_pos] = byte;
                }
                self.payload_pos += 1;
                if self.payload_pos >= self.len as usize {
                    self.state = ParseState::Crc;
                }
                None
            }
            ParseState::Crc => {
                self.crc = byte;

                // Verify CRC over cmd + len + payload.  Use a heap Vec to
                // avoid a ~65 KiB stack allocation.
                let payload_len = self.len as usize;
                let mut crc_input = std::vec::Vec::with_capacity(3 + payload_len);
                crc_input.push(self.cmd);
                crc_input.push((self.len & 0xFF) as u8);
                crc_input.push(((self.len >> 8) & 0xFF) as u8);
                crc_input.extend_from_slice(&payload_buf[..payload_len]);
                let expected = crc8(&crc_input);

                self.state = ParseState::Sync0;

                if self.crc == expected {
                    let cmd = Cmd::from_byte(self.cmd)?;
                    Some((cmd, payload_len))
                } else {
                    // CRC mismatch — drop packet
                    None
                }
            }
        }
    }
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

// ─── Builder helpers ────────────────────────────────────────────────────────

/// Build an OK packet (no payload).
pub fn ok() -> Packet {
    Packet::new(Cmd::Ok)
}

/// Build an OK packet with payload.
pub fn ok_with(data: &[u8]) -> Packet {
    Packet::with_payload(Cmd::Ok, data)
}

/// Build an error packet.
///
/// Uses heap allocation (`Vec`) to avoid a ~65 KiB stack allocation
/// that would overflow the 32 KiB main task stack on ESP32.
pub fn err(code: u8, msg: &str) -> Packet {
    let msg_bytes = msg.as_bytes();
    let msg_len = msg_bytes.len().min(MAX_PAYLOAD - 3);
    let mut payload = Vec::with_capacity(3 + msg_len);
    payload.push(code);
    payload.extend_from_slice(&(msg_len as u16).to_le_bytes());
    payload.extend_from_slice(&msg_bytes[..msg_len]);
    Packet::with_payload(Cmd::Err, &payload)
}

/// Build a DATA packet.
pub fn data(payload: &[u8]) -> Packet {
    Packet::with_payload(Cmd::Data, payload)
}

/// Build a NACK packet.
pub fn nack(reason: u8) -> Packet {
    Packet::with_payload(Cmd::Nack, &[reason])
}
