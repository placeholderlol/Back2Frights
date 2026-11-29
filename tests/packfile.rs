use std::io::{Cursor, Write};
#[cfg(feature = "cli")]
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

use back2frights_packfile::{Error, Packfile};
use flate2::{Compression, write::ZlibEncoder};

const HEADER_SIZE: usize = 8;
const RECORD_SIZE: usize = 12;
const WRAPPER_SIZE: usize = 8;

fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

// All content and name hashes in this archive are generated for the tests.
fn fixture(assets: &[(u32, &[u8])]) -> Vec<u8> {
    let mut bytes = Vec::from(&b"PAK\0"[..]);
    bytes.extend_from_slice(&(assets.len() as u32).to_le_bytes());
    bytes.resize(HEADER_SIZE + RECORD_SIZE * assets.len(), 0);

    for (index, &(hash, asset)) in assets.iter().enumerate() {
        // The reader uses the recorded offsets rather than assuming assets
        // are consecutive or require an alignment.
        bytes.extend_from_slice(&[0xcc; 3]);
        let offset = bytes.len();
        let mut zlib = ZlibEncoder::new(Vec::new(), Compression::default());
        zlib.write_all(asset).unwrap();
        let compressed = zlib.finish().unwrap();
        bytes.extend_from_slice(b"!ZLS");
        bytes.extend_from_slice(&(asset.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&compressed);

        let record = HEADER_SIZE + RECORD_SIZE * index;
        put_u32(&mut bytes, record, hash);
        put_u32(&mut bytes, record + 4, offset as u32);
        put_u32(
            &mut bytes,
            record + 8,
            (WRAPPER_SIZE + compressed.len()) as u32,
        );
    }

    bytes
}

fn open(bytes: Vec<u8>) -> Packfile<Cursor<Vec<u8>>> {
    let mut cursor = Cursor::new(bytes);
    cursor.set_position(3);
    Packfile::from_reader(cursor).unwrap()
}

#[cfg(feature = "cli")]
fn cli(archive: &Path, command: &str, options: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_packfile"))
        .arg(command)
        .arg(archive)
        .args(options)
        .output()
        .unwrap()
}

#[cfg(feature = "cli")]
fn assert_failure(output: Output, message: &str) {
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(message), "{stderr}");
}

#[test]
fn reads_directory_order_and_resolves_indices_and_unique_hashes() {
    let mut bytes = fixture(&[(5, b"first"), (2, b"second"), (5, b"third"), (8, b"")]);
    for field_byte in 0..RECORD_SIZE {
        bytes.swap(
            HEADER_SIZE + field_byte,
            HEADER_SIZE + 2 * RECORD_SIZE + field_byte,
        );
    }
    let mut archive = open(bytes);
    let entries = archive.entries();
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.name_hash)
            .collect::<Vec<_>>(),
        [5, 2, 5, 8]
    );
    assert_eq!(archive.entry_by_hash(2).unwrap().index, 1);
    assert_eq!(archive.entry(2).unwrap().unpacked_size, 5);
    assert!(archive.entry(0).unwrap().stored_size > WRAPPER_SIZE as u32);
    assert_eq!(archive.entry(2).unwrap().offset, 59);
    assert!(matches!(
        archive.entry_by_hash(5),
        Err(Error::AmbiguousHash { hash: 5, indices }) if indices == [0, 2]
    ));
    assert!(matches!(
        archive.entry_by_hash(7),
        Err(Error::HashNotFound { hash: 7 })
    ));
    assert!(matches!(
        archive.entry(4),
        Err(Error::IndexOutOfBounds { index: 4, count: 4 })
    ));

    assert_eq!(archive.read_entry(2, 5).unwrap(), b"first");
    assert_eq!(archive.read_entry(0, 5).unwrap(), b"third");
    assert_eq!(archive.read_entry(3, 0).unwrap(), b"");
    assert!(matches!(
        archive.read_entry(1, 5),
        Err(Error::AssetTooLarge {
            index: 1,
            size: 6,
            limit: 5
        })
    ));
    assert_eq!(archive.read_entry(1, 6).unwrap(), b"second");
}

