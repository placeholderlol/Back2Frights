//! Native `wgpu` 3D textured model renderer for Back2Frights PC packfile assets.

#![forbid(unsafe_code)]

pub mod renderer;
pub mod scene;

use std::io;

use back2frights_packfile::assets::{GraphicsError, HunkError};
use thiserror::Error;

pub use renderer::{
    DEFAULT_HEIGHT, DEFAULT_PITCH_DEG, DEFAULT_WIDTH, DEFAULT_YAW_DEG, render_offscreen,
    run_window, write_png,
};
pub use scene::{
    GpuVertex, HunkListing, HunkSelector, ModelSummary, SceneBatch, SceneData, SceneLoadOptions,
    SceneTexture, TextureSummary, list_hunks_from_bytes, list_hunks_from_packfile,
};

/// Errors returned while loading packfile scenes or rendering them with `wgpu`.
#[derive(Debug, Error)]
pub enum ViewerError {
    #[error("packfile error: {0}")]
    Packfile(#[from] back2frights_packfile::Error),

    #[error("hunk error: {0}")]
    Hunk(#[from] HunkError),

    #[error("graphics asset error: {0}")]
    Graphics(#[from] GraphicsError),

    #[error("I/O error: {0}")]
    Io(#[from] io::Error),

    #[error("PNG encoding error: {0}")]
    Png(#[from] png::EncodingError),

    #[error("no RenderModelTemplate with draw batches found in loaded hunk")]
    NoRenderableModel,

    #[error("model '{0}' not found in loaded hunk")]
    ModelNotFound(String),

    #[error("model '{0}' contains no renderable vertices")]
    EmptyModel(String),

    #[error("invalid render dimensions {width}x{height}")]
    InvalidDimensions { width: u32, height: u32 },

    #[error("RGBA buffer length {actual} does not match {expected} bytes for {width}x{height}")]
    PixelBufferSize {
        width: u32,
        height: u32,
        expected: usize,
        actual: usize,
    },

    #[error("no suitable GPU adapter found (tried Vulkan and primary backends)")]
    NoAdapter,

    #[error("failed to request GPU device: {0}")]
    RequestDevice(#[from] wgpu::RequestDeviceError),

    #[error("failed to map GPU readback buffer: {0}")]
    BufferMap(#[from] wgpu::BufferAsyncError),

    #[error("GPU readback channel closed unexpectedly")]
    ReadbackChannelClosed,

    #[error("window event loop error: {0}")]
    EventLoop(#[from] winit::error::EventLoopError),

    #[error("window OS error: {0}")]
    WindowOs(#[from] winit::error::OsError),

    #[error("failed to create window surface: {0}")]
    CreateSurface(#[from] wgpu::CreateSurfaceError),
}
