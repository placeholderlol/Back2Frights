use thiserror::Error;

use super::{u16_le, u32_le};

const HEADER: u32 = 0x40070;
const RESOURCE_START: u32 = 0x40071;
const RESOURCE_END: u32 = 0x40072;

#[derive(Debug, Eq, Error, PartialEq)]
pub enum HunkError {
    #[error("expected PC hunk header")]
    InvalidHeader,
    #[error("incomplete chunk at byte {offset}")]
    TruncatedChunk { offset: usize },
    #[error("invalid resource descriptor at byte {offset}")]
    InvalidResource { offset: usize },
    #[error("expected resource end at byte {offset}")]
    InvalidResourceEnd { offset: usize },
}

#[derive(Clone, Copy, Debug)]
pub struct Chunk<'a> {
    /// Offset of the eight-byte chunk header within the decoded hunk file.
    pub offset: usize,
    pub tag: u32,
    pub payload: &'a [u8],
}

/// A decoded PC hunk file. Its resources can be traversed without copying payloads.
#[derive(Clone, Copy, Debug)]
pub struct HunkFile<'a> {
    header: Chunk<'a>,
    chunks: Chunks<'a>,
}

impl<'a> HunkFile<'a> {
    /// Check the leading chunk. Resource boundaries are checked during iteration.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, HunkError> {
        let mut chunks = Chunks { bytes, offset: 0 };
        let header = chunks.next().transpose()?.ok_or(HunkError::InvalidHeader)?;
        if header.tag != HEADER || header.payload.len() != 0x250 {
            return Err(HunkError::InvalidHeader);
        }
        Ok(Self { header, chunks })
    }

    pub fn header(&self) -> Chunk<'a> {
        self.header
    }

    pub fn resources(&self) -> Resources<'a> {
        Resources {
            chunks: self.chunks,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Resource<'a> {
    pub offset: usize,
    pub class: &'a [u8],
    pub name: &'a [u8],
    chunks: Chunks<'a>,
}

impl<'a> Resource<'a> {
    /// Iterate over the resource's validated child chunks in file order.
    pub fn chunks(&self) -> impl Iterator<Item = Chunk<'a>> + use<'a> {
        self.chunks
            .map(|chunk| chunk.expect("resource range already checked"))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Resources<'a> {
    chunks: Chunks<'a>,
}

impl<'a> Iterator for Resources<'a> {
    type Item = Result<Resource<'a>, HunkError>;

    fn next(&mut self) -> Option<Self::Item> {
        let result = self.chunks.next()?.and_then(|start| self.resource(start));
        if result.is_err() {
            self.chunks.bytes = &[];
        }
        Some(result)
    }
}

impl<'a> Resources<'a> {
    fn resource(&mut self, start: Chunk<'a>) -> Result<Resource<'a>, HunkError> {
        let invalid = HunkError::InvalidResource {
            offset: start.offset,
        };
        let d = start.payload;
        if start.tag != RESOURCE_START || d.len() < 10 {
            return Err(invalid);
        }
        let class_end = 10 + usize::from(u16_le(&d[6..]));
        let name_end = class_end + usize::from(u16_le(&d[8..]));
        let c_string = |bytes: &'a [u8]| bytes.strip_suffix(&[0]).filter(|body| !body.contains(&0));
        let class = d.get(10..class_end).and_then(c_string).ok_or(invalid)?;
        let name =
            d.get(class_end..name_end)
                .and_then(c_string)
                .ok_or(HunkError::InvalidResource {
                    offset: start.offset,
                })?;

        let mut children = self.chunks;
        for _ in 0..u16_le(&d[4..]) {
            let child = self
                .chunks
                .next()
                .transpose()?
                .ok_or(HunkError::TruncatedChunk {
                    offset: self.chunks.offset,
                })?;
            if matches!(child.tag, HEADER | RESOURCE_START | RESOURCE_END) {
                return Err(HunkError::InvalidResource {
                    offset: child.offset,
                });
            }
        }
        let offset = self.chunks.offset;
        children.bytes = &children.bytes[..offset - children.offset];
        match self.chunks.next().transpose()? {
            Some(end) if end.tag == RESOURCE_END && end.payload.is_empty() => Ok(Resource {
                offset: start.offset,
                class,
                name,
                chunks: children,
            }),
            _ => Err(HunkError::InvalidResourceEnd { offset }),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Chunks<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Iterator for Chunks<'a> {
    type Item = Result<Chunk<'a>, HunkError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.bytes.is_empty() {
            return None;
        }
        if let Some((header, rest)) = self.bytes.split_at_checked(8) {
            let size = u32_le(header) as usize;
            if let Some((payload, trailing)) = rest.split_at_checked(size) {
                let offset = self.offset;
                self.bytes = trailing;
                self.offset += 8 + size;
                return Some(Ok(Chunk {
                    offset,
                    tag: u32_le(&header[4..]),
                    payload,
                }));
            }
        }
        self.bytes = &[];
        Some(Err(HunkError::TruncatedChunk {
            offset: self.offset,
        }))
    }
}
