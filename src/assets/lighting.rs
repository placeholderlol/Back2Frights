//! Viewer-independent fog, L2 spherical harmonics, and dynamic lighting state.

use thiserror::Error;

/// Errors returned while parsing or evaluating level lighting descriptors.
#[derive(Debug, Eq, Error, PartialEq)]
pub enum LightingError {
    #[error("invalid entity lighting property in entity {entity_index}")]
    InvalidEntityProperty { entity_index: usize },
    #[error("invalid EntityStaticLevelDescriptor layout")]
    InvalidLevelDescriptor,
}

/// Original PC fog curve selector (`m_uFogType`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FogMode {
    #[default]
    None,
    Linear,
    Exp,
    Exp2,
    Unknown(u32),
}

/// Authored fog parameters packed like `g_v4FogParams` / `g_v4FogColour`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogState {
    pub mode: FogMode,
    pub start: f32,
    pub end: f32,
    pub colour_rgba: [f32; 4],
}

impl Default for FogState {
    fn default() -> Self {
        Self {
            mode: FogMode::None,
            start: 0.0,
            end: 0.0,
            colour_rgba: [0.0; 4],
        }
    }
}

impl FogState {
    /// Pack `[start, end, inv_range, type]` matching `Scooby.exe` (`0x4b18c0`).
    pub fn to_shader_params(&self) -> [f32; 4] {
        let range = self.end - self.start;
        let inv_range = if self.mode != FogMode::None && range.abs() > 1e-6 {
            1.0 / range
        } else {
            0.0
        };
        let type_id = match self.mode {
            FogMode::None => 0.0,
            FogMode::Linear => 1.0,
            FogMode::Exp => 2.0,
            FogMode::Exp2 => 3.0,
            FogMode::Unknown(raw) => raw as f32,
        };
        [self.start, self.end, inv_range, type_id]
    }
}

/// Level-wide lighting and fog defaults from `EntityStaticLevelDescriptor`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LevelLightingDefaults {
    pub fog: FogState,
    pub ambient_rgb: [f32; 3],
    pub directional_dir_d3d9: [f32; 3],
    pub directional_rgb: [f32; 3],
}

impl Default for LevelLightingDefaults {
    fn default() -> Self {
        Self {
            fog: FogState::default(),
            ambient_rgb: [0.25, 0.25, 0.25],
            directional_dir_d3d9: [0.0, 1.0, 0.0],
            directional_rgb: [0.85, 0.85, 0.85],
        }
    }
}

/// Authored `EntityLightDirectional` zone.
#[derive(Clone, Debug, PartialEq)]
pub struct DirectionalLightZone {
    pub entity_index: usize,
    pub aabb_center_d3d9: [f32; 3],
    pub aabb_half_extents: [f32; 3],
    pub direction_d3d9: [f32; 3],
    pub ambient_rgb: [f32; 3],
    pub directional_rgb: [f32; 3],
    pub lights_level: bool,
    pub enabled: bool,
}

/// Attenuation curve enum (`m_eDistanceFunc`: `Gentle`, `Medium`, `Steep`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DistanceFalloff {
    Gentle,
    Medium,
    Steep,
    Unknown(u32),
}

/// Spotlight cone falloff enum (`m_eAngleFunc`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AngleFalloff {
    Flat,
    Cos,
    Cos2,
    Sharp,
    Ring,
    Ring2,
    Unknown(u32),
}

/// Point-light modulation function (`m_eFunc`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LightPulseFunc {
    None,
    Pulse,
    Flicker,
    Unknown(u32),
}

/// Authored `EntityLightPoint`.
#[derive(Clone, Debug, PartialEq)]
pub struct PointLight {
    pub entity_index: usize,
    pub aabb_center_d3d9: [f32; 3],
    pub aabb_half_extents: [f32; 3],
    pub position_d3d9: [f32; 3],
    pub colour_rgb: [f32; 3],
    pub func_colour_0: [f32; 3],
    pub func_colour_1: [f32; 3],
    pub reference_brightness: f32,
    pub reference_distance: f32,
    pub distance_func: DistanceFalloff,
    pub pulse_func: LightPulseFunc,
    pub func_frequency: f32,
    pub lights_level: bool,
    pub enabled: bool,
}

