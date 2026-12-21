/// FAT32 backend — wraps `embedded_sdmmc::VolumeManager` using the raw API.
///
/// The raw API (`RawVolume`, `RawDirectory`, `RawFile`) consists of plain
/// integer wrappers (Copy) with no embedded lifetimes, so they can be stored
/// in a struct alongside the VolumeManager that owns the actual state.
/// All raw handles must be explicitly closed; Drop impls handle that here.
///
/// Multi-component paths (e.g. "TEST/subdir/file.txt") are supported via
/// `resolve_parent()` which walks intermediate directories.

use common::{FsDirEntry, FsError, FsFile, FsInfo, FileSystem, Platform};
use embedded_sdmmc::{Mode, RawDirectory, RawFile, RawVolume, TimeSource, Timestamp, VolumeIdx, VolumeManager};
#[cfg(feature = "fat32_read")]
use embedded_sdmmc::BlockDevice as _;

use super::block::PlatformBlockDevice;

// Minimal no-op TimeSource — we don't care about file timestamps.
struct NoopTime;
impl TimeSource for NoopTime {
    fn get_timestamp(&self) -> Timestamp {
        Timestamp::from_fat(0, 0)
    }
}

type Mgr<'a> = VolumeManager<PlatformBlockDevice<'a>, NoopTime>;

// ─── Fat32Fs ─────────────────────────────────────────────────────────────────

pub struct Fat32Fs<'a> {
    mgr: Mgr<'a>,
    raw_vol: RawVolume,
    raw_root: RawDirectory,
}

impl<'a> Fat32Fs<'a> {
    pub fn mount(platform: &'a dyn Platform) -> Result<Self, FsError> {
        let dev = PlatformBlockDevice::new(platform);
        let mut mgr = VolumeManager::new(dev, NoopTime);

        let raw_vol = mgr
            .open_raw_volume(VolumeIdx(0))
            .map_err(|e| {
                log::error!("[fs/fat] open_raw_volume failed: {:?}", e);
                FsError::InvalidFilesystem
            })?;

        let raw_root = mgr
            .open_root_dir(raw_vol)
            .map_err(|e| {
                log::error!("[fs/fat] open_root_dir failed: {:?}", e);
                FsError::InvalidFilesystem
            })?;

        Ok(Self { mgr, raw_vol, raw_root })
    }

    /// Walk intermediate directories for a path like "A/B/C/file.txt".
    /// Returns (parent_directory_handle, leaf_name).
    /// The caller must close the returned handle if it's not `raw_root`.
    fn resolve_parent(&mut self, path: &str) -> Result<(RawDirectory, std::string::String), FsError> {
        let components: std::vec::Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        if components.is_empty() {
            return Ok((self.raw_root, String::new()));
        }

        let leaf = components.last().unwrap().to_string();
        let mut current = self.raw_root;

        // Open each intermediate directory (all components except the last)
        for i in 0..components.len() - 1 {
            let component = components[i];
            let dir = self.mgr.open_dir(current, component).map_err(|e| {
                log::error!("[fs/fat] open_dir({}) failed: {:?}", component, e);
                FsError::NotFound
            })?;
            // Close previous intermediate dir (but never close root)
            if current != self.raw_root {
                let _ = self.mgr.close_dir(current);
            }
            current = dir;
        }

        Ok((current, leaf))
    }

    /// Convert a filename string to the 11-byte FAT32 short filename format.
    /// "README.MD" → [b'R',b'E',b'A',b'D',b'M',b'E',b' ',b' ',b'M',b'D',b' ']
    fn name_to_sfn_bytes(name: &str) -> [u8; 11] {
        let mut sfn = [b' '; 11];
        let name_upper = name.to_uppercase();

        let (base, ext) = match name_upper.rfind('.') {
            Some(pos) => (&name_upper[..pos], &name_upper[pos + 1..]),
            None => (name_upper.as_ref(), ""),
        };

        let base_bytes = base.as_bytes();
        let base_len = base_bytes.len().min(8);
        sfn[..base_len].copy_from_slice(&base_bytes[..base_len]);

        let ext_bytes = ext.as_bytes();
        let ext_len = ext_bytes.len().min(3);
        sfn[8..8 + ext_len].copy_from_slice(&ext_bytes[..ext_len]);

        sfn
    }
}