#[test]
fn streams_assets_larger_than_both_working_buffers() {
    let mut random = 131u32;
    let asset: Vec<u8> = (0..180_000)
        .map(|_| {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            random as u8
        })
        .collect();
    let mut archive = open(fixture(&[(1, &asset)]));
    assert!(archive.entry(0).unwrap().stored_size > 64_000);
    let mut decoded = Vec::new();
    assert_eq!(archive.copy_entry(0, &mut decoded).unwrap(), 180_000);
    assert_eq!(decoded, asset);
}

#[test]
fn rejects_invalid_header_and_directory() {
    let mut bytes = fixture(&[(1, b"asset")]);
    bytes[3] = b'X';
    assert!(matches!(
        Packfile::from_reader(Cursor::new(bytes)),
        Err(Error::InvalidSignature { .. })
    ));

    let mut truncated = fixture(&[(1, b"asset")]);
    truncated.truncate(HEADER_SIZE + RECORD_SIZE - 1);
    assert!(matches!(
        Packfile::from_reader(Cursor::new(truncated)),
        Err(Error::DirectoryOutOfBounds { count: 1, .. })
    ));

    let mut huge = fixture(&[]);
    put_u32(&mut huge, 4, u32::MAX);
    assert!(matches!(
        Packfile::from_reader(Cursor::new(huge)),
        Err(Error::DirectoryOutOfBounds {
            count: u32::MAX,
            ..
        })
    ));
    assert!(open(fixture(&[])).entries().is_empty());
}

#[test]
fn rejects_invalid_entry_ranges_and_wrapper() {
    let bytes = fixture(&[(1, b"asset")]);
    let offset_field = HEADER_SIZE + 4;
    let size_field = HEADER_SIZE + 8;
    for (field, value) in [
        (offset_field, 0),
        (offset_field, u32::MAX),
        (size_field, u32::MAX),
        (size_field, 7),
    ] {
        let mut invalid = bytes.clone();
        put_u32(&mut invalid, field, value);
        assert!(matches!(
            Packfile::from_reader(Cursor::new(invalid)),
            Err(Error::InvalidRange { index: 0, .. })
        ));
    }

    let mut invalid = bytes;
    invalid[HEADER_SIZE + RECORD_SIZE + 3] = b'?';
    assert!(matches!(
        Packfile::from_reader(Cursor::new(invalid)),
        Err(Error::InvalidWrapper { index: 0, .. })
    ));
}

#[test]
fn rejects_bad_checksum_truncated_zlib_and_trailing_bytes() {
    let bytes = fixture(&[(1, b"asset")]);
    let offset = HEADER_SIZE + RECORD_SIZE + 3;
    let len = bytes.len();

    let mut checksum = bytes.clone();
    checksum[len - 1] ^= 1;
    assert!(matches!(
        open(checksum).read_entry(0, 100),
        Err(Error::InvalidZlib { index: 0, .. })
    ));

    let mut truncated = bytes.clone();
    truncated.truncate(len - 2);
    put_u32(&mut truncated, HEADER_SIZE + 8, (len - offset - 2) as u32);
    assert!(matches!(
        open(truncated).read_entry(0, 100),
        Err(Error::IncompleteZlib { index: 0 })
    ));

    let mut trailing = bytes;
    trailing.extend_from_slice(&[0, 0]);
    put_u32(&mut trailing, HEADER_SIZE + 8, (len - offset + 2) as u32);
    assert!(matches!(
        open(trailing).read_entry(0, 100),
        Err(Error::TrailingBytes { index: 0, bytes: 2 })
    ));
}