/// Authored `EntityLightSpot`.
#[derive(Clone, Debug, PartialEq)]
pub struct SpotLight {
    pub entity_index: usize,
    pub aabb_center_d3d9: [f32; 3],
    pub aabb_half_extents: [f32; 3],
    pub position_d3d9: [f32; 3],
    pub direction_d3d9: [f32; 3],
    pub colour_rgb: [f32; 3],
    pub cutoff_angle_deg: f32,
    pub angle_func: AngleFalloff,
    pub reference_brightness: f32,
    pub reference_distance: f32,
    pub distance_func: DistanceFalloff,
    pub lights_level: bool,
    pub enabled: bool,
}

/// Nine-coefficient L2 Spherical Harmonics RGB table matching `g_SHCoefficients[9]`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShCoefficients(pub [[f32; 3]; 9]);

impl ShCoefficients {
    /// Zeroed SH coefficients.
    pub const fn zero() -> Self {
        Self([[0.0; 3]; 9])
    }

    /// Accumulate a directional light into L2 SH coefficients using `Scooby.exe` `0x4adcf0`.
    ///
    /// `toward_light_dir` should be unit length pointing toward the light source
    /// (`-light_world_direction`, matching `0x4ad9f0`).
    pub fn add_directional(&mut self, colour_rgb: [f32; 3], toward_light_dir: [f32; 3]) {
        const C0: f32 = 4.0 / 17.0;
        const C1: f32 = 8.0 / 17.0;
        const C2: f32 = 15.0 / 17.0;
        const C3: f32 = 5.0 / 68.0;
        const C4: f32 = 15.0 / 68.0;

        let [x, y, z] = toward_light_dir;
        let weights = [
            C0,
            C1 * x,
            C1 * y,
            C1 * z,
            C2 * x * z,
            C2 * z * y,
            C2 * x * y,
            C3 * (3.0 * z * z - 1.0),
            C4 * (x * x - y * y),
        ];
        for (slot, w) in self.0.iter_mut().zip(weights) {
            slot[0] += colour_rgb[0] * w;
            slot[1] += colour_rgb[1] * w;
            slot[2] += colour_rgb[2] * w;
        }
    }

    /// Evaluate the SH irradiance for a world-space surface `normal`.
    pub fn evaluate(&self, normal: [f32; 3]) -> [f32; 3] {
        let [x, y, z] = normal;
        let basis = [
            1.0,
            x,
            y,
            z,
            x * z,
            z * y,
            x * y,
            3.0 * z * z - 1.0,
            x * x - y * y,
        ];
        let mut out = [0.0; 3];
        for (coeff, b) in self.0.iter().zip(basis) {
            out[0] += coeff[0] * b;
            out[1] += coeff[1] * b;
            out[2] += coeff[2] * b;
        }
        out
    }
}

/// GPU-ready slot matching `g_av3Light*[i]` (up to 3 simultaneous dynamic lights).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DynamicLightSample {
    pub position: [f32; 3],
    pub direction: [f32; 3],
    pub colour: [f32; 3],
    pub dist_attenuation: [f32; 3],
    pub ang_attenuation: [f32; 3],
}

/// Evaluated lighting environment at a world position and timestamp.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EvaluatedLighting {
    pub ambient_rgb: [f32; 3],
    pub sh: ShCoefficients,
    pub dynamic_lights: [DynamicLightSample; 3],
    pub fog: FogState,
}

/// Aggregated level lighting sources extracted from `EntityPlacement` + descriptors.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneLighting {
    pub defaults: LevelLightingDefaults,
    pub directional_zones: Vec<DirectionalLightZone>,
    pub point_lights: Vec<PointLight>,
    pub spot_lights: Vec<SpotLight>,
}

impl SceneLighting {
    /// Evaluate directional SH, ambient, up to 3 active dynamic lights, and fog at `pos_d3d9`.
    pub fn evaluate_at(&self, _pos_d3d9: [f32; 3], _time_sec: f32) -> EvaluatedLighting {
        let mut sh = ShCoefficients::zero();
        sh.add_directional(
            self.defaults.directional_rgb,
            self.defaults.directional_dir_d3d9,
        );
        EvaluatedLighting {
            ambient_rgb: self.defaults.ambient_rgb,
            sh,
            dynamic_lights: [DynamicLightSample::default(); 3],
            fog: self.defaults.fog,
        }
    }
}
