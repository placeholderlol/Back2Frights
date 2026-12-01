//! Explicit material and shading controls for viewer draw batches.

use std::collections::BTreeMap;

/// Controls fragment coverage and compositing. Authored modes combine texture, diffuse and vertex alpha.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum MaterialMode {
    /// Retain the viewer's default texture and diffuse alpha cutoff of 0.25.
    #[default]
    Legacy,
    /// Replace the destination color for every covered fragment.
    Opaque,
    /// Discard fragments below `threshold`, then replace the destination color.
    /// Finite thresholds are clamped to [0, 1]. Nonfinite thresholds use 0.25.
    Cutout { threshold: f32 },
    /// Composite straight alpha over the destination.
    AlphaBlend,
    /// Add source RGB scaled by its alpha.
    Additive,
    /// Composite source RGB already premultiplied by alpha over the destination.
    Premultiplied,
    /// Multiply source and destination RGB, keeping destination alpha.
    Multiply,
    /// Subtract source RGB from the destination, keeping destination alpha.
    ReverseSubtract,
}

/// Face culling with counterclockwise triangles serving as front faces.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum CullMode {
    #[default]
    None,
    Front,
    Back,
}

/// The depth comparison. [`Self::Disabled`] bypasses depth testing and writing.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DepthTest {
    #[default]
    Less,
    LessEqual,
    Always,
    Disabled,
}

/// Addressing for a texture coordinate outside [0, 1].
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum AddressMode {
    #[default]
    Repeat,
    Clamp,
    MirrorRepeat,
}

/// Minification, magnification and mip filtering.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum FilterMode {
    #[default]
    Linear,
    Nearest,
}

/// Sampling parameters for the batch's diffuse texture.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct SamplerSettings {
    pub address_u: AddressMode,
    pub address_v: AddressMode,
    pub filter: FilterMode,
}

/// Shading used by a material in the Lit display mode.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u32)]
pub enum MaterialLighting {
    #[default]
    Preview = 0,
    Unlit = 1,
    /// Dynamically lit static level geometry (only receives dynamic lights with `m_bLightsLevel == true`).
    LevelLit = 2,
}

/// Shader technique mapped from PC `.fxo` effects to the viewer's WGSL shaders.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
#[repr(u32)]
pub enum ShaderTechnique {
    #[default]
    Standard = 0,
    UvAnim = 1,
    Sky = 2,
    Specular = 3,
    WaterWii = 4,
}

/// Pipeline and shading settings for a single draw batch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaterialState {
    pub mode: MaterialMode,
    pub cull: CullMode,
    pub sampler: SamplerSettings,
    pub lighting: MaterialLighting,
    pub depth_test: DepthTest,
    /// When unspecified, write depth for legacy, opaque and cutout modes.
    pub depth_write: Option<bool>,
    /// Discard fragments when the combined texture, material and vertex alpha is zero.
    pub discard_zero_alpha: bool,
    /// Draw lower values first. Within a queue, draw solid batches first and blended batches back to front.
    pub render_order: i32,
    pub shader: ShaderTechnique,
    pub uv_scroll: [f32; 2],
    pub uv_step: [f32; 2],
    pub specular_color: [f32; 3],
    pub specular_power: f32,
    pub reflectivity: f32,
    pub secondary_texture_index: Option<usize>,
    /// Translate skybox geometry by the camera world position (`Scooby.exe` `0x4aa4a0`).
    pub sky_follow_camera: bool,
}

impl Default for MaterialState {
    fn default() -> Self {
        Self {
            mode: MaterialMode::default(),
            cull: CullMode::default(),
            sampler: SamplerSettings::default(),
            lighting: MaterialLighting::default(),
            depth_test: DepthTest::default(),
            depth_write: None,
            discard_zero_alpha: false,
            render_order: 0,
            shader: ShaderTechnique::Standard,
            uv_scroll: [0.0, 0.0],
            uv_step: [0.0, 0.0],
            specular_color: [1.0, 1.0, 1.0],
            specular_power: 3.0,
            reflectivity: 0.4,
            secondary_texture_index: None,
            sky_follow_camera: false,
        }
    }
}

impl MaterialState {
    /// Whether this material's shader produces time-varying vertex or UV output.
    pub fn is_animated(&self) -> bool {
        match self.shader {
            ShaderTechnique::WaterWii => true,
            ShaderTechnique::UvAnim | ShaderTechnique::Sky => {
                self.uv_scroll[0] != 0.0 || self.uv_scroll[1] != 0.0
            }
            ShaderTechnique::Standard | ShaderTechnique::Specular => false,
        }
    }
}

/// Material overrides keyed by zero-based index in `SceneData::batches`.
/// Batches without overrides use the default material state.
/// Overrides outside the scene's batch range are ignored.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MaterialSettings {
    pub batch_overrides: BTreeMap<usize, MaterialState>,
}

/// The fragment color shown by the viewer. Each mode uses the selected material's coverage.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u32)]
pub enum DiagnosticMode {
    #[default]
    Lit = 0,
    Unlit = 1,
    Normals = 2,
    Batches = 3,
    VertexColors = 4,
    Uv = 5,
    Depth = 6,
    MissingTextures = 7,
    Blend = 8,
}

impl DiagnosticMode {
    /// The mode's command-line spelling.
    pub fn name(self) -> &'static str {
        match self {
            Self::Lit => "lit",
            Self::Unlit => "unlit",
            Self::Normals => "normals",
            Self::Batches => "batches",
            Self::VertexColors => "vertex-colors",
            Self::Uv => "uv",
            Self::Depth => "depth",
            Self::MissingTextures => "missing-textures",
            Self::Blend => "blend",
        }
    }

    /// The next mode in the live viewer's display cycle.
    pub fn next(self) -> Self {
        match self {
            Self::Lit => Self::Unlit,
            Self::Unlit => Self::Normals,
            Self::Normals => Self::Batches,
            Self::Batches => Self::VertexColors,
            Self::VertexColors => Self::Uv,
            Self::Uv => Self::Depth,
            Self::Depth => Self::MissingTextures,
            Self::MissingTextures => Self::Blend,
            Self::Blend => Self::Lit,
        }
    }
}
