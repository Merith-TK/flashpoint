use super::*;
use std::io::Write;
use tempfile::NamedTempFile;

fn write_tmp(data: &[u8]) -> NamedTempFile {
    let mut f = NamedTempFile::new().unwrap();
    f.write_all(data).unwrap();
    f
}

#[test]
fn pack_and_verify_round_trip() {
    let input = write_tmp(&vec![0xDEu8; 256]);
    let output = NamedTempFile::new().unwrap();
    do_pack(
        "esp32",
        "0.2.0",
        None,
        None,
        None,
        None,
        false,
        input.path(),
        output.path(),
    )
    .unwrap();
    do_verify(output.path()).unwrap();
}

#[test]
fn output_size_is_header_plus_payload() {
    let input = write_tmp(&vec![0u8; 1000]);
    let output = NamedTempFile::new().unwrap();
    do_pack(
        "esp32",
        "0.2.0",
        None,
        None,
        None,
        None,
        false,
        input.path(),
        output.path(),
    )
    .unwrap();
    assert_eq!(
        std::fs::read(output.path()).unwrap().len(),
        HEADER_V1_SIZE + 1000
    );
}

#[test]
fn features_round_trip() {
    let input = write_tmp(&vec![0xAAu8; 64]);
    let output = NamedTempFile::new().unwrap();
    do_pack(
        "esp32",
        "0.2.0",
        None,
        Some("psram,wifi"),
        None,
        None,
        false,
        input.path(),
        output.path(),
    )
    .unwrap();
    let data = std::fs::read(output.path()).unwrap();
    let stored = u64::from_le_bytes(
        data[OFF_REQUIRED_FEATURES..OFF_REQUIRED_FEATURES + 8]
            .try_into()
            .unwrap(),
    );
    assert_eq!(stored, FEAT_PSRAM | FEAT_WIFI);
}

#[test]
fn magic_is_flpt() {
    let input = write_tmp(&vec![0u8; 64]);
    let output = NamedTempFile::new().unwrap();
    do_pack(
        "esp32",
        "0.2.0",
        None,
        None,
        None,
        None,
        false,
        input.path(),
        output.path(),
    )
    .unwrap();
    let data = std::fs::read(output.path()).unwrap();
    assert_eq!(&data[OFF_MAGIC..OFF_MAGIC + 4], b"FLPT");
}

#[test]
fn header_end_is_flpe() {
    let input = write_tmp(&vec![0u8; 64]);
    let output = NamedTempFile::new().unwrap();
    do_pack(
        "esp32",
        "0.2.0",
        None,
        None,
        None,
        None,
        false,
        input.path(),
        output.path(),
    )
    .unwrap();
    let data = std::fs::read(output.path()).unwrap();
    assert_eq!(&data[OFF_HEADER_END..OFF_HEADER_END + 4], b"FLPE");
}

#[test]
fn built_against_defaults_to_current() {
    let input = write_tmp(&vec![0u8; 64]);
    let output = NamedTempFile::new().unwrap();
    do_pack(
        "esp32",
        "0.2.0",
        None,
        None,
        None,
        None,
        false,
        input.path(),
        output.path(),
    )
    .unwrap();
    let data = std::fs::read(output.path()).unwrap();
    let stored = u32::from_le_bytes(
        data[OFF_BUILT_AGAINST..OFF_BUILT_AGAINST + 4]
            .try_into()
            .unwrap(),
    );
    assert_eq!(stored, FLASHPOINT_CURRENT);
}

#[test]
fn verify_rejects_corrupt_magic() {
    let input = write_tmp(&vec![0u8; 64]);
    let output = NamedTempFile::new().unwrap();
    do_pack(
        "esp32",
        "0.2.0",
        None,
        None,
        None,
        None,
        false,
        input.path(),
        output.path(),
    )
    .unwrap();
    let mut data = std::fs::read(output.path()).unwrap();
    data[0] = 0xFF;
    let corrupted = write_tmp(&data);
    assert!(do_verify(corrupted.path()).is_err());
}

#[test]
fn pack_rejects_empty_input() {
    let input = write_tmp(&[]);
    let output = NamedTempFile::new().unwrap();
    assert!(do_pack(
        "esp32",
        "0.2.0",
        None,
        None,
        None,
        None,
        false,
        input.path(),
        output.path()
    )
    .is_err());
}

#[test]
fn pack_rejects_bad_platform() {
    let input = write_tmp(&[1, 2, 3]);
    let output = NamedTempFile::new().unwrap();
    assert!(do_pack(
        "esp999",
        "0.2.0",
        None,
        None,
        None,
        None,
        false,
        input.path(),
        output.path()
    )
    .is_err());
}

#[test]
fn version_components_must_be_0_to_255() {
    let input = write_tmp(&[1, 2, 3]);
    let output = NamedTempFile::new().unwrap();
    assert!(do_pack(
        "esp32",
        "0.256.0",
        None,
        None,
        None,
        None,
        false,
        input.path(),
        output.path()
    )
    .is_err());
}

#[test]
fn pack_wasm_payload_type_stored() {
    let input = write_tmp(&vec![0u8; 64]);
    let output = NamedTempFile::new().unwrap();
    do_pack(
        "esp32",
        "0.2.0",
        None,
        None,
        Some("wasm32"),
        Some("com.test.app"),
        false,
        input.path(),
        output.path(),
    )
    .unwrap();
    let data = std::fs::read(output.path()).unwrap();
    assert_eq!(data[OFF_PAYLOAD_TYPE], PayloadType::Wasm32 as u8);
    assert_eq!(&data[OFF_ROM_ID..OFF_ROM_ID + 12], b"com.test.app");
}

#[test]
fn pack_rejects_too_long_rom_id() {
    let input = write_tmp(&[1, 2, 3]);
    let output = NamedTempFile::new().unwrap();
    let long_id = "com.example.this.is.way.too.long";
    assert!(do_pack(
        "esp32",
        "0.2.0",
        None,
        None,
        None,
        Some(long_id),
        false,
        input.path(),
        output.path()
    )
    .is_err());
}
