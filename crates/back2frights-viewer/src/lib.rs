//! Native `wgpu` 3D textured model renderer for Back2Frights PC packfile assets.

#![forbid(unsafe_code)]

pub mod animation;
pub mod audio;
pub mod collision;
pub mod cutscene;
pub mod inspect;
pub mod material;
mod pc_material;
pub mod regions;
pub mod renderer;
pub mod scene;
pub mod skewing;

use std::io;

use back2frights_packfile::assets::{
    AnimationError, AudioError, CollisionError, CutsceneError, DataTableError, GraphicsError,
    HunkError, LightingError, ManifestResolveError, PlacementError, RegionError,
};
use thiserror::Error;

pub use renderer::{
    Camera, CameraMode, CameraOptions, CollisionRenderMode, DEFAULT_HEIGHT, DEFAULT_PITCH_DEG,
    DEFAULT_WIDTH, DEFAULT_YAW_DEG, angles_from_forward, forward_from_angles, render_offscreen,
    render_offscreen_with_options, right_from_forward, run_window, run_window_with_options,
    write_png,
};
pub use scene::{
    GpuVertex, HunkListing, HunkSelector, IDENTITY_TRANSFORM, LevelLoadOptions, LevelLoadStats,
    ModelInstance, ModelSummary, SceneBatch, SceneData, SceneLoadOptions, SceneSource,
    SceneTexture, TextureSummary, collect_textures, list_hunks_from_bytes,
    list_hunks_from_packfile, list_sources_from_packfile,
};

/// Errors returned while loading packfile scenes or rendering them with `wgpu`.
#[derive(Debug, Error)]
pub enum ViewerError {
    #[error("packfile error: {0}")]
    Packfile(#[from] back2frights_packfile::Error),

    #[error("manifest resolution error: {0}")]
    ManifestResolve(#[from] ManifestResolveError),

    #[error("hunk error: {0}")]
    Hunk(#[from] HunkError),

    #[error("entity placement error: {0}")]
    Placement(#[from] PlacementError),

    #[error("graphics asset error: {0}")]
    Graphics(#[from] GraphicsError),

    #[error("region error: {0}")]
    Region(#[from] RegionError),

    #[error("lighting error: {0}")]
    Lighting(#[from] LightingError),

    #[error("animation error: {0}")]
    Animation(#[from] AnimationError),

    #[error("collision error: {0}")]
    Collision(#[from] CollisionError),
    #[error("data table error: {0}")]
    DataTable(#[from] DataTableError),
    #[error("audio error: {0}")]
    Audio(#[from] AudioError),
    #[error("cutscene error: {0}")]
    Cutscene(#[from] CutsceneError),

    #[error("I/O error: {0}")]
    Io(#[from] io::Error),

    #[error("PNG encoding error: {0}")]
    Png(#[from] png::EncodingError),

    #[error("no RenderModelTemplate with draw batches found in loaded hunk")]
    NoRenderableModel,

    #[error("no static region terrain or placed models found in level scene")]
    NoRenderableLevel,

    #[error("unknown region '{0}' (available regions: {1:?})")]
    UnknownRegion(String, Vec<String>),

    #[error("model '{0}' not found in loaded hunk")]
    ModelNotFound(String),

    #[error("animation clip '{clip}' not found on model '{model}'")]
    ClipNotFound { clip: String, model: String },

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