#[test]
fn enforces_the_unpacked_size_in_both_directions() {
    let asset = vec![7; 100_000];
    let bytes = fixture(&[(1, &asset)]);
    let size_field = HEADER_SIZE + RECORD_SIZE + 3 + 4;

    let mut too_short = bytes.clone();
    put_u32(&mut too_short, size_field, 100_001);
    assert!(matches!(
        open(too_short).read_entry(0, 100_001),
        Err(Error::SizeMismatch {
            index: 0,
            expected: 100_001,
            actual: 100_000
        })
    ));

    let mut too_long = bytes;
    put_u32(&mut too_long, size_field, 40_000);
    let mut partial = Vec::new();
    assert!(matches!(
        open(too_long).copy_entry(0, &mut partial),
        Err(Error::SizeMismatch {
            index: 0,
            expected: 40_000,
            ..
        })
    ));
    assert!(partial.len() <= 40_000);
}

#[test]
#[cfg(feature = "cli")]
fn cli_lists_json_and_inspects_by_hash_or_index() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("fixture.dat");
    fs::write(
        &archive,
        fixture(&[(42, b"abc"), (44, b"xyz"), (42, b"last")]),
    )
    .unwrap();

    let listing = cli(&archive, "list", &["--json"]);
    assert!(listing.status.success());
    let json: serde_json::Value = serde_json::from_slice(&listing.stdout).unwrap();
    let rows = json.as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows[0],
        serde_json::json!({"index": 0, "name_hash": 42, "offset": 47, "stored_size": 19, "unpacked_size": 3})
    );
    assert_eq!(rows[2]["index"], 2);
    assert_eq!(rows[2]["name_hash"], 42);
    assert!(cli(&archive, "list", &[]).status.success());

    let by_index = cli(&archive, "inspect", &["--index", "1"]);
    let by_hash = cli(&archive, "inspect", &["--hash", "0x0000002c"]);
    assert!(by_index.status.success());
    assert!(by_hash.status.success());
    assert_eq!(by_index.stdout, by_hash.stdout);
    assert!(String::from_utf8_lossy(&by_hash.stdout).contains("0x0000002c"));
    assert_failure(cli(&archive, "inspect", &["--hash", "42"]), "[0, 2]");
    assert_failure(cli(&archive, "inspect", &["--hash", "43"]), "no entry");
    assert_failure(cli(&archive, "inspect", &["--index", "3"]), "out of bounds");
    assert_failure(cli(&archive, "inspect", &[]), "required");
    assert_failure(
        cli(&archive, "inspect", &["--index", "0", "--hash", "42"]),
        "cannot be used with",
    );
}

#[test]
#[cfg(feature = "cli")]
fn cli_extracts_to_a_new_file_and_preserves_existing_files() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("fixture.dat");
    let destination = directory.path().join("destination.bin");
    let output = destination.to_str().unwrap();
    fs::write(&archive, fixture(&[(12, b"first"), (24, b"second")])).unwrap();

    assert_failure(cli(&archive, "extract", &["--index", "0"]), "--output");
    let extract = cli(&archive, "extract", &["--index", "0", "--output", output]);
    assert!(extract.status.success(), "{:?}", extract.stderr);
    assert_eq!(fs::read(&destination).unwrap(), b"first");
    assert_failure(
        cli(&archive, "extract", &["--hash", "24", "--output", output]),
        "could not create",
    );
    assert_eq!(fs::read(&destination).unwrap(), b"first");

    fs::remove_file(&destination).unwrap();
    let extract = cli(&archive, "extract", &["--hash", "24", "--output", output]);
    assert!(extract.status.success(), "{:?}", extract.stderr);
    assert_eq!(fs::read(&destination).unwrap(), b"second");
}

#[test]
#[cfg(feature = "cli")]
fn cli_removes_partial_output_on_decode_failure() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("corrupt.dat");
    let destination = directory.path().join("destination.bin");
    let mut bytes = fixture(&[(1, &[7; 100_000])]);
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&archive, bytes).unwrap();

    assert_failure(
        cli(
            &archive,
            "extract",
            &["--index", "0", "--output", destination.to_str().unwrap()],
        ),
        "invalid zlib stream",
    );
    assert!(!destination.exists());
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
}