impl<'a> Drop for Fat32Fs<'a> {
    fn drop(&mut self) {
        let _ = self.mgr.close_dir(self.raw_root);
        let _ = self.mgr.close_volume(self.raw_vol);
    }
}

impl<'a> FileSystem for Fat32Fs<'a> {
    fn open<'b>(&'b mut self, name: &str) -> Result<Box<dyn FsFile + 'b>, FsError> {
        let (parent, leaf) = self.resolve_parent(name)?;

        let raw_file = self
            .mgr
            .open_file_in_dir(parent, leaf.as_str(), Mode::ReadOnly)
            .map_err(|e| {
                log::error!("[fs/fat] open({}) failed: {:?}", name, e);
                FsError::NotFound
            })?;

        let size = self
            .mgr
            .file_length(raw_file)
            .map_err(|_| FsError::Io)? as u64;

        // Close intermediate dir if not root
        if parent != self.raw_root {
            let _ = self.mgr.close_dir(parent);
        }

        Ok(Box::new(Fat32File {
            mgr: &mut self.mgr,
            raw: raw_file,
            size,
        }))
    }

    fn exists(&mut self, name: &str) -> bool {
        let (parent, leaf) = match self.resolve_parent(name) {
            Ok(v) => v,
            Err(_) => return false,
        };
        let result = self.mgr.find_directory_entry(parent, leaf.as_str()).is_ok();
        if parent != self.raw_root {
            let _ = self.mgr.close_dir(parent);
        }
        result
    }

    fn write_file(&mut self, name: &str, data: &[u8]) -> Result<(), FsError> {
        let (parent, leaf) = self.resolve_parent(name)?;

        let raw_file = self
            .mgr
            .open_file_in_dir(parent, leaf.as_str(), Mode::ReadWriteCreateOrTruncate)
            .map_err(|e| {
                log::error!("[fs/fat] write_file({}) failed: {:?}", name, e);
                FsError::Io
            })?;

        let result = self.mgr.write(raw_file, data).map_err(|_| FsError::Io);
        let _ = self.mgr.close_file(raw_file);

        if parent != self.raw_root {
            let _ = self.mgr.close_dir(parent);
        }

        result.map(|_| ())
    }

    fn append_file(&mut self, name: &str, data: &[u8]) -> Result<(), FsError> {
        let (parent, leaf) = self.resolve_parent(name)?;

        let raw_file = self
            .mgr
            .open_file_in_dir(parent, leaf.as_str(), Mode::ReadWriteCreateOrAppend)
            .map_err(|e| {
                log::error!("[fs/fat] append_file({}) failed: {:?}", name, e);
                FsError::Io
            })?;

        let result = self.mgr.write(raw_file, data).map_err(|_| FsError::Io);
        let _ = self.mgr.close_file(raw_file);

        if parent != self.raw_root {
            let _ = self.mgr.close_dir(parent);
        }

        result.map(|_| ())
    }

    fn list_dir(&mut self, path: &str, cb: &mut dyn FnMut(&FsDirEntry)) -> Result<usize, FsError> {
        let (dir, _leaf) = if path.is_empty() || path == "/" {
            (self.raw_root, std::string::String::new())
        } else {
            self.resolve_parent(path)?
        };

        // If path had no slashes, resolve_parent returns root + the name as leaf.
        // We actually want to open the directory named by the path, not list root.
        let dir_to_list = if path.is_empty() || path == "/" {
            self.raw_root
        } else {
            // resolve_parent gave us the parent of the last component.
            // But we want to LIST the last component (which should be a directory).
            // So we need to open it.
            let components: std::vec::Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
            if components.is_empty() {
                self.raw_root
            } else {
                // Open the full path as a directory
                let mut current = self.raw_root;
                for (i, &component) in components.iter().enumerate() {
                    let dir = self.mgr.open_dir(current, component).map_err(|e| {
                        log::error!("[fs/fat] list_dir open_dir({}) failed: {:?}", component, e);
                        FsError::NotFound
                    })?;
                    if i > 0 || current != self.raw_root {
                        // Don't close root
                    }
                    if current != self.raw_root {
                        let _ = self.mgr.close_dir(current);
                    }
                    current = dir;
                }
                current
            }
        };

        let mut count = 0usize;
        self.mgr
            .iterate_dir(dir_to_list, |entry| {
                // Skip . and .. entries
                if entry.name == embedded_sdmmc::ShortFileName::this_dir()
                    || entry.name == embedded_sdmmc::ShortFileName::parent_dir()
                {
                    return;
                }
                let display_name = format!("{}", entry.name);
                let raw = display_name.as_bytes();
                let mut de = FsDirEntry {
                    name: [0u8; 256],
                    name_len: 0,
                    is_dir: entry.attributes.is_directory(),
                    size: entry.size as u64,
                };
                let len = raw.len().min(255);
                de.name[..len].copy_from_slice(&raw[..len]);
                de.name_len = len;
                cb(&de);
                count += 1;
            })
            .map_err(|_| FsError::Io)?;

        // Close if not root
        if dir_to_list != self.raw_root {
            let _ = self.mgr.close_dir(dir_to_list);
        }

        Ok(count)
    }

    fn remove_file(&mut self, name: &str) -> Result<(), FsError> {
        let (parent, leaf) = self.resolve_parent(name)?;

        let result = self.mgr
            .delete_file_in_dir(parent, leaf.as_str())
            .map_err(|e| {
                log::error!("[fs/fat] remove({}) failed: {:?}", name, e);
                FsError::Io
            });

        if parent != self.raw_root {
            let _ = self.mgr.close_dir(parent);
        }

        result
    }

    fn mkdir(&mut self, name: &str) -> Result<(), FsError> {
        let (parent, leaf) = self.resolve_parent(name)?;

        let result = self.mgr
            .make_dir_in_dir(parent, leaf.as_str())
            .map_err(|e| {
                log::error!("[fs/fat] mkdir({}) failed: {:?}", name, e);
                FsError::Io
            });

        if parent != self.raw_root {
            let _ = self.mgr.close_dir(parent);
        }

        result
    }

    fn rename(&mut self, old: &str, new: &str) -> Result<(), FsError> {
        // Try true rename via raw block device for same-directory moves
        let (old_parent, old_leaf) = self.resolve_parent(old)?;
        let (new_parent, new_leaf) = self.resolve_parent(new)?;

        if old_parent == new_parent {
            // Same directory — true rename via raw block manipulation
            let result = self.rename_in_dir(old_parent, &old_leaf, &new_leaf);

            if old_parent != self.raw_root {
                let _ = self.mgr.close_dir(old_parent);
            }
            if new_parent != self.raw_root && new_parent != old_parent {
                let _ = self.mgr.close_dir(new_parent);
            }

            match result {
                Ok(()) => return Ok(()),
                Err(e) => {
                    log::warn!("[fs/fat] true rename failed, falling back to copy+delete: {:?}", e);
                    // Fall through to copy+delete below
                }
            }
        }

        // Cross-directory or true-rename failed: copy + delete
        // First close any open dirs to free handles
        if old_parent != self.raw_root {
            let _ = self.mgr.close_dir(old_parent);
        }
        if new_parent != self.raw_root && new_parent != old_parent {
            let _ = self.mgr.close_dir(new_parent);
        }

        self.copy(old, new)?;
        self.remove_file(old)
    }

    fn copy(&mut self, src: &str, dst: &str) -> Result<(), FsError> {
        // Read source file into memory
        let data = {
            let (src_parent, src_leaf) = self.resolve_parent(src)?;
            let raw_file = self
                .mgr
                .open_file_in_dir(src_parent, src_leaf.as_str(), Mode::ReadOnly)
                .map_err(|e| {
                    log::error!("[fs/fat] copy open({}) failed: {:?}", src, e);
                    FsError::NotFound
                })?;
            let len = self.mgr.file_length(raw_file).map_err(|_| FsError::Io)?;
            let mut buf = std::vec::Vec::new();
            let mut tmp = [0u8; 8192];
            let mut remaining = len;
            while remaining > 0 {
                let n = self.mgr.read(raw_file, &mut tmp).map_err(|_| FsError::Io)?;
                if n == 0 { break; }
                buf.extend_from_slice(&tmp[..n]);
                remaining = remaining.saturating_sub(n as u32);
            }
            let _ = self.mgr.close_file(raw_file);
            if src_parent != self.raw_root {
                let _ = self.mgr.close_dir(src_parent);
            }
            buf
        };
        // Write destination file
        self.write_file(dst, &data)
    }

    fn copy_recursive(&mut self, src: &str, dst: &str) -> Result<(), FsError> {
        // Try opening src as a directory
        let (src_dir, src_leaf) = self.resolve_parent(src)?;
        let result = self.mgr.open_dir(src_dir, src_leaf.as_str());
        match result {
            Ok(child_dir) => {
                // Close the parent if not root
                if src_dir != self.raw_root {
                    let _ = self.mgr.close_dir(src_dir);
                }
                // Close the child dir — we just wanted to check it exists
                let _ = self.mgr.close_dir(child_dir);

                // It's a directory — create dst dir, then recurse
                self.mkdir(dst)?;

                // Collect entries to avoid borrow issues
                let mut entries: std::vec::Vec<(std::vec::Vec<u8>, bool)> = std::vec::Vec::new();
                self.list_dir(src, &mut |de| {
                    entries.push((de.name[..de.name_len].to_vec(), de.is_dir));
                })?;
                for (name_bytes, is_dir) in &entries {
                    let name = core::str::from_utf8(name_bytes).unwrap_or("");
                    let child_src = if src.is_empty() || src == "/" {
                        format!("/{}", name)
                    } else {
                        format!("{}/{}", src, name)
                    };
                    let child_dst = format!("{}/{}", dst, name);
                    if *is_dir {
                        self.copy_recursive(&child_src, &child_dst)?;
                    } else {
                        self.copy(&child_src, &child_dst)?;
                    }
                }
                Ok(())
            }
            Err(_) => {
                // Close parent if not root
                if src_dir != self.raw_root {
                    let _ = self.mgr.close_dir(src_dir);
                }
                // It's a file — just copy
                self.copy(src, dst)
            }
        }
    }

    fn fs_info(&mut self) -> Option<FsInfo> {
        // Locate the FAT boot sector. Cards are usually MBR-partitioned, so
        // LBA 0 is the MBR and the BPB lives at the partition start; a
        // superfloppy card has the BPB at LBA 0 directly. The previous
        // version always read LBA 0/1 and used wrong BPB offsets
        // (reserved_sectors from bytes 22..24, total_sectors from 22..26,
        // fat_size from 36..40), which computed total_bytes = 0.
        let mut sector0 = [embedded_sdmmc::Block::new()];
        self.mgr.device().read(&mut sector0, embedded_sdmmc::BlockIdx(0), "fs_info read sector 0").ok()?;
        let s0 = &sector0[0].contents;
        let is_mbr = s0[510] == 0x55 && s0[511] == 0xAA
            && !(s0[82] == b'F' && s0[83] == b'A' && s0[84] == b'T');
        let part_lba: u32 = if is_mbr {
            // First partition entry at 446: type at +4, LBA start at +8.
            let mut lba = 0u32;
            for i in 0..4 {
                let e = 446 + i * 16;
                if s0[e + 4] != 0 {
                    lba = u32::from_le_bytes([s0[e + 8], s0[e + 9], s0[e + 10], s0[e + 11]]);
                    break;
                }
            }
            lba
        } else {
            0
        };

        // BPB (FAT32): bytes/sector 11..13, sectors/cluster 13,
        // reserved sectors 14..16, num FATs 16, total sectors 16-bit
        // 19..21, FAT size 16-bit 22..24, total sectors 32-bit 32..36,
        // FAT size 32-bit 36..40.
        let mut bpb_block = [embedded_sdmmc::Block::new()];
        self.mgr.device().read(&mut bpb_block, embedded_sdmmc::BlockIdx(part_lba), "fs_info read BPB").ok()?;
        let bpb = &bpb_block[0].contents;
        let bytes_per_sector = u16::from_le_bytes([bpb[11], bpb[12]]) as u32;
        let sectors_per_cluster = bpb[13] as u32;
        if bytes_per_sector == 0 || sectors_per_cluster == 0 {
            return None;
        }
        let reserved_sectors = u16::from_le_bytes([bpb[14], bpb[15]]) as u32;
        let num_fats = bpb[16] as u32;
        let total16 = u16::from_le_bytes([bpb[19], bpb[20]]) as u32;
        let fat16 = u16::from_le_bytes([bpb[22], bpb[23]]) as u32;
        let total32 = u32::from_le_bytes([bpb[32], bpb[33], bpb[34], bpb[35]]);
        let fat32 = u32::from_le_bytes([bpb[36], bpb[37], bpb[38], bpb[39]]);
        let total_sectors = if total32 != 0 { total32 } else { total16 };
        let fat_size = if fat32 != 0 { fat32 } else { fat16 };

        let data_sectors = total_sectors
            .saturating_sub(reserved_sectors)
            .saturating_sub(num_fats.saturating_mul(fat_size));
        let total_clusters = data_sectors / sectors_per_cluster;
        let bytes_per_cluster = sectors_per_cluster * bytes_per_sector;
        let total_bytes = (total_clusters as u64) * (bytes_per_cluster as u64);

        // FSInfo sector is BPB sector + 1 on FAT32; bytes 488..492 hold
        // the free cluster count (0xFFFFFFFF = unknown).
        let mut fsinfo = [embedded_sdmmc::Block::new()];
        let free_bytes = match self.mgr.device().read(
            &mut fsinfo,
            embedded_sdmmc::BlockIdx(part_lba + 1),
            "fs_info read FSInfo sector",
        ) {
            Ok(()) => {
                let free_clusters = u32::from_le_bytes([
                    fsinfo[0].contents[488],
                    fsinfo[0].contents[489],
                    fsinfo[0].contents[490],
                    fsinfo[0].contents[491],
                ]);
                if free_clusters == 0xFFFF_FFFF {
                    0
                } else {
                    (free_clusters as u64) * (bytes_per_cluster as u64)
                }
            }
            Err(_) => 0,
        };

        Some(FsInfo {
            fs_type: "FAT32",
            total_bytes,
            free_bytes,
        })
    }
}

