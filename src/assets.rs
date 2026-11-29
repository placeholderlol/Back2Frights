//! Parsers for independently verified payload layouts in the PC Packfile.

mod files;
mod graphics;
mod hunk;
mod model;
mod texture_decode;

pub use files::{Directive, Manifest, ManifestError};
pub use graphics::{
    AnimationClip, AnimationClips, GraphicsError, MeshBuffer, MeshBuffers, MipLevel, Texture2d,
    TextureFormat, VertexElement,
};
pub use hunk::{Chunk, HunkError, HunkFile, Resource, Resources};
pub use model::{
    Attachment, DecodedVertex, DrawBatch, DrawRecord, Material, MaterialParam, MaterialParamValue,
    Model, PrimitiveType, SkinData,
};

fn u16_le(bytes: &[u8]) -> u16 {
    u16::from_le_bytes(bytes[..2].try_into().expect("two-byte field"))
}

fn u32_le(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().expect("four-byte field"))
}
