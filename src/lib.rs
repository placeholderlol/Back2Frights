//! Read directory entries and decode individual assets from a PC Packfile.dat.

#![forbid(unsafe_code)]

pub mod assets;

/// Hash a canonical PC packfile path, without its mount alias or leading `./`.
///
/// The archive lookup folds ASCII uppercase, stops at the first NUL and
/// sign-extends each byte before XOR. Supply forward slashes, as produced by
/// the game's path join. This works on bytes independently of the host locale.
pub fn packfile_name_hash(path: &[u8]) -> u32 {
    path.iter()
        .copied()
        .take_while(|&byte| byte != 0)
        .fold(0x811c_9dc5, |hash, byte| {
            let folded = byte.to_ascii_lowercase() as i8 as i32 as u32;
            (hash ^ folded).wrapping_mul(0x0100_0193)
        })
}

use std::{
    collections::TryReserveError,
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
};

use flate2::{Decompress, FlushDecompress, Status};
use thiserror::Error;

const HEADER_SIZE: u64 = 8;
const RECORD_SIZE: u64 = 12;
const WRAPPER_SIZE: u32 = 8;
const MAX_ENTRIES: u32 = 1_000_000;
const CHUNK_SIZE: usize = 32 * 1024;

/// A directory row in its original on-disk order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "cli", derive(serde::Serialize))]
pub struct Entry {
    /// Zero-based directory index, including rows with repeated name hashes.
    pub index: usize,
    /// Stored name hash.
    pub name_hash: u32,
    /// Absolute byte offset of the entry wrapper.
    pub offset: u32,
    /// Byte length of the wrapper and compressed stream together.
    pub stored_size: u32,
    /// Decoded byte length declared in the wrapper.
    pub unpacked_size: u32,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("could not {action}: {source}")]
    ArchiveIo {
        action: &'static str,
        #[source]
        source: io::Error,
    },
    #[error("expected PAK signature, found {found:02x?}")]
    InvalidSignature { found: [u8; 4] },
    #[error(
        "directory declares {count} entries ending at byte {directory_end}, past archive length {archive_len}"
    )]
    DirectoryOutOfBounds {
        count: u32,
        directory_end: u64,
        archive_len: u64,
    },
    #[error("directory declares {count} entries, exceeding reader limit {maximum}")]
    DirectoryTooLarge { count: u32, maximum: u32 },
    #[error(
        "entry {index} has invalid range at byte {offset} with size {size} (directory ends at {directory_end}, archive length {archive_len}, wrapper size {WRAPPER_SIZE})"
    )]
    InvalidRange {
        index: usize,
        offset: u32,
        size: u32,
        directory_end: u64,
        archive_len: u64,
    },
    #[error("entry {index} at byte {offset} lacks the !ZLS signature (found {found:02x?})")]
    InvalidWrapper {
        index: usize,
        offset: u32,
        found: [u8; 4],
    },
    #[error("entry index {index} is out of bounds for {count} entries")]
    IndexOutOfBounds { index: usize, count: usize },
    #[error("no entry has name hash {hash:#010x}")]
    HashNotFound { hash: u32 },
    #[error("name hash {hash:#010x} is ambiguous (matching entry indices {indices:?})")]
    AmbiguousHash { hash: u32, indices: Vec<usize> },
    #[error("entry {index} could not {action}: {source}")]
    EntryIo {
        index: usize,
        action: &'static str,
        #[source]
        source: io::Error,
    },
    #[error("entry {index} has an invalid zlib stream: {source}")]
    InvalidZlib {
        index: usize,
        #[source]
        source: flate2::DecompressError,
    },
    #[error("entry {index} has an incomplete zlib stream")]
    IncompleteZlib { index: usize },
    #[error("entry {index} has {bytes} trailing bytes after the zlib stream")]
    TrailingBytes { index: usize, bytes: u64 },
    #[error("entry {index} declares {expected} unpacked bytes but the decoder produced {actual}")]
    SizeMismatch {
        index: usize,
        expected: u32,
        actual: u64,
    },
    #[error("entry {index} declares {size} unpacked bytes, exceeding requested limit {limit}")]
    AssetTooLarge {
        index: usize,
        size: u32,
        limit: usize,
    },
    #[error("could not allocate {purpose}: {source}")]
    Allocation {
        purpose: &'static str,
        #[source]
        source: TryReserveError,
    },
}

