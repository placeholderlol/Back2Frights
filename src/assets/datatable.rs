//! Borrowed parser for PC `TSEDataTable` hunk resources (`0x041083` and `0x042083`).

use thiserror::Error;

use super::{Resource, u16_le, u32_le};

const CHUNK_TAG_V041083: u32 = 0x04_1083;
const CHUNK_TAG_V042083: u32 = 0x04_2083;
const CHUNK_TAG_RELOCATION: u32 = 0x04_0002;

const HEADER_SIZE: usize = 16;
const CHUNK_PTR_MASK: u32 = 0x3FFF_FFFF;
const CHUNK_PTR_SHIFT: u32 = 30;

/// Errors returned while parsing a `TSEDataTable` resource.
#[derive(Debug, Eq, Error, PartialEq)]
pub enum DataTableError {
    #[error("resource has wrong class (expected TSEDataTable)")]
    WrongClass,
    #[error("invalid or unsupported TSEDataTable chunk layout")]
    InvalidChunks,
    #[error("invalid relocation table in TSEDataTable")]
    InvalidRelocation,
    #[error("row {row_index} has invalid byte offset")]
    InvalidRowOffset { row_index: usize },
    #[error("invalid NUL-terminated UTF-8 string in TSEDataTable")]
    InvalidString,
}

/// Leading child chunk tag family of a `TSEDataTable` resource.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DataTableVersion {
    V041083,
    V042083,
}

/// Parsed `TSEDataTable` resource borrowing its packed row/string buffer from the `.hnk` payload.
///
/// Verified against `Scooby.exe` (`0x650338`, `FUN_004e5dce`, `FUN_004e6a6c`):
/// - Child 0 (`0x041083` or `0x042083`): 16-byte header `(row_count, row_ptrs_ptr,
///   col_count, col_hashes_ptr)`, row pointer table, column hash table, packed row structs,
///   and an inline NUL-terminated ASCII string pool.
/// - Child 1 (`0x040002`): pointer relocation table covering pointer slots in child 0.
#[derive(Clone, Debug, PartialEq)]
pub struct DataTable<'a> {
    pub version: DataTableVersion,
    pub name: &'a str,
    data: &'a [u8],
    row_offsets: Vec<usize>,
    row_stride: usize,
    column_hashes: Vec<u32>,
    relocation_offsets: Vec<usize>,
}

impl<'a> DataTable<'a> {
    /// Parse a `TSEDataTable` hunk resource (`0x041083` or `0x042083`).
    pub fn parse(resource: &Resource<'a>) -> Result<Self, DataTableError> {
        if resource.class != b"TSEDataTable" {
            return Err(DataTableError::WrongClass);
        }
        let name = std::str::from_utf8(resource.name).map_err(|_| DataTableError::InvalidString)?;

        let mut chunks = resource.chunks();
        let c0 = chunks.next().ok_or(DataTableError::InvalidChunks)?;
        let c1 = chunks.next();
        if chunks.next().is_some() {
            return Err(DataTableError::InvalidChunks);
        }

        let version = match c0.tag {
            CHUNK_TAG_V041083 => DataTableVersion::V041083,
            CHUNK_TAG_V042083 => DataTableVersion::V042083,
            _ => return Err(DataTableError::InvalidChunks),
        };

        let data = c0.payload;
        if data.len() < HEADER_SIZE {
            return Err(DataTableError::InvalidChunks);
        }

        let relocation_offsets = if let Some(reloc_chunk) = c1 {
            if reloc_chunk.tag != CHUNK_TAG_RELOCATION {
                return Err(DataTableError::InvalidChunks);
            }
            parse_relocation_chunk(reloc_chunk.payload, data.len())?
        } else {
            Vec::new()
        };

        let row_count = u32_le(&data[0..4]) as usize;
        let row_ptrs_raw = u32_le(&data[4..8]);
        let col_count = u32_le(&data[8..12]) as usize;
        let col_hashes_raw = u32_le(&data[12..16]);

        let mut row_offsets = Vec::with_capacity(row_count);
        if row_count > 0 {
            let (chunk_idx, row_ptrs_off) = decode_chunk_ptr(row_ptrs_raw);
            let table_bytes = row_count
                .checked_mul(4)
                .ok_or(DataTableError::InvalidChunks)?;
            if chunk_idx != 0
                || row_ptrs_off
                    .checked_add(table_bytes)
                    .is_none_or(|end| end > data.len())
            {
                return Err(DataTableError::InvalidChunks);
            }
            for row_index in 0..row_count {
                let raw_ptr = u32_le(&data[row_ptrs_off + row_index * 4..]);
                let (r_chunk, r_off) = decode_chunk_ptr(raw_ptr);
                if r_chunk != 0 || r_off >= data.len() {
                    return Err(DataTableError::InvalidRowOffset { row_index });
                }
                row_offsets.push(r_off);
            }
        }

        let mut column_hashes = Vec::with_capacity(col_count);
        if col_count > 0 {
            let (chunk_idx, col_hashes_off) = decode_chunk_ptr(col_hashes_raw);
            let table_bytes = col_count
                .checked_mul(4)
                .ok_or(DataTableError::InvalidChunks)?;
            if chunk_idx != 0
                || col_hashes_off
                    .checked_add(table_bytes)
                    .is_none_or(|end| end > data.len())
            {
                return Err(DataTableError::InvalidChunks);
            }
            for col_index in 0..col_count {
                column_hashes.push(u32_le(&data[col_hashes_off + col_index * 4..]));
            }
        }

        let row_stride = if row_offsets.len() >= 2 && row_offsets[1] > row_offsets[0] {
            row_offsets[1] - row_offsets[0]
        } else if row_offsets.len() == 1 {
            data.len().saturating_sub(row_offsets[0])
        } else {
            0
        };

        Ok(Self {
            version,
            name,
            data,
            row_offsets,
            row_stride,
            column_hashes,
            relocation_offsets,
        })
    }

