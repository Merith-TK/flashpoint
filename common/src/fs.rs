/// Filesystem abstraction — the only FS types visible to callers.
///
/// Backends (FAT32 via embedded-sdmmc, exFAT via exfat-slim) live in
/// `firmware/src/fs/` and are never imported above that layer.
/// Everything here is `no_std`-safe.

#[cfg(not(feature = "std"))]
use alloc::boxed::Box;

// ─── Error ───────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsError {
    /// File or directory not found.
    NotFound,
    /// Low-level block I/O error.
    Io,
    /// Volume boot record not recognised as FAT32 or exFAT.
    InvalidFilesystem,
    /// Read/seek attempted past end of file.
    EndOfFile,
    /// Filesystem operation not supported on this volume type.
    Unsupported,
    /// File is larger than the loader is willing to buffer into memory
    /// (see `MAX_ROM_SIZE`). Prevents an unbounded allocation / OOM on a
    /// corrupt on-card file size.
    TooLarge,
}

// ─── DirEntry ────────────────────────────────────────────────────────────────

/// A directory entry returned by `list_dir()`.
pub struct FsDirEntry {
    /// File or directory name (just the basename, no path prefix).
    pub name: [u8; 256],
    /// Number of bytes used in `name`.
    pub name_len: usize,
    /// Whether this entry is a directory.
    pub is_dir: bool,
    /// File size in bytes (meaningless for directories).
    pub size: u64,
}

impl FsDirEntry {
    pub fn name_str(&self) -> &str {
        core::str::from_utf8(&self.name[..self.name_len]).unwrap_or("")
    }
}

// ─── File ────────────────────────────────────────────────────────────────────

/// An open, readable (and optionally seekable) file.
///
/// Backends return a concrete type that implements this trait wrapped in a
/// `Box<dyn FsFile>`.  Callers see nothing else.
pub trait FsFile {
    /// Read bytes into `buf`, returning how many were filled.
    /// Returns `Ok(0)` at end-of-file; returns `Err(FsError::EndOfFile)` only
    /// if called again after `Ok(0)`.
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, FsError>;

    /// Read exactly `buf.len()` bytes, returning `Err(EndOfFile)` if the file
    /// is shorter.
    fn read_exact(&mut self, buf: &mut [u8]) -> Result<(), FsError> {
        let mut pos = 0;
        while pos < buf.len() {
            let n = self.read(&mut buf[pos..])?;
            if n == 0 {
                return Err(FsError::EndOfFile);
            }
            pos += n;
        }
        Ok(())
    }

    /// Seek to an absolute byte offset from the start of the file.
    fn seek(&mut self, offset: u64) -> Result<(), FsError>;

    /// Total size of the file in bytes.
    fn size(&self) -> u64;

    /// Write bytes to the file at the current position.
    /// Default returns `Err(FsError::Unsupported)`.
    fn write(&mut self, _buf: &[u8]) -> Result<usize, FsError> {
        Err(FsError::Unsupported)
    }
}

// ─── Filesystem ──────────────────────────────────────────────────────────────

/// A mounted, read-capable filesystem volume backed by raw SD sectors.
pub trait FileSystem {
    /// Open a file by name in the root directory.
    fn open<'a>(&'a mut self, name: &str) -> Result<Box<dyn FsFile + 'a>, FsError>;

    /// Check whether a file exists in the root directory without opening it.
    fn exists(&mut self, name: &str) -> bool;

    /// List directory entries at the given path.
    /// Empty path or "/" means root directory.
    /// Calls `cb` for each entry.  Returns the number of entries.
    fn list_dir(&mut self, _path: &str, _cb: &mut dyn FnMut(&FsDirEntry)) -> Result<usize, FsError> {
        Err(FsError::Unsupported)
    }

    /// Write (create or overwrite) a file in the root directory with `data`.
    ///
    /// Default implementation returns `Err(FsError::Unsupported)`.  Backends
    /// that support writes must override this.
    fn write_file(&mut self, _name: &str, _data: &[u8]) -> Result<(), FsError> {
        Err(FsError::Unsupported)
    }

    /// Append `data` to an existing file, or create it if it doesn't exist.
    ///
    /// Default implementation returns `Err(FsError::Unsupported)`.  Backends
    /// that support writes should override this with an efficient append
    /// (e.g. FAT32 `ReadWriteCreateOrAppend` mode).
    fn append_file(&mut self, _name: &str, _data: &[u8]) -> Result<(), FsError> {
        Err(FsError::Unsupported)
    }

    /// Remove a file by name.
    fn remove_file(&mut self, _name: &str) -> Result<(), FsError> {
        Err(FsError::Unsupported)
    }

    /// Create a directory.
    fn mkdir(&mut self, _name: &str) -> Result<(), FsError> {
        Err(FsError::Unsupported)
    }

    /// Rename or move a file/directory from `old` to `new`.
    /// Both paths must be on the same volume (no cross-volume move).
    fn rename(&mut self, _old: &str, _new: &str) -> Result<(), FsError> {
        Err(FsError::Unsupported)
    }

    /// Copy a single file from `src` to `dst`.
    fn copy(&mut self, _src: &str, _dst: &str) -> Result<(), FsError> {
        Err(FsError::Unsupported)
    }

    /// Recursively copy a file or directory tree from `src` to `dst`.
    fn copy_recursive(&mut self, _src: &str, _dst: &str) -> Result<(), FsError> {
        Err(FsError::Unsupported)
    }

    /// Return filesystem metadata (type name, total size, free bytes).
    /// Default returns `None`; backends override with real data.
    fn fs_info(&mut self) -> Option<FsInfo> {
        None
    }
}

/// Filesystem metadata returned by `FileSystem::fs_info()`.
pub struct FsInfo {
    /// Human-readable filesystem type (e.g. "FAT32", "exFAT").
    pub fs_type: &'static str,
    /// Total volume size in bytes.
    pub total_bytes: u64,
    /// Free space in bytes (0 if unknown).
    pub free_bytes: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::MAX_ROM_SIZE;

    #[test]
    fn max_rom_size_is_reasonable() {
        // 8 MiB cap — large enough for any realistic ROM on this class of
        // device, small enough to never exhaust the heap via a single alloc.
        assert_eq!(MAX_ROM_SIZE, 8 * 1024 * 1024);
    }

    #[test]
    fn fs_error_has_too_large_variant() {
        // The loader must be able to signal an over-large file without
        // attempting an unbounded allocation.
        let e = FsError::TooLarge;
        assert_eq!(e, FsError::TooLarge);
        // Distinct from the other "not found / bad volume" variants so callers
        // can match on it specifically.
        assert_ne!(e, FsError::NotFound);
        assert_ne!(e, FsError::InvalidFilesystem);
    }
}
