use thiserror::Error;

use super::{Chunk, Resource, texture_decode, u16_le, u32_le};

#[derive(Debug, Eq, Error, PartialEq)]
pub enum GraphicsError {
    #[error("resource has the wrong class")]
    WrongClass,
    #[error("unsupported or incomplete 2D texture descriptor")]
    TextureDescriptor,
    #[error("unsupported texture pixel format {0:#010x}")]
    TextureFormat(u32),
    #[error("texture dimensions, mip count or data length are inconsistent")]
    TextureData,
    #[error("unsupported or incomplete mesh descriptor")]
    MeshDescriptor,
    #[error("model animation clip directory lies outside its descriptor")]
    AnimationDirectory,
    #[error("mesh buffer {0} has a missing or inconsistent vertex or index chunk")]
    MeshData(usize),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextureFormat {
    Dxt1,
    Dxt5,
    Bgra8,
    Rgb565,
}

impl TextureFormat {
    fn from_d3d(value: u32) -> Result<Self, GraphicsError> {
        match value {
            0x3154_5844 => Ok(Self::Dxt1),
            0x3554_5844 => Ok(Self::Dxt5),
            0x15 => Ok(Self::Bgra8),
            0x17 => Ok(Self::Rgb565),
            _ => Err(GraphicsError::TextureFormat(value)),
        }
    }

    fn level_size(self, width: u16, height: u16) -> Option<usize> {
        let (w, h) = (usize::from(width), usize::from(height));
        let (units_x, units_y, unit_bytes) = match self {
            Self::Dxt1 => (w.div_ceil(4), h.div_ceil(4), 8),
            Self::Dxt5 => (w.div_ceil(4), h.div_ceil(4), 16),
            Self::Bgra8 => (w, h, 4),
            Self::Rgb565 => (w, h, 2),
        };
        units_x.checked_mul(units_y)?.checked_mul(unit_bytes)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct MipLevel<'a> {
    pub width: u16,
    pub height: u16,
    /// Tightly packed texels or compression blocks in their stored format.
    pub data: &'a [u8],
}

impl MipLevel<'_> {
    /// Decode this mip level's stored texels or blocks into tightly packed RGBA8.
    pub fn decode_rgba8(&self, format: TextureFormat) -> Vec<u8> {
        texture_decode::decode_rgba8(format, self.width, self.height, self.data)
    }
}

/// A single-texture 2D resource with its original mip payloads.
#[derive(Clone, Copy, Debug)]
pub struct Texture2d<'a> {
    width: u16,
    height: u16,
    format: TextureFormat,
    mip_count: u16,
    name: &'a [u8],
    data: &'a [u8],
}

impl<'a> Texture2d<'a> {
    pub fn parse(resource: &Resource<'a>) -> Result<Self, GraphicsError> {
        if resource.class != b"RenderTextureSet" {
            return Err(GraphicsError::WrongClass);
        }
        let mut chunks = resource.chunks();
        let descriptor = chunks.next().ok_or(GraphicsError::TextureDescriptor)?;
        let patch = chunks.next().ok_or(GraphicsError::TextureDescriptor)?;
        let pixels = chunks.next().ok_or(GraphicsError::TextureDescriptor)?;
        let d = descriptor.payload;
        if descriptor.tag != 0x41056
            || d.len() != 96
            || u32_le(&d[4..]) != 1
            || patch.tag != 0x40002
            || pixels.tag != 0x40057
            || chunks.next().is_some()
        {
            return Err(GraphicsError::TextureDescriptor);
        }
        let width = u16_le(&d[48..]);
        let height = u16_le(&d[50..]);
        let mip_count = u16_le(&d[54..]);
        let format = TextureFormat::from_d3d(u32_le(&d[56..]))?;
        if width == 0
            || height == 0
            || mip_count == 0
            || u32::from(mip_count) > u16::BITS - width.max(height).leading_zeros()
        {
            return Err(GraphicsError::TextureData);
        }
        let mut remaining = pixels.payload;
        for level in 0..mip_count {
            let (w, h) = mip_dimensions(width, height, level);
            let size = format.level_size(w, h).ok_or(GraphicsError::TextureData)?;
            remaining = remaining.get(size..).ok_or(GraphicsError::TextureData)?;
        }
        if !remaining.is_empty() {
            return Err(GraphicsError::TextureData);
        }
        let name = d[0x40..0x60].split(|&b| b == 0).next().unwrap_or(&[]);
        Ok(Self {
            width,
            height,
            format,
            mip_count,
            name,
            data: pixels.payload,
        })
    }