/// An open, seekable archive whose directory and entry wrappers have been validated.
///
/// Payloads are decoded on demand. Keep the underlying archive unchanged while this
/// reader is open.
pub struct Packfile<R> {
    reader: R,
    entries: Vec<Entry>,
}

impl Packfile<File> {
    /// Open the archive read-only.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, Error> {
        let reader = File::open(path).map_err(|source| Error::ArchiveIo {
            action: "open archive",
            source,
        })?;
        Self::from_reader(reader)
    }
}

impl<R: Read + Seek> Packfile<R> {
    /// Read the directory and the wrapper of each entry from a seekable source.
    pub fn from_reader(mut reader: R) -> Result<Self, Error> {
        let archive_len = reader
            .seek(SeekFrom::End(0))
            .map_err(|source| Error::ArchiveIo {
                action: "measure archive",
                source,
            })?;
        reader.rewind().map_err(|source| Error::ArchiveIo {
            action: "seek to archive header",
            source,
        })?;

        let mut header = [0; HEADER_SIZE as usize];
        reader
            .read_exact(&mut header)
            .map_err(|source| Error::ArchiveIo {
                action: "read archive header",
                source,
            })?;
        let (signature, count) = header.split_at(4);
        if signature != b"PAK\0" {
            return Err(Error::InvalidSignature {
                found: signature.try_into().expect("four-byte signature"),
            });
        }

        let count = le_u32(count);
        let directory_end = HEADER_SIZE + u64::from(count) * RECORD_SIZE;
        if directory_end > archive_len {
            return Err(Error::DirectoryOutOfBounds {
                count,
                directory_end,
                archive_len,
            });
        }
        if count > MAX_ENTRIES {
            return Err(Error::DirectoryTooLarge {
                count,
                maximum: MAX_ENTRIES,
            });
        }

        let mut entries = Vec::new();
        entries
            .try_reserve_exact(count as usize)
            .map_err(|source| Error::Allocation {
                purpose: "archive directory",
                source,
            })?;

        let mut directory = BufReader::new((&mut reader).take(directory_end - HEADER_SIZE));
        for index in 0..count as usize {
            let mut record = [0; RECORD_SIZE as usize];
            directory
                .read_exact(&mut record)
                .map_err(|source| Error::EntryIo {
                    index,
                    action: "read directory record",
                    source,
                })?;
            let name_hash = le_u32(&record[0..4]);
            let offset = le_u32(&record[4..8]);
            let stored_size = le_u32(&record[8..12]);
            if u64::from(offset) < directory_end
                || stored_size < WRAPPER_SIZE
                || u64::from(offset) + u64::from(stored_size) > archive_len
            {
                return Err(Error::InvalidRange {
                    index,
                    offset,
                    size: stored_size,
                    directory_end,
                    archive_len,
                });
            }

            entries.push(Entry {
                index,
                name_hash,
                offset,
                stored_size,
                unpacked_size: 0,
            });
        }

        for entry in &mut entries {
            seek_to_entry(&mut reader, entry.index, u64::from(entry.offset))?;
            let mut wrapper = [0; WRAPPER_SIZE as usize];
            reader
                .read_exact(&mut wrapper)
                .map_err(|source| Error::EntryIo {
                    index: entry.index,
                    action: "read entry wrapper",
                    source,
                })?;
            let (signature, size) = wrapper.split_at(4);
            if signature != b"!ZLS" {
                return Err(Error::InvalidWrapper {
                    index: entry.index,
                    offset: entry.offset,
                    found: signature.try_into().expect("four-byte signature"),
                });
            }
            entry.unpacked_size = le_u32(size);
        }

        Ok(Self { reader, entries })
    }

    /// List every entry in directory order, including duplicate name hashes.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Look up an entry by its zero-based directory index.
    pub fn entry(&self, index: usize) -> Result<&Entry, Error> {
        self.entries.get(index).ok_or(Error::IndexOutOfBounds {
            index,
            count: self.entries.len(),
        })
    }