    pub fn row_count(&self) -> usize {
        self.row_offsets.len()
    }

    pub fn column_count(&self) -> usize {
        self.column_hashes.len()
    }

    pub fn column_hashes(&self) -> &[u32] {
        &self.column_hashes
    }

    pub fn row_stride(&self) -> usize {
        self.row_stride
    }

    pub fn relocation_offsets(&self) -> &[usize] {
        &self.relocation_offsets
    }

    pub fn row_offset(&self, row: usize) -> Option<usize> {
        self.row_offsets.get(row).copied()
    }

    /// Return the raw byte slice for `row`.
    pub fn row_bytes(&self, row: usize) -> Option<&'a [u8]> {
        let start = *self.row_offsets.get(row)?;
        let end = if let Some(&next) = self.row_offsets.get(row + 1) {
            if next > start {
                next
            } else {
                start.saturating_add(self.row_stride).min(self.data.len())
            }
        } else if self.row_stride > 0 {
            start.saturating_add(self.row_stride).min(self.data.len())
        } else {
            self.data.len()
        };
        self.data.get(start..end)
    }

    pub fn read_u8(&self, row: usize, offset: usize) -> Option<u8> {
        let start = self.row_offset(row)?.checked_add(offset)?;
        self.data.get(start).copied()
    }

    pub fn read_u16(&self, row: usize, offset: usize) -> Option<u16> {
        let start = self.row_offset(row)?.checked_add(offset)?;
        let slice = self.data.get(start..start.checked_add(2)?)?;
        Some(u16_le(slice))
    }

    pub fn read_u32(&self, row: usize, offset: usize) -> Option<u32> {
        let start = self.row_offset(row)?.checked_add(offset)?;
        let slice = self.data.get(start..start.checked_add(4)?)?;
        Some(u32_le(slice))
    }

    pub fn read_i32(&self, row: usize, offset: usize) -> Option<i32> {
        self.read_u32(row, offset).map(|v| v as i32)
    }

    pub fn read_f32(&self, row: usize, offset: usize) -> Option<f32> {
        self.read_u32(row, offset).map(f32::from_bits)
    }

    /// Read an unrelocated `u32` string pointer at `offset` within `row`.
    ///
    /// Returns `Ok(None)` when the pointer slot is `0` (NULL) or when `row` is out of range.
    pub fn read_c_str_ptr(
        &self,
        row: usize,
        offset: usize,
    ) -> Result<Option<&'a str>, DataTableError> {
        let Some(raw) = self.read_u32(row, offset) else {
            return Ok(None);
        };
        if raw == 0 {
            return Ok(None);
        }
        let (chunk_idx, str_off) = decode_chunk_ptr(raw);
        if chunk_idx != 0 {
            return Err(DataTableError::InvalidString);
        }
        let tail = self
            .data
            .get(str_off..)
            .ok_or(DataTableError::InvalidString)?;
        let nul = tail
            .iter()
            .position(|&b| b == 0)
            .ok_or(DataTableError::InvalidString)?;
        let text = std::str::from_utf8(&tail[..nul]).map_err(|_| DataTableError::InvalidString)?;
        Ok(Some(text))
    }
}

fn decode_chunk_ptr(raw: u32) -> (u32, usize) {
    (raw >> CHUNK_PTR_SHIFT, (raw & CHUNK_PTR_MASK) as usize)
}

fn parse_relocation_chunk(d1: &[u8], c0_len: usize) -> Result<Vec<usize>, DataTableError> {
    if d1.len() < 4 {
        return Err(DataTableError::InvalidRelocation);
    }
    let header = u32_le(&d1[0..4]);
    let reloc_count = (header & 0x00FF_FFFF) as usize;
    let expected_len = reloc_count
        .checked_mul(4)
        .and_then(|n| n.checked_add(4))
        .ok_or(DataTableError::InvalidRelocation)?;
    if d1.len() != expected_len {
        return Err(DataTableError::InvalidRelocation);
    }
    let mut offsets = Vec::with_capacity(reloc_count);
    for slot in d1[4..].as_chunks::<4>().0 {
        let (chunk_idx, off) = decode_chunk_ptr(u32_le(slot));
        if chunk_idx != 0 || off.checked_add(4).is_none_or(|end| end > c0_len) {
            return Err(DataTableError::InvalidRelocation);
        }
        offsets.push(off);
    }
    Ok(offsets)
}