// ─── True FAT32 rename via raw block device ─────────────────────────────────

impl<'a> Fat32Fs<'a> {
    /// Rename a file within the same directory by modifying the directory entry
    /// on disk. This is instant — no data is copied.
    fn rename_in_dir(&mut self, dir: RawDirectory, old_leaf: &str, new_leaf: &str) -> Result<(), FsError> {
        // Find the old entry
        let old_entry = self.mgr.find_directory_entry(dir, old_leaf)
            .map_err(|e| {
                log::error!("[fs/fat] rename find old({}) failed: {:?}", old_leaf, e);
                FsError::NotFound
            })?;

        // Check new name doesn't already exist
        if self.mgr.find_directory_entry(dir, new_leaf).is_ok() {
            return Err(FsError::Io);
        }

        // Get the on-disk location
        let entry_block = old_entry.entry_block;
        let entry_offset = old_entry.entry_offset as usize;

        // Read the block containing the directory entry
        let mut blocks = [embedded_sdmmc::Block::new()];
        self.mgr.device().read(&mut blocks, entry_block, "rename read entry")
            .map_err(|_| FsError::Io)?;
        let block = &mut blocks[0];

        // Convert new name to 8.3 short filename bytes
        let new_sfn = Self::name_to_sfn_bytes(new_leaf);

        // Replace the 11-byte SFN at offset 0 within the 32-byte entry
        let entry_start = entry_offset;
        block.contents[entry_start..entry_start + 11].copy_from_slice(&new_sfn);

        // Write the block back
        self.mgr.device().write(&blocks, entry_block)
            .map_err(|_| FsError::Io)?;

        Ok(())
    }
}

// ─── Fat32File ────────────────────────────────────────────────────────────────

struct Fat32File<'mgr, 'dev: 'mgr> {
    mgr: &'mgr mut Mgr<'dev>,
    raw: RawFile,
    size: u64,
}

impl<'mgr, 'dev: 'mgr> Drop for Fat32File<'mgr, 'dev> {
    fn drop(&mut self) {
        let _ = self.mgr.close_file(self.raw);
    }
}

impl<'mgr, 'dev: 'mgr> FsFile for Fat32File<'mgr, 'dev> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, FsError> {
        if self.mgr.file_eof(self.raw).map_err(|_| FsError::Io)? {
            return Ok(0);
        }
        self.mgr.read(self.raw, buf).map_err(|_| FsError::Io)
    }

    fn seek(&mut self, offset: u64) -> Result<(), FsError> {
        let off32 = u32::try_from(offset).map_err(|_| FsError::EndOfFile)?;
        self.mgr
            .file_seek_from_start(self.raw, off32)
            .map_err(|_| FsError::EndOfFile)
    }

    fn size(&self) -> u64 {
        self.size
    }
}
