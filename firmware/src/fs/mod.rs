/// Filesystem abstraction for the firmware.
///
/// `mount()` reads the first sector of the SD card and dispatches to the
/// correct backend:
///   - exFAT  → `exfat.rs`  (exfat-slim, for large SDXC cards)
///   - FAT32  → `fat.rs`    (embedded-sdmmc, for smaller SD/SDHC cards)
///
/// Feature flags control read/write access per backend:
///   - `fat32_read` / `fat32_write` — FAT32 read/write via embedded-sdmmc
///   - `exfat_read` / `exfat_write` — exFAT read/write via exfat-slim
///
/// Detection strategy:
///   1. Read sector 0.  If bytes 3..11 == "EXFAT   " the card is whole-disk
///      exFAT (no MBR).  Mount exFAT.
///   2. Otherwise assume sector 0 is an MBR.  Parse partition entry 0 to get
///      the LBA start of the first partition and its type byte:
///        0x07 → exFAT (Windows SDXC default) → mount exFAT at partition LBA
///        0x0B / 0x0C → FAT32 → mount FAT32
///      If parsing fails or the type is unrecognised, fall back to FAT32 on
///      the assumption the card has no partition table ("superfloppy" format).
///
/// Callers only ever see `Box<dyn common::FileSystem>`.

#[cfg(feature = "fat32_read")]
pub mod fat;

#[cfg(feature = "exfat_read")]
pub mod exfat;

pub(crate) mod block;

pub use common::FsError;
use common::{FileSystem, MAX_ROM_SIZE, Platform};

// MBR partition type bytes
const PART_EXFAT: u8 = 0x07;
const PART_FAT32_CHS: u8 = 0x0B;
const PART_FAT32_LBA: u8 = 0x0C;

/// exFAT OEM name lives at boot-sector offset 3 and reads "EXFAT   " (8 chars,
/// padded with spaces). Used both for whole-disk detection and the pre-check.
const EXFAT_OEM: &[u8; 8] = b"EXFAT   ";

/// Mount the SD card's first partition as either exFAT or FAT32.
pub fn mount<'a>(platform: &'a dyn Platform) -> Result<Box<dyn FileSystem + 'a>, FsError> {
    let mut sector = [0u8; 512];
    platform
        .sd_read_sectors(0, &mut sector)
        .map_err(|_| FsError::Io)?;

    // Whole-disk exFAT: OEM name at offset 3 is "EXFAT   ".
    if &sector[3..11] == EXFAT_OEM {
        log::info!("[fs] detected whole-disk exFAT");
        return mount_exfat(platform);
    }

    // Try MBR partition table.  The MBR signature 0xAA55 lives at offset 510.
    // Partition entry 0 starts at offset 446; its type byte is at offset 448
    // (entry relative: 2), LBA start at offset 454 (entry relative: 8).
    let mbr_sig = u16::from_le_bytes([sector[510], sector[511]]);
    if mbr_sig == 0xAA55 {
        let entry = &sector[446..462]; // 16-byte partition entry 0
        let part_type = entry[4];
        let lba_start = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]);
        log::info!("[fs] MBR found — partition type 0x{:02X}, LBA start {}", part_type, lba_start);

        match part_type {
            PART_EXFAT => {
                log::info!("[fs] partition type 0x07 → exFAT (LBA offset {})", lba_start);
                return mount_exfat_at(platform, lba_start);
            }
            PART_FAT32_CHS | PART_FAT32_LBA => {
                log::info!("[fs] partition type 0x{:02X} → FAT32", part_type);
                return mount_fat(platform);
            }
            _ => {
                log::warn!("[fs] unknown partition type 0x{:02X}, trying FAT32", part_type);
            }
        }
    } else {
        log::info!("[fs] no MBR signature (0x{:04X}), trying FAT32 as whole-disk", mbr_sig);
    }

    mount_fat(platform)
}

