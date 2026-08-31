/// Shared protocol constants for Flashpoint UART communication.
///
/// Used by both the device firmware and the host CLI (`flashpoint`).
/// All multi-byte fields are little-endian.

// ─── Framing ────────────────────────────────────────────────────────────────

/// Sync bytes that mark the start of every packet.
pub const SYNC: [u8; 2] = [0xAA, 0x55];

/// Maximum payload size in bytes (64 KiB - 1).
pub const MAX_PAYLOAD: usize = 65535;

/// Maximum total packet size: sync(2) + cmd(1) + len(2) + payload(MAX) + crc(1).
pub const MAX_PACKET: usize = 2 + 1 + 2 + MAX_PAYLOAD + 1;

// ─── Command types ──────────────────────────────────────────────────────────

/// Command type byte.  Host→device commands are 0x00–0x7F.
/// Device→host responses use the same cmd byte; unsolicited device messages
/// use 0x80+.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Cmd {
    // ── System (0x00–0x0F) ──
    /// Request device version + protocol version + board name.
    Version = 0x01,
    /// Reboot the device. Payload: `{ flag: u8 }` (0=normal, 1=recovery).
    Reboot = 0x02,
    /// Keepalive ping. No payload. Device responds OK.
    Ping = 0x03,
    /// Request baud rate change. Payload: `{ baud: u32 }`. Device switches
    /// after sending OK + 100ms delay.
    SetBaud = 0x04,

    // ── Filesystem (0x10–0x1F) ──
    /// List directory entries. Payload: `{ path_len: u16, path: [u8] }`.
    FsList = 0x10,
    /// Get file/dir metadata. Payload: `{ path_len: u16, path: [u8] }`.
    FsStat = 0x11,
    /// Read file data. Payload: `{ path_len: u16, path: [u8], offset: u64, len: u32 }`.
    FsRead = 0x12,
    /// Begin file write. Payload: `{ path_len: u16, path: [u8], size: u64, crc: u32 }`.
    /// Device opens file and responds OK, ready for FS_WRITE_CHUNK packets.
    FsWrite = 0x13,
    /// File data chunk. Payload: `{ seq: u32, data: [u8] }`.
    FsWriteChunk = 0x14,
    /// End of file transfer. Payload: `{ total_crc: u32 }`.
    /// Device verifies CRC, flushes, responds OK.
    FsWriteDone = 0x15,
    /// Create directory (recursive). Payload: `{ path_len: u16, path: [u8] }`.
    FsMkdir = 0x16,
    /// Remove file or empty directory. Payload: `{ path_len: u16, path: [u8] }`.
    FsRemove = 0x17,
    /// Rename or move a file/directory. Payload: `{ old_len: u16, old: [u8], new: [u8] }`.
    FsRename = 0x18,
    /// Copy a file or directory recursively. Payload: `{ src_len: u16, src: [u8], dst: [u8] }`.
    FsCopy = 0x19,
    /// Execute a Lua file from SD card. Payload: `{ path_len: u16, path: [u8] }`.
    /// Device reads file, compiles, executes, returns output or error.
    FsLuaExec = 0x1A,

    // ── Display (0x20–0x2F) ──
    /// Clear display to black.
    DispClear = 0x20,
    /// Render text. Payload: `{ x: u16, y: u16, fg: u16, bg: u16, text_len: u16, text: [u8] }`.
    DispText = 0x21,
    /// Query display size. No payload. Response: `{ w: u16, h: u16 }`.
    DispSize = 0x22,
    /// Render status line at bottom of display. Payload: `{ text_len: u16, text: [u8] }`.
    DispStatus = 0x23,

    // ── Lua (0x30–0x3F) ──
    /// Check if Lua runtime is alive. No payload. Device responds OK or ERR.
    LuaPing = 0x30,
    /// Execute Lua code. Payload: `{ code_len: u32, code: [u8] }`.
    /// Response: DATA with result string, or ERR with error message.
    LuaEval = 0x31,
    /// Reset Lua state (destroy + recreate). No payload. Device responds OK.
    LuaReset = 0x32,
    /// Non-blocking event poll. No payload.
    /// Response: DATA with event name string, or empty DATA (no event).
    LuaEvent = 0x33,

    // ── Response types (device → host) ──
    /// Success. Optional payload.
    Ok = 0x80,
    /// Error. Payload: `{ code: u8, msg_len: u16, msg: [u8] }`.
    Err = 0x81,
    /// Data response. Payload: raw data (meaning depends on request).
    Data = 0x82,
    /// Protocol-level rejection (e.g., unknown command, malformed packet).
    Nack = 0x83,
}

impl Cmd {
    /// Convert from raw byte. Returns None for unknown commands.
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
            0x18 => Some(Cmd::FsRename),
            0x19 => Some(Cmd::FsCopy),
            0x1A => Some(Cmd::FsLuaExec),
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

    /// Whether this command originates from the host (vs device responses).
    pub fn is_host_cmd(self) -> bool {
        (self as u8) < 0x80
    }
}

// ─── Error codes ────────────────────────────────────────────────────────────

/// Error codes returned in `Cmd::Err` payloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ErrCode {
    /// Generic / unknown error.
    Generic = 0x00,
    /// Command not recognised.
    UnknownCmd = 0x01,
    /// Malformed packet (bad CRC, truncated, etc.).
    BadPacket = 0x02,
    /// File or directory not found.
    NotFound = 0x10,
    /// Filesystem I/O error.
    FsIo = 0x11,
    /// Filesystem read-only (write attempted on read-only mount).
    ReadOnly = 0x12,
    /// File too large to transfer.
    TooLarge = 0x13,
    /// Lua runtime not available.
    LuaUnavailable = 0x20,
    /// Lua execution error (syntax or runtime).
    LuaError = 0x21,
}

// ─── Transfer constants ─────────────────────────────────────────────────────

/// Default chunk size for file transfers (4096 bytes).
pub const DEFAULT_CHUNK_SIZE: usize = 4096;

/// Minimum chunk size after adaptive downgrade (256 bytes).
pub const MIN_CHUNK_SIZE: usize = 256;

/// Maximum chunk size (4096 bytes — matches SD sector alignment).
pub const MAX_CHUNK_SIZE: usize = 4096;

/// Number of consecutive successful transfers before attempting to increase
/// chunk size.
pub const STABLE_THRESHOLD: u32 = 10;

// ─── Protocol version ──────────────────────────────────────────────────────

/// Protocol version. Bumped on wire-format changes.
pub const PROTOCOL_VERSION: u32 = 1;
