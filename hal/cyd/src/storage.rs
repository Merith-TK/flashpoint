use common::PlatformError;
use std::sync::OnceLock;
use std::vec::Vec;

use esp_idf_svc::nvs::{EspDefaultNvsPartition, EspNvs};

/// Lazily-initialised handle to the default ESP-IDF NVS partition.
///
/// NVS is part of the ESP32's internal flash and is available regardless of
/// whether an SD card is mounted — so it backs the *inner* `CydPlatform` used by
/// the recovery menu (which runs before SD mount) and by the boot gate's
/// `boot-gate-ms` override. The normal boot path additionally redirects NVS to
/// SD-backed tinykv stores via `SdPlatform`; that is independent of this.
fn default_partition() -> &'static EspDefaultNvsPartition {
    static PARTITION: OnceLock<EspDefaultNvsPartition> = OnceLock::new();
    PARTITION.get_or_init(|| {
        EspDefaultNvsPartition::take().expect("failed to initialise ESP-IDF NVS partition")
    })
}

fn open(ns: &str) -> Result<EspNvs<NvsDefault>, PlatformError> {
    EspNvs::new(default_partition().clone(), ns, true).map_err(|_| PlatformError::NvsError)
}

pub(crate) fn nvs_get(ns: &str, key: &str) -> Result<Vec<u8>, PlatformError> {
    let nvs = open(ns)?;
    // Probe the blob length first, then read into a correctly-sized buffer.
    let len = match nvs.blob_len(key) {
        Ok(Some(len)) if len > 0 => len,
        Ok(_) => return Err(PlatformError::NvsError), // not found or empty
        Err(_) => return Err(PlatformError::NvsError),
    };
    let mut buf = vec![0u8; len];
    match nvs.get_blob(key, &mut buf) {
        Ok(Some(slice)) => {
            let n = slice.len();
            drop(slice);
            buf.truncate(n);
            Ok(buf)
        }
        _ => Err(PlatformError::NvsError),
    }
}

pub(crate) fn nvs_set(ns: &str, key: &str, val: &[u8]) -> Result<(), PlatformError> {
    let nvs = open(ns)?;
    nvs.set_blob(key, val).map_err(|_| PlatformError::NvsError)
}

pub(crate) fn nvs_erase(ns: &str, key: &str) -> Result<(), PlatformError> {
    let nvs = open(ns)?;
    // remove returns Ok(false) if the key was not present — treat as success.
    nvs.remove(key).map(|_| ()).map_err(|_| PlatformError::NvsError)
}

// Re-export the partition id type used above without an extra import line noise.
use esp_idf_svc::nvs::NvsDefault;