    pub fn width(&self) -> u16 {
        self.width
    }

    pub fn height(&self) -> u16 {
        self.height
    }

    pub fn mip_count(&self) -> u16 {
        self.mip_count
    }

    pub fn name(&self) -> &'a [u8] {
        self.name
    }

    pub fn format(&self) -> TextureFormat {
        self.format
    }

    /// Decode a single mip level (0 = largest) into tightly packed RGBA8.
    pub fn decode_mip_rgba8(&self, level: usize) -> Option<Vec<u8>> {
        self.mips()
            .nth(level)
            .map(|mip| mip.decode_rgba8(self.format))
    }

    pub fn mips(&self) -> impl ExactSizeIterator<Item = MipLevel<'a>> + use<'a> {
        let Self {
            width,
            height,
            format,
            mip_count,
            mut data,
            ..
        } = *self;
        (0..mip_count).map(move |level| {
            let (width, height) = mip_dimensions(width, height, level);
            let (current, remainder) = data.split_at(
                format
                    .level_size(width, height)
                    .expect("validated mip size"),
            );
            data = remainder;
            MipLevel {
                width,
                height,
                data: current,
            }
        })
    }
}

fn mip_dimensions(width: u16, height: u16, level: u16) -> (u16, u16) {
    ((width >> level).max(1), (height >> level).max(1))
}

#[derive(Clone, Copy, Debug)]
pub struct MeshBuffer<'a> {
    pub vertex_stride: usize,
    pub vertices: &'a [u8],
    indices: &'a [u8],
}

impl MeshBuffer<'_> {
    pub fn indices(&self) -> impl ExactSizeIterator<Item = u16> + '_ {
        self.indices
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
    }
}

/// An element in the stored D3D vertex declaration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VertexElement {
    pub stream: u16,
    pub offset: u16,
    pub storage_type: u8,
    pub method: u8,
    pub usage: u8,
    pub usage_index: u8,
}

/// Borrowed PC model buffers. Submesh draw ranges and skinning are separate layouts.
#[derive(Clone, Copy, Debug)]
pub struct MeshBuffers<'a> {
    resource: Resource<'a>,
    descriptors: &'a [u8],
    declarations: &'a [[u8; 8]],
}

impl<'a> MeshBuffers<'a> {
    pub fn parse(resource: &Resource<'a>) -> Result<Self, GraphicsError> {
        let (d, mut chunks) = model_descriptor(resource)?;
        let declarations = chunks.next().ok_or(GraphicsError::MeshDescriptor)?;
        if declarations.tag != 0x40052 || d.len() < 36 {
            return Err(GraphicsError::MeshDescriptor);
        }
        let (elements, remainder) = declarations.payload.as_chunks::<8>();
        let declaration_count = elements
            .iter()
            .filter(|element| is_declaration_end(element))
            .count();
        if !remainder.is_empty()
            || declaration_count != usize::from(u16_le(&d[22..]))
            || elements
                .last()
                .is_some_and(|element| !is_declaration_end(element))
        {
            return Err(GraphicsError::MeshDescriptor);
        }
        let count = usize::from(u16_le(&d[24..]));
        let table = u32_le(&d[32..]) as usize;
        let descriptors = if count == 0 {
            &[][..]
        } else {
            d.get(table..)
                .and_then(|bytes| bytes.get(..count * 20))
                .ok_or(GraphicsError::MeshDescriptor)?
        };

        let mut graphics = chunks.filter(is_buffer);
        for (i, row) in descriptors.as_chunks::<20>().0.iter().enumerate() {
            let vertices = graphics.next().ok_or(GraphicsError::MeshData(i))?;
            let indices = graphics.next().ok_or(GraphicsError::MeshData(i))?;
            let stride = u32_le(&row[8..]) as usize;
            if vertices.tag != 0x40054
                || indices.tag != 0x20055
                || vertices.payload.len() != u32_le(&row[4..]) as usize
                || indices.payload.len() != u32_le(row) as usize
                || stride == 0
                || !vertices.payload.len().is_multiple_of(stride)
                || !indices.payload.len().is_multiple_of(2)
            {
                return Err(GraphicsError::MeshData(i));
            }
        }
        if graphics.next().is_some() {
            return Err(GraphicsError::MeshData(count));
        }
        Ok(Self {
            resource: *resource,
            descriptors,
            declarations: elements,
        })
    }