/// Validate that an exFAT boot sector exists at `lba_offset` before handing the
/// volume to `exfat-slim`.
///
/// `exfat-slim::mount()` dereferences fields from the boot sector and will
/// HardFault (not return `Err`) on data it doesn't expect — and a HardFault in
/// the boot path becomes an unrecoverable boot loop. Reading one sector and
/// checking the OEM name + boot signature is cheap insurance: if the volume
/// isn't actually exFAT we return `InvalidFilesystem` and let the caller fall
/// back to recovery instead of crashing.
fn exfat_boot_sector_valid(platform: &dyn Platform, lba_offset: u32) -> bool {
    let mut sector = [0u8; 512];
    if platform.sd_read_sectors(lba_offset, &mut sector).is_err() {
        log::warn!("[fs] exFAT pre-check: sector read at LBA {} failed", lba_offset);
        return false;
    }
    let oem_ok = &sector[3..11] == EXFAT_OEM;
    let sig_ok = sector[510] == 0x55 && sector[511] == 0xAA;
    if oem_ok && sig_ok {
        true
    } else {
        log::warn!(
            "[fs] exFAT pre-check failed at LBA {} (oem={}, sig=0x{:02X}{:02X})",
            lba_offset,
            oem_ok,
            sector[511],
            sector[510]
        );
        false
    }
}

#[cfg(feature = "exfat_read")]
fn mount_exfat<'a>(platform: &'a dyn Platform) -> Result<Box<dyn FileSystem + 'a>, FsError> {
    if !exfat_boot_sector_valid(platform, 0) {
        return Err(FsError::InvalidFilesystem);
    }
    exfat::ExFatFs::mount(platform, 0).map(|fs| Box::new(fs) as Box<dyn FileSystem>)
}

#[cfg(feature = "exfat_read")]
fn mount_exfat_at<'a>(platform: &'a dyn Platform, lba_offset: u32) -> Result<Box<dyn FileSystem + 'a>, FsError> {
    if !exfat_boot_sector_valid(platform, lba_offset) {
        return Err(FsError::InvalidFilesystem);
    }
    exfat::ExFatFs::mount(platform, lba_offset).map(|fs| Box::new(fs) as Box<dyn FileSystem>)
}

#[cfg(not(feature = "exfat_read"))]
fn mount_exfat<'a>(_platform: &'a dyn Platform) -> Result<Box<dyn FileSystem + 'a>, FsError> {
    Err(FsError::Unsupported)
}

#[cfg(not(feature = "exfat_read"))]
fn mount_exfat_at<'a>(_platform: &'a dyn Platform, _lba_offset: u32) -> Result<Box<dyn FileSystem + 'a>, FsError> {
    Err(FsError::Unsupported)
}

#[cfg(feature = "fat32_read")]
fn mount_fat<'a>(platform: &'a dyn Platform) -> Result<Box<dyn FileSystem + 'a>, FsError> {
    let fs = fat::Fat32Fs::mount(platform)?;
    Ok(Box::new(fs))
}

#[cfg(not(feature = "fat32_read"))]
fn mount_fat<'a>(_platform: &'a dyn Platform) -> Result<Box<dyn FileSystem + 'a>, FsError> {
    Err(FsError::Unsupported)
}

/// Read an entire file from the mounted filesystem into a `Vec<u8>`.
///
/// Used by the boot path to load `flashpoint.rom` from the SD card root. Returns
/// `Err(FsError::NotFound)` if the file does not exist, or `Err(FsError::Io)` on a
/// read error. The buffer is truncated to the actual bytes read (handles short
/// reads / trailing zeros gracefully).
pub fn read_file_to_vec(fs: &mut dyn FileSystem, name: &str) -> Result<Vec<u8>, FsError> {
    let mut file = fs.open(name)?;
    let size = file.size() as usize;
    // Guard against a corrupt on-card size triggering an unbounded allocation.
    if size > MAX_ROM_SIZE {
        log::error!(
            "[fs] {} reports {} bytes (> MAX_ROM_SIZE {}), refusing to buffer",
            name,
            size,
            MAX_ROM_SIZE
        );
        return Err(FsError::TooLarge);
    }
    let mut buf: Vec<u8> = vec![0u8; size.max(1)];
    let mut pos = 0;
    while pos < size {
        let n = file.read(&mut buf[pos..])?;
        if n == 0 {
            break; // EOF
        }
        pos += n;
    }
    buf.truncate(pos);
    Ok(buf)
}
