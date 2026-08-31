use crc::{Crc, CRC_32_ISO_HDLC, CRC_8_MAXIM_DOW};

const CRC32: Crc<u32> = Crc::<u32>::new(&CRC_32_ISO_HDLC);
const CRC8: Crc<u8> = Crc::<u8>::new(&CRC_8_MAXIM_DOW);

pub fn crc32(data: &[u8]) -> u32 {
    CRC32.checksum(data)
}

/// CRC-8/MAXIM-DOW (polynomial 0x31, reflect in/out).
/// Used for Flashpoint UART protocol packet integrity.
pub fn crc8(data: &[u8]) -> u8 {
    CRC8.checksum(data)
}
