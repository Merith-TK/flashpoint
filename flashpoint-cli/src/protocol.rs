/// Host-side protocol client for Flashpoint UART communication.

use crc::{Crc, CRC_8_MAXIM_DOW};

pub const SYNC: [u8; 2] = [0xAA, 0x55];
pub const MAX_PAYLOAD: usize = 65535;
pub const MAX_PACKET: usize = 2 + 1 + 2 + MAX_PAYLOAD + 1;
pub const DEFAULT_CHUNK_SIZE: usize = 4096;
pub const PROTOCOL_VERSION: u32 = 1;

const CRC8: Crc<u8> = Crc::<u8>::new(&CRC_8_MAXIM_DOW);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Cmd {
    Version = 0x01,
    Reboot = 0x02,
    Ping = 0x03,
    SetBaud = 0x04,
    FsList = 0x10,
    FsStat = 0x11,
    FsRead = 0x12,
    FsWrite = 0x13,
    FsWriteChunk = 0x14,
    FsWriteDone = 0x15,
    FsMkdir = 0x16,
    FsRemove = 0x17,
    DispClear = 0x20,
    DispText = 0x21,
    DispSize = 0x22,
    DispStatus = 0x23,
    LuaPing = 0x30,
    LuaEval = 0x31,
    LuaReset = 0x32,
    LuaEvent = 0x33,
    Ok = 0x80,
    Err = 0x81,
    Data = 0x82,
    Nack = 0x83,
}

impl Cmd {
    pub fn from_byte(b: u8) -> Option<Self> {
        match b {
            0x01 => Some(Cmd::Version),
            0x02 => Some(Cmd::Reboot),
            0x03 => Some(Cmd::Ping),
            0x04 => Some(Cmd::SetBaud),
            0x10 => Some(Cmd::FsList),
            0x11 => Some(Cmd::FsStat),
            0x12 => Some(Cmd::FsRead),
            0x13 => Some(Cmd::FsWrite),
            0x14 => Some(Cmd::FsWriteChunk),
            0x15 => Some(Cmd::FsWriteDone),
            0x16 => Some(Cmd::FsMkdir),
            0x17 => Some(Cmd::FsRemove),
            0x20 => Some(Cmd::DispClear),
            0x21 => Some(Cmd::DispText),
            0x22 => Some(Cmd::DispSize),
            0x23 => Some(Cmd::DispStatus),
            0x30 => Some(Cmd::LuaPing),
            0x31 => Some(Cmd::LuaEval),
            0x32 => Some(Cmd::LuaReset),
            0x33 => Some(Cmd::LuaEvent),
            0x80 => Some(Cmd::Ok),
            0x81 => Some(Cmd::Err),
            0x82 => Some(Cmd::Data),
            0x83 => Some(Cmd::Nack),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Packet {
    pub cmd: Cmd,
    pub payload: Vec<u8>,
}

impl Packet {
    pub fn new(cmd: Cmd) -> Self {
        Self { cmd, payload: Vec::new() }
    }

    pub fn with_payload(cmd: Cmd, data: &[u8]) -> Self {
        Self { cmd, payload: data.to_vec() }
    }

    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    /// Encode this packet into a byte buffer.
    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(self.encoded_len());
        buf.extend_from_slice(&SYNC);
        buf.push(self.cmd as u8);
        let len = self.payload.len() as u16;
        buf.push((len & 0xFF) as u8);
        buf.push(((len >> 8) & 0xFF) as u8);
        buf.extend_from_slice(&self.payload);
        let crc_data = &buf[2..];
        buf.push(CRC8.checksum(crc_data));
        buf
    }

    pub fn encoded_len(&self) -> usize {
        2 + 1 + 2 + self.payload.len() + 1
    }
}

/// Build an OK packet.
pub fn ok() -> Packet {
    Packet::new(Cmd::Ok)
}

/// Build an error packet.
pub fn err(code: u8, msg: &str) -> Packet {
    let mut payload = Vec::new();
    payload.push(code);
    let msg_bytes = msg.as_bytes();
    payload.extend_from_slice(&(msg_bytes.len() as u16).to_le_bytes());
    payload.extend_from_slice(msg_bytes);
    Packet::with_payload(Cmd::Err, &payload)
}

/// Build a DATA packet.
pub fn data(payload: &[u8]) -> Packet {
    Packet::with_payload(Cmd::Data, payload)
}
