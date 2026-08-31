/// exFAT backend — wraps `exfat_slim::blocking::file_system::FileSystem`.
///
/// Design note: exfat-slim's `File::read` / `File::seek` both require
/// `&mut FileSystem<D>` as a parameter, so `ExFatFile` owns the filesystem
/// via an `Option` taken from `ExFatFs` at open time.  Only one file may be
/// open at a time, which is fine for our ROM-loading use-case.

extern crate alloc;
use alloc::string::String;

use common::{FsDirEntry, FsError, FsFile, FileSystem as FpFileSystem, Platform};
use exfat_slim::blocking::{
    file::OpenOptions,
    file_system::FileSystem as ExFileSystem,
};

use super::block::PlatformBlockDevice;

type ExFs<'a> = ExFileSystem<PlatformBlockDevice<'a>>;

// ─── ExFatFs ─────────────────────────────────────────────────────────────────

pub struct ExFatFs<'a> {
    // Held as Option so we can move it into ExFatFile when opening.
    inner: Option<ExFs<'a>>,
}

impl<'a> ExFatFs<'a> {
    pub fn mount(platform: &'a dyn Platform, lba_offset: u32) -> Result<Self, FsError> {
        log::info!("[fs/exfat] mounting at LBA offset {}", lba_offset);
        let dev = PlatformBlockDevice::with_offset(platform, lba_offset);
        let mut fs = ExFs::new(dev);
        log::info!("[fs/exfat] calling exfat_slim mount...");
        fs.mount().map_err(|e| {
            log::error!("[fs/exfat] mount failed: {:?}", e);
            FsError::InvalidFilesystem
        })?;
        log::info!("[fs/exfat] mount ok");
        Ok(Self { inner: Some(fs) })
    }

    fn to_path(name: &str) -> String {
        if name.starts_with('/') {
            String::from(name)
        } else {
            alloc::format!("/{name}")
        }
    }
}

impl<'a> FpFileSystem for ExFatFs<'a> {
    // 'b is the borrow of self; since 'a: 'b (platform outlives borrow),
    // ExFatFile<'a>: 'b holds and satisfies Box<dyn FsFile + 'b>.
    fn open<'b>(&'b mut self, name: &str) -> Result<Box<dyn FsFile + 'b>, FsError> {
        let path = Self::to_path(name);
        let opts = OpenOptions::new().read(true);
        // Take the FS out of the Option (returns None check below).
        let mut fs = self.inner.take().ok_or(FsError::Unsupported)?;
        let file = match fs.open(&path, opts) {
            Ok(f) => f,
            Err(_) => {
                // Restore on error so ExFatFs remains usable.
                self.inner = Some(fs);
                return Err(FsError::NotFound);
            }
        };
        let size = file.metadata().len();
        Ok(Box::new(ExFatFile { fs, file, size }))
    }

    fn exists(&mut self, name: &str) -> bool {
        let path = Self::to_path(name);
        if let Some(fs) = self.inner.as_mut() {
            fs.exists(&path).unwrap_or(false)
        } else {
            false
        }
    }

    fn list_dir(&mut self, path: &str, cb: &mut dyn FnMut(&FsDirEntry)) -> Result<usize, FsError> {
        let path = if path.is_empty() { "/" } else { path };
        // Take the FS out of the Option (like open() does) because
        // DirectoryIterator::next_entry needs &mut FileSystem.
        let mut fs = self.inner.take().ok_or(FsError::Unsupported)?;
        let mut iter = match fs.read_dir(path) {
            Ok(i) => i,
            Err(e) => {
                log::error!("[fs/exfat] read_dir({}) failed: {:?}", path, e);
                self.inner = Some(fs);
                return Err(FsError::NotFound);
            }
        };

        let mut count = 0usize;
        loop {
            match iter.next_entry(&mut fs) {
                Ok(Some(entry)) => {
                    let name_str = entry.file_name();
                    let meta = entry.metadata();
                    let raw = name_str.as_bytes();
                    let mut de = FsDirEntry {
                        name: [0u8; 256],
                        name_len: 0,
                        is_dir: meta.is_dir(),
                        size: meta.len(),
                    };
                    let len = raw.len().min(255);
                    de.name[..len].copy_from_slice(&raw[..len]);
                    de.name_len = len;
                    cb(&de);
                    count += 1;
                }
                Ok(None) => break, // end of directory
                Err(e) => {
                    log::error!("[fs/exfat] next_entry failed: {:?}", e);
                    break;
                }
            }
        }

        self.inner = Some(fs);
        Ok(count)
    }

    fn write_file(&mut self, name: &str, data: &[u8]) -> Result<(), FsError> {
        let path = Self::to_path(name);
        let fs = self.inner.as_mut().ok_or(FsError::Unsupported)?;
        fs.write(&path, data).map_err(|e| {
            log::error!("[fs/exfat] write({}) failed: {:?}", path, e);
            FsError::Io
        })
    }

    fn remove_file(&mut self, name: &str) -> Result<(), FsError> {
        let path = Self::to_path(name);
        let fs = self.inner.as_mut().ok_or(FsError::Unsupported)?;
        fs.remove_file(&path).map_err(|e| {
            log::error!("[fs/exfat] remove_file({}) failed: {:?}", path, e);
            FsError::Io
        })
    }

    fn mkdir(&mut self, name: &str) -> Result<(), FsError> {
        let path = Self::to_path(name);
        let fs = self.inner.as_mut().ok_or(FsError::Unsupported)?;
        fs.create_directory(&path).map_err(|e| {
            log::error!("[fs/exfat] create_directory({}) failed: {:?}", path, e);
            FsError::Io
        })
    }
}

// ─── ExFatFile ────────────────────────────────────────────────────────────────

struct ExFatFile<'a> {
    fs: ExFs<'a>,
    file: exfat_slim::blocking::file::File,
    size: u64,
}

impl<'a> FsFile for ExFatFile<'a> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, FsError> {
        match self.file.read(&mut self.fs, buf).map_err(|_| FsError::Io)? {
            Some(n) => Ok(n),
            None => Ok(0), // EOF
        }
    }

    fn seek(&mut self, offset: u64) -> Result<(), FsError> {
        self.file
            .seek(&mut self.fs, offset)
            .map_err(|_| FsError::EndOfFile)
    }

    fn size(&self) -> u64 {
        self.size
    }

    fn write(&mut self, buf: &[u8]) -> Result<usize, FsError> {
        self.file.write(&mut self.fs, buf).map_err(|_| FsError::Io)?;
        Ok(buf.len())
    }
}