    /// Look up a unique stored name hash. An ambiguous lookup reports all matching indices.
    pub fn entry_by_hash(&self, hash: u32) -> Result<&Entry, Error> {
        let mut matches = self.entries.iter().filter(|entry| entry.name_hash == hash);
        let first = matches.next().ok_or(Error::HashNotFound { hash })?;
        if let Some(second) = matches.next() {
            let indices = [first.index, second.index]
                .into_iter()
                .chain(matches.map(|entry| entry.index))
                .collect();
            return Err(Error::AmbiguousHash { hash, indices });
        }
        Ok(first)
    }

    /// Decode an entry to memory, bounded by the caller's byte budget.
    pub fn read_entry(&mut self, index: usize, max_bytes: usize) -> Result<Vec<u8>, Error> {
        let size = self.entry(index)?.unpacked_size;
        let capacity = match usize::try_from(size) {
            Ok(capacity) if capacity <= max_bytes => capacity,
            _ => {
                return Err(Error::AssetTooLarge {
                    index,
                    size,
                    limit: max_bytes,
                });
            }
        };
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(capacity)
            .map_err(|source| Error::Allocation {
                purpose: "decoded asset",
                source,
            })?;
        self.copy_entry(index, &mut bytes)?;
        Ok(bytes)
    }

    /// Decode an entry into a writer with bounded working memory.
    ///
    /// The caller should discard bytes already written if decoding or writing fails.
    pub fn copy_entry(&mut self, index: usize, mut output: impl Write) -> Result<u64, Error> {
        let entry = *self.entry(index)?;
        seek_to_entry(
            &mut self.reader,
            index,
            u64::from(entry.offset) + u64::from(WRAPPER_SIZE),
        )?;

        let payload_size = u64::from(entry.stored_size - WRAPPER_SIZE);
        let mut remaining = payload_size;
        let mut input = [0; CHUNK_SIZE];
        let mut unpacked = [0; CHUNK_SIZE];
        let mut unread = &input[..0];
        let mut decoder = Decompress::new(true);
        loop {
            if unread.is_empty() && remaining > 0 {
                let chunk_size = remaining.min(CHUNK_SIZE as u64) as usize;
                self.reader
                    .read_exact(&mut input[..chunk_size])
                    .map_err(|source| Error::EntryIo {
                        index,
                        action: "read compressed payload",
                        source,
                    })?;
                unread = &input[..chunk_size];
                remaining -= chunk_size as u64;
            }

            let consumed_before = decoder.total_in();
            let produced_before = decoder.total_out();
            let status = decoder
                .decompress(unread, &mut unpacked, FlushDecompress::None)
                .map_err(|source| Error::InvalidZlib { index, source })?;
            let consumed = (decoder.total_in() - consumed_before) as usize;
            let produced = (decoder.total_out() - produced_before) as usize;
            unread = &unread[consumed..];

            let actual = decoder.total_out();
            let expected = entry.unpacked_size;
            if actual > u64::from(expected)
                || (status == Status::StreamEnd && actual != u64::from(expected))
            {
                return Err(Error::SizeMismatch {
                    index,
                    expected,
                    actual,
                });
            }
            if status == Status::StreamEnd && decoder.total_in() != payload_size {
                return Err(Error::TrailingBytes {
                    index,
                    bytes: payload_size - decoder.total_in(),
                });
            }

            output
                .write_all(&unpacked[..produced])
                .map_err(|source| Error::EntryIo {
                    index,
                    action: "write decoded payload",
                    source,
                })?;
            if status == Status::StreamEnd {
                return Ok(actual);
            }
            if consumed == 0 && produced == 0 {
                return Err(Error::IncompleteZlib { index });
            }
        }
    }
}

fn le_u32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes.try_into().expect("four-byte field"))
}

fn seek_to_entry(reader: &mut impl Seek, index: usize, offset: u64) -> Result<(), Error> {
    reader
        .seek(SeekFrom::Start(offset))
        .map_err(|source| Error::EntryIo {
            index,
            action: "seek to entry",
            source,
        })?;
    Ok(())
}