    /// Iterate over each vertex declaration in file order, then over its elements.
    pub fn declarations(
        &self,
    ) -> impl Iterator<Item = impl Iterator<Item = VertexElement> + use<'a>> + use<'a> {
        let mut declarations = self.declarations.split_inclusive(is_declaration_end);
        std::iter::from_fn(move || {
            let (_, elements) = declarations.next()?.split_last()?;
            Some(elements.iter().map(|element| VertexElement {
                stream: u16_le(element),
                offset: u16_le(&element[2..]),
                storage_type: element[4],
                method: element[5],
                usage: element[6],
                usage_index: element[7],
            }))
        })
    }

    pub fn buffers(&self) -> impl ExactSizeIterator<Item = MeshBuffer<'a>> + use<'a> {
        let mut graphics = self.resource.chunks().filter(is_buffer);
        self.descriptors.as_chunks::<20>().0.iter().map(move |row| {
            let vertices = graphics.next().expect("validated vertex chunk").payload;
            let indices = graphics.next().expect("validated index chunk").payload;
            MeshBuffer {
                vertex_stride: u32_le(&row[8..]) as usize,
                vertices,
                indices,
            }
        })
    }
}

fn is_declaration_end(element: &[u8; 8]) -> bool {
    u16_le(element) == 0xff
}

fn is_buffer(chunk: &Chunk<'_>) -> bool {
    matches!(chunk.tag, 0x40054 | 0x20055)
}

/// A stored clip directory row. The display name occupies at most 16 bytes.
#[derive(Clone, Copy, Debug)]
pub struct AnimationClip<'a> {
    pub name_hash: u32,
    pub track_count: u32,
    pub name_hint: &'a [u8],
}

/// The embedded skeletal animation catalog in a PC RenderModelTemplate.
#[derive(Clone, Copy, Debug)]
pub struct AnimationClips<'a> {
    rows: &'a [u8],
}

impl<'a> AnimationClips<'a> {
    pub fn parse(resource: &Resource<'a>) -> Result<Self, GraphicsError> {
        let (descriptor, _) = model_descriptor(resource)?;
        if descriptor.len() < 0x4c {
            return Err(GraphicsError::AnimationDirectory);
        }
        let count = usize::from(u16_le(&descriptor[0x10..]));
        let offset = u32_le(&descriptor[0x48..]) as usize;
        let rows = if count == 0 {
            &[][..]
        } else {
            descriptor
                .get(offset..)
                .and_then(|bytes| bytes.get(..count * 56))
                .ok_or(GraphicsError::AnimationDirectory)?
        };
        Ok(Self { rows })
    }

    pub fn clips(&self) -> impl ExactSizeIterator<Item = AnimationClip<'a>> + use<'a> {
        self.rows
            .as_chunks::<56>()
            .0
            .iter()
            .map(|row| AnimationClip {
                name_hash: u32_le(row),
                track_count: u32_le(&row[4..]),
                name_hint: row[40..]
                    .split(|&byte| byte == 0)
                    .next()
                    .expect("first name segment"),
            })
    }
}

fn model_descriptor<'a>(
    resource: &Resource<'a>,
) -> Result<(&'a [u8], impl Iterator<Item = Chunk<'a>> + use<'a>), GraphicsError> {
    if resource.class != b"RenderModelTemplate" {
        return Err(GraphicsError::WrongClass);
    }
    let mut chunks = resource.chunks();
    let descriptor = chunks.next().ok_or(GraphicsError::MeshDescriptor)?;
    if !matches!(descriptor.tag, 0x101050 | 0x102050) {
        return Err(GraphicsError::MeshDescriptor);
    }
    Ok((descriptor.payload, chunks))
}
