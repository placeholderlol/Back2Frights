//! Viewer-independent fog, L2 spherical harmonics, and dynamic lighting state.

use std::f32::consts::PI;

use thiserror::Error;

use super::{EntityPlacement, EntityProperty, PropertyValue, Resource, u32_le};

const CLASS_LIGHT_DIRECTIONAL: u32 = 5;
const CLASS_LIGHT_POINT: u32 = 6;
const CLASS_LIGHT_SPOT: u32 = 7;
const CLASS_STATIC_LEVEL_DESCRIPTOR: u32 = 166;

const ENTITY_TEMPLATE_TAG: u32 = 0x041008;
const ENTITY_TEMPLATE_RELOC_TAG: u32 = 0x040002;
const ENTITY_TEMPLATE_HEADER_MIN: usize = 0x50;
const ENTITY_TEMPLATE_CLASS_RECORD_SIZE: usize = 32;
const ENTITY_TEMPLATE_PROP_RECORD_SIZE: usize = 20;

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

impl FogMode {
    /// Convert a raw serialized `m_uFogType` enum value into [`FogMode`].
    pub fn from_raw(raw: u32) -> Self {
        match raw & 0xffff {
            0 => Self::None,
            1 => Self::Linear,
            2 => Self::Exp,
            3 => Self::Exp2,
            other => Self::Unknown(other),
        }
    }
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
    /// Build a [`FogState`] from an authored `m_v4FogColourARGB` `[a, r, g, b]` tuple.
    pub fn from_argb(mode: FogMode, start: f32, end: f32, argb: [f32; 4]) -> Self {
        Self {
            mode,
            start,
            end,
            colour_rgba: [argb[1], argb[2], argb[3], argb[0]],
        }
    }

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
            directional_dir_d3d9: [0.0, -1.0, 0.0],
            directional_rgb: [0.85, 0.85, 0.85],
        }
    }
}

/// Per-level `_Skewing` animated prop parameters from `EntityStaticLevelDescriptor`
/// (`m_fSkewAmplitude`, `m_fSkewSpeedMultiplier`, `m_fSkewAmplitudeTree`,
/// `m_fSkewSpeedMultiplierTree` at class `166` members `36..=39`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkewParams {
    pub amplitude: f32,
    pub speed: f32,
    pub tree_amplitude: f32,
    pub tree_speed: f32,
}

impl Default for SkewParams {
    fn default() -> Self {
        Self {
            amplitude: 0.2,
            speed: 0.6,
            tree_amplitude: 0.2,
            tree_speed: 0.4,
        }
    }
}

/// Authored `EntityStaticLevelDescriptor` record extracted from `EntityTemplate`.
#[derive(Clone, Debug, PartialEq)]
pub struct LevelDescriptorEntry {
    pub level_name: Option<String>,
    pub hunk_filename: Option<String>,
    pub placement_filename: Option<String>,
    pub sky_model_name: Option<String>,
    pub skew: SkewParams,
    pub defaults: LevelLightingDefaults,
}

impl LevelDescriptorEntry {
    /// Return whether any of this descriptor's level identifiers match `query`.
    pub fn matches_level(&self, query: &str) -> bool {
        let norm_query = normalize_level_key(query);
        if norm_query.is_empty() {
            return false;
        }
        [
            self.placement_filename.as_deref(),
            self.hunk_filename.as_deref(),
            self.level_name.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|candidate| {
            let norm_candidate = normalize_level_key(candidate);
            !norm_candidate.is_empty() && norm_candidate == norm_query
        })
    }
}

impl LevelLightingDefaults {
    /// Parse all `EntityStaticLevelDescriptor` (`class 166`) entries from an
    /// `EntityTemplate` hunk resource (`pc/hunkfiles/entitytemplate.hnk`).
    pub fn parse_entity_template_entries(
        resource: &Resource<'_>,
    ) -> Result<Vec<LevelDescriptorEntry>, LightingError> {
        if resource.class != b"EntityTemplate" {
            return Err(LightingError::InvalidLevelDescriptor);
        }
        let mut chunks = resource.chunks();
        let primary = chunks.next().ok_or(LightingError::InvalidLevelDescriptor)?;
        if primary.tag != ENTITY_TEMPLATE_TAG {
            return Err(LightingError::InvalidLevelDescriptor);
        }
        if let Some(extra) = chunks.next()
            && (extra.tag != ENTITY_TEMPLATE_RELOC_TAG || chunks.next().is_some())
        {
            return Err(LightingError::InvalidLevelDescriptor);
        }

        parse_entity_template_payload(primary.payload)
    }

    /// Look up the level lighting defaults for `level_name` (or hunk/placement stem)
    /// inside an `EntityTemplate` hunk resource.
    pub fn from_entity_template(
        resource: &Resource<'_>,
        level_name: &str,
    ) -> Result<Option<Self>, LightingError> {
        let entries = Self::parse_entity_template_entries(resource)?;
        Ok(entries
            .into_iter()
            .find(|entry| entry.matches_level(level_name))
            .map(|entry| entry.defaults))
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

impl DistanceFalloff {
    /// Convert a raw serialized `m_eDistanceFunc` enum value.
    pub fn from_raw(raw: u32) -> Self {
        match raw & 0xffff {
            0 => Self::Gentle,
            1 => Self::Medium,
            2 => Self::Steep,
            other => Self::Unknown(other),
        }
    }

    /// Compute polynomial attenuation coefficients `[a0, a1, a2]` matching `Scooby.exe` (`0x4b5f40`).
    ///
    /// Shader evaluation computes `1.0 / (a0 + a1 * d + a2 * d * d)` so at `d = ref_distance`
    /// the attenuation factor equals `clamp(ref_brightness, 1e-5, 0.99999)`.
    pub fn coefficients(self, ref_distance: f32, ref_brightness: f32) -> [f32; 3] {
        let b = ref_brightness.clamp(1e-5, 0.99999);
        if !ref_distance.is_finite() || ref_distance <= 0.0 || b <= 0.0 || b >= 1.0 {
            return [1.0, 0.0, 0.0];
        }
        let inv_ratio = (1.0 - b) / b;
        match self {
            Self::Gentle => [1.0, inv_ratio / ref_distance, 0.0],
            Self::Medium => [
                1.0,
                0.5 * inv_ratio / ref_distance,
                0.5 * inv_ratio / (ref_distance * ref_distance),
            ],
            Self::Steep => [1.0, 0.0, inv_ratio / (ref_distance * ref_distance)],
            Self::Unknown(_) => [1.0, 0.0, 0.0],
        }
    }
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

impl AngleFalloff {
    /// Convert a raw serialized `m_eAngleFunc` enum value.
    pub fn from_raw(raw: u32) -> Self {
        match raw & 0xffff {
            0 => Self::Flat,
            1 => Self::Cos,
            2 => Self::Cos2,
            3 => Self::Sharp,
            4 => Self::Ring,
            5 => Self::Ring2,
            other => Self::Unknown(other),
        }
    }

    /// Compute spotlight angular attenuation coefficients `[c0, c1, c2]` matching `Scooby.exe` (`0x4b6170`).
    ///
    /// Shader evaluation computes `max(c0 + c1 * u + c2 * u * u, 0.0)` where
    /// `u = dot(spot_dir, normalize(world_pos - spot_pos))`.
    pub fn coefficients(self, cutoff_angle_deg: f32) -> [f32; 3] {
        if !cutoff_angle_deg.is_finite() || cutoff_angle_deg <= 0.0 || cutoff_angle_deg >= 90.0 {
            return [1.0, 0.0, 0.0];
        }
        let c = (cutoff_angle_deg * (PI / 180.0)).cos();
        let one_minus_c = 1.0 - c;
        if one_minus_c.abs() <= 1e-6 {
            return [1.0, 0.0, 0.0];
        }
        let inv = 1.0 / one_minus_c;
        let inv2 = inv * inv;
        match self {
            Self::Flat => [-1000.0 * c, 1000.0, 0.0],
            Self::Cos => [-c * inv, inv, 0.0],
            Self::Cos2 => [0.0, -c * inv, inv],
            Self::Sharp => [c * (c - 2.0) * inv2, 2.0 * inv2, -inv2],
            Self::Ring => [-4.0 * c * inv2, 4.0 * (c + 1.0) * inv2, -4.0 * inv2],
            Self::Ring2 => [1.0 - 2.0 * c * c * inv2, 4.0 * c * inv2, -2.0 * inv2],
            Self::Unknown(_) => [1.0, 0.0, 0.0],
        }
    }
}

/// Point-light modulation function (`m_eFunc`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LightPulseFunc {
    None,
    Pulse,
    Flicker,
    Unknown(u32),
}

impl LightPulseFunc {
    /// Convert a raw serialized `m_eFunc` enum value.
    pub fn from_raw(raw: u32) -> Self {
        match raw & 0xffff {
            0 => Self::None,
            1 => Self::Pulse,
            2 => Self::Flicker,
            other => Self::Unknown(other),
        }
    }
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

impl PointLight {
    /// Evaluate time-modulated point light colour (`None`, `Pulse`, or `Flicker`)
    /// matching `Scooby.exe` (`0x47e970` / `0x47eab0`).
    pub fn evaluate_colour(&self, time_sec: f32) -> [f32; 3] {
        let t_sec = if time_sec.is_finite() {
            time_sec.max(0.0)
        } else {
            0.0
        };
        match self.pulse_func {
            LightPulseFunc::None | LightPulseFunc::Unknown(_) => self.colour_rgb,
            LightPulseFunc::Pulse => {
                let freq = self.func_frequency;
                if !freq.is_finite() || freq <= 0.0 {
                    return self.func_colour_0;
                }
                // `0x47e970`: ping-pong blend weight across [0, 1] at `freq` cycles/sec.
                let phase = (t_sec * freq).rem_euclid(2.0);
                let blend = if phase <= 1.0 { phase } else { 2.0 - phase };
                lerp3(self.func_colour_0, self.func_colour_1, blend)
            }
            LightPulseFunc::Flicker => {
                // `0x47eab0`: switches between `func_colour_0` and `func_colour_1` at random
                // sub-second intervals capped by `m_fFuncFrequency`.
                let period = if self.func_frequency.is_finite() && self.func_frequency > 0.0 {
                    self.func_frequency.clamp(1.0 / 30.0, 2.0)
                } else {
                    0.2
                };
                let step = (t_sec / period).floor() as u32;
                let seed = (self.entity_index as u32)
                    .wrapping_mul(0x9e37_79b9)
                    .wrapping_add(step.wrapping_mul(0x85eb_ca6b));
                let mixed = hash_u32(seed);
                if mixed & 1 == 0 {
                    self.func_colour_0
                } else {
                    self.func_colour_1
                }
            }
        }
    }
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

/// GPU-ready slot matching `g_av3Light*[i]` with its authored AABB bounds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DynamicLightSample {
    pub position: [f32; 3],
    pub direction: [f32; 3],
    pub colour: [f32; 3],
    pub dist_attenuation: [f32; 3],
    pub ang_attenuation: [f32; 3],
    pub aabb_center: [f32; 3],
    pub aabb_half_extents: [f32; 3],
    pub lights_level: bool,
}

/// Evaluated lighting environment at a world position and timestamp.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EvaluatedLighting {
    pub ambient_rgb: [f32; 3],
    pub directional_toward_light: [f32; 3],
    pub sh: ShCoefficients,
    pub dynamic_lights: [DynamicLightSample; 3],
    pub fog: FogState,
}

impl Default for EvaluatedLighting {
    fn default() -> Self {
        Self {
            ambient_rgb: [0.0; 3],
            directional_toward_light: [0.0, 1.0, 0.0],
            sh: ShCoefficients::zero(),
            dynamic_lights: [DynamicLightSample::default(); 3],
            fog: FogState::default(),
        }
    }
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
    /// Extract directional zones, point lights, and spot lights from a parsed `EntityPlacement`.
    pub fn from_placements(
        placements: &EntityPlacement<'_>,
        defaults: LevelLightingDefaults,
    ) -> Result<Self, LightingError> {
        let mut directional_zones = Vec::new();
        let mut point_lights = Vec::new();
        let mut spot_lights = Vec::new();

        for entity in placements.entities() {
            let aabb_center_d3d9 = entity
                .d3d9_world_transform()
                .map(|m| [m[12], m[13], m[14]])
                .unwrap_or([0.0; 3]);

            match entity.class_index {
                CLASS_LIGHT_DIRECTIONAL => {
                    directional_zones.push(extract_directional_zone(
                        entity.index,
                        aabb_center_d3d9,
                        &entity.properties,
                    )?);
                }
                CLASS_LIGHT_POINT => {
                    point_lights.push(extract_point_light(
                        entity.index,
                        aabb_center_d3d9,
                        &entity.properties,
                    )?);
                }
                CLASS_LIGHT_SPOT => {
                    spot_lights.push(extract_spot_light(
                        entity.index,
                        aabb_center_d3d9,
                        &entity.properties,
                    )?);
                }
                _ => {}
            }
        }

        Ok(Self {
            defaults,
            directional_zones,
            point_lights,
            spot_lights,
        })
    }

    /// Evaluate directional SH, ambient, up to 3 active dynamic lights, and fog at `pos_d3d9`.
    pub fn evaluate_at(&self, pos_d3d9: [f32; 3], time_sec: f32) -> EvaluatedLighting {
        let (ambient_rgb, dir_d3d9, dir_rgb) = self.evaluate_directional(pos_d3d9);
        let toward_light =
            normalize_or_default([-dir_d3d9[0], -dir_d3d9[1], -dir_d3d9[2]], [0.0, 1.0, 0.0]);

        let mut sh = ShCoefficients::zero();
        sh.add_directional(dir_rgb, toward_light);

        let dynamic_lights = self.evaluate_dynamic_lights(pos_d3d9, time_sec);

        EvaluatedLighting {
            ambient_rgb,
            directional_toward_light: toward_light,
            sh,
            dynamic_lights,
            fog: self.defaults.fog,
        }
    }

    fn evaluate_directional(&self, pos_d3d9: [f32; 3]) -> ([f32; 3], [f32; 3], [f32; 3]) {
        let mut matches: Vec<(f32, &DirectionalLightZone)> = self
            .directional_zones
            .iter()
            .filter(|zone| {
                zone.enabled
                    && aabb_contains(pos_d3d9, zone.aabb_center_d3d9, zone.aabb_half_extents)
            })
            .map(|zone| (dist_sq(pos_d3d9, zone.aabb_center_d3d9), zone))
            .collect();

        if matches.is_empty() {
            return (
                self.defaults.ambient_rgb,
                normalize_or_default(self.defaults.directional_dir_d3d9, [0.0, -1.0, 0.0]),
                self.defaults.directional_rgb,
            );
        }

        matches.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| a.1.entity_index.cmp(&b.1.entity_index))
        });

        let z0 = matches[0].1;
        let dir0 = normalize_or_default(z0.direction_d3d9, [0.0, -1.0, 0.0]);
        if matches.len() == 1 {
            return (z0.ambient_rgb, dir0, z0.directional_rgb);
        }

        // `Scooby.exe` `0x4b6a30`: blends two overlapping directional light zones 50/50 for colour
        // and `0.9 * dir0 + 0.1 * dir1` (normalized) for direction.
        let z1 = matches[1].1;
        let dir1 = normalize_or_default(z1.direction_d3d9, [0.0, -1.0, 0.0]);
        let ambient = lerp3(z0.ambient_rgb, z1.ambient_rgb, 0.5);
        let directional_rgb = lerp3(z0.directional_rgb, z1.directional_rgb, 0.5);
        let blended_dir = normalize_or_default(
            [
                dir0[0] * 0.9 + dir1[0] * 0.1,
                dir0[1] * 0.9 + dir1[1] * 0.1,
                dir0[2] * 0.9 + dir1[2] * 0.1,
            ],
            dir0,
        );
        (ambient, blended_dir, directional_rgb)
    }

    fn evaluate_dynamic_lights(
        &self,
        pos_d3d9: [f32; 3],
        time_sec: f32,
    ) -> [DynamicLightSample; 3] {
        struct RankedLight {
            strength: f32,
            entity_index: usize,
            sample: DynamicLightSample,
        }

        let mut candidates = Vec::new();

        for light in &self.point_lights {
            if !light.enabled
                || !aabb_contains(pos_d3d9, light.aabb_center_d3d9, light.aabb_half_extents)
            {
                continue;
            }
            let colour = light.evaluate_colour(time_sec);
            let peak = max3(colour);
            if peak <= 0.0 {
                continue;
            }
            let dist_att = light
                .distance_func
                .coefficients(light.reference_distance, light.reference_brightness);
            let d = dist_sq(pos_d3d9, light.position_d3d9).sqrt();
            let denom = (dist_att[0] + dist_att[1] * d + dist_att[2] * d * d).max(1e-4);
            let strength = peak / denom;
            candidates.push(RankedLight {
                strength,
                entity_index: light.entity_index,
                sample: DynamicLightSample {
                    position: light.position_d3d9,
                    direction: [1.0, 0.0, 0.0],
                    colour,
                    dist_attenuation: dist_att,
                    ang_attenuation: [1.0, 0.0, 0.0],
                    aabb_center: light.aabb_center_d3d9,
                    aabb_half_extents: light.aabb_half_extents,
                    lights_level: light.lights_level,
                },
            });
        }

        for spot in &self.spot_lights {
            if !spot.enabled
                || !aabb_contains(pos_d3d9, spot.aabb_center_d3d9, spot.aabb_half_extents)
            {
                continue;
            }
            let peak = max3(spot.colour_rgb);
            if peak <= 0.0 {
                continue;
            }
            let dist_att = spot
                .distance_func
                .coefficients(spot.reference_distance, spot.reference_brightness);
            let ang_att = spot.angle_func.coefficients(spot.cutoff_angle_deg);
            let dir = normalize_or_default(spot.direction_d3d9, [0.0, -1.0, 0.0]);
            let delta = [
                pos_d3d9[0] - spot.position_d3d9[0],
                pos_d3d9[1] - spot.position_d3d9[1],
                pos_d3d9[2] - spot.position_d3d9[2],
            ];
            let d = (delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2]).sqrt();
            let denom = (dist_att[0] + dist_att[1] * d + dist_att[2] * d * d).max(1e-4);
            let ang_factor = if d > 1e-4 {
                let l_out = [delta[0] / d, delta[1] / d, delta[2] / d];
                let cos_theta = dir[0] * l_out[0] + dir[1] * l_out[1] + dir[2] * l_out[2];
                (ang_att[0] + ang_att[1] * cos_theta + ang_att[2] * cos_theta * cos_theta).max(0.0)
            } else {
                1.0
            };
            let strength = (peak / denom) * ang_factor;
            candidates.push(RankedLight {
                strength,
                entity_index: spot.entity_index,
                sample: DynamicLightSample {
                    position: spot.position_d3d9,
                    direction: dir,
                    colour: spot.colour_rgb,
                    dist_attenuation: dist_att,
                    ang_attenuation: ang_att,
                    aabb_center: spot.aabb_center_d3d9,
                    aabb_half_extents: spot.aabb_half_extents,
                    lights_level: spot.lights_level,
                },
            });
        }

        candidates.sort_by(|a, b| {
            b.strength
                .total_cmp(&a.strength)
                .then_with(|| a.entity_index.cmp(&b.entity_index))
        });

        let mut out = [DynamicLightSample::default(); 3];
        for (dst, src) in out.iter_mut().zip(candidates.into_iter().take(3)) {
            *dst = src.sample;
        }
        out
    }

    /// Collect up to `max_lights` enabled dynamic lights (point + spot) sorted by squared
    /// distance from `ref_pos_d3d9` to each light's AABB, preserving each light's authored AABB
    /// for per-fragment/per-object gating in the shader.
    pub fn collect_dynamic_lights(
        &self,
        ref_pos_d3d9: [f32; 3],
        time_sec: f32,
        max_lights: usize,
    ) -> Vec<DynamicLightSample> {
        let mut candidates: Vec<(f32, usize, DynamicLightSample)> = Vec::new();

        for light in &self.point_lights {
            if !light.enabled {
                continue;
            }
            let colour = light.evaluate_colour(time_sec);
            if max3(colour) <= 0.0 {
                continue;
            }
            let dist_att = light
                .distance_func
                .coefficients(light.reference_distance, light.reference_brightness);
            let d2 = aabb_dist_sq(
                ref_pos_d3d9,
                light.aabb_center_d3d9,
                light.aabb_half_extents,
            );
            candidates.push((
                d2,
                light.entity_index,
                DynamicLightSample {
                    position: light.position_d3d9,
                    direction: [1.0, 0.0, 0.0],
                    colour,
                    dist_attenuation: dist_att,
                    ang_attenuation: [1.0, 0.0, 0.0],
                    aabb_center: light.aabb_center_d3d9,
                    aabb_half_extents: light.aabb_half_extents,
                    lights_level: light.lights_level,
                },
            ));
        }

        for spot in &self.spot_lights {
            if !spot.enabled || max3(spot.colour_rgb) <= 0.0 {
                continue;
            }
            let dist_att = spot
                .distance_func
                .coefficients(spot.reference_distance, spot.reference_brightness);
            let ang_att = spot.angle_func.coefficients(spot.cutoff_angle_deg);
            let dir = normalize_or_default(spot.direction_d3d9, [0.0, -1.0, 0.0]);
            let d2 = aabb_dist_sq(ref_pos_d3d9, spot.aabb_center_d3d9, spot.aabb_half_extents);
            candidates.push((
                d2,
                spot.entity_index,
                DynamicLightSample {
                    position: spot.position_d3d9,
                    direction: dir,
                    colour: spot.colour_rgb,
                    dist_attenuation: dist_att,
                    ang_attenuation: ang_att,
                    aabb_center: spot.aabb_center_d3d9,
                    aabb_half_extents: spot.aabb_half_extents,
                    lights_level: spot.lights_level,
                },
            ));
        }

        candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        candidates
            .into_iter()
            .take(max_lights)
            .map(|(_, _, s)| s)
            .collect()
    }

    /// Collect up to `max_zones` enabled directional light zones sorted by squared distance
    /// from `ref_pos_d3d9` to each zone's AABB for per-fragment evaluation in the shader.
    pub fn collect_directional_zones(
        &self,
        ref_pos_d3d9: [f32; 3],
        max_zones: usize,
    ) -> Vec<&DirectionalLightZone> {
        let mut zones: Vec<(f32, usize, &DirectionalLightZone)> = self
            .directional_zones
            .iter()
            .filter(|z| z.enabled)
            .map(|z| {
                (
                    aabb_dist_sq(ref_pos_d3d9, z.aabb_center_d3d9, z.aabb_half_extents),
                    z.entity_index,
                    z,
                )
            })
            .collect();
        zones.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        zones
            .into_iter()
            .take(max_zones)
            .map(|(_, _, z)| z)
            .collect()
    }
}

fn extract_directional_zone(
    entity_index: usize,
    aabb_center_d3d9: [f32; 3],
    properties: &[EntityProperty<'_>],
) -> Result<DirectionalLightZone, LightingError> {
    let mut zone = DirectionalLightZone {
        entity_index,
        aabb_center_d3d9,
        aabb_half_extents: [1.0, 1.0, 1.0],
        direction_d3d9: [0.0, -1.0, 0.0],
        ambient_rgb: [0.0; 3],
        directional_rgb: [1.0, 1.0, 1.0],
        lights_level: false,
        enabled: true,
    };

    for prop in properties {
        if prop.owner_class_index != CLASS_LIGHT_DIRECTIONAL as i32 {
            continue;
        }
        match prop.member_index {
            0 => {
                if let Some(v) = expect_opt_vec3(entity_index, &prop.value)? {
                    zone.aabb_half_extents = [v[0].abs(), v[1].abs(), v[2].abs()];
                }
            }
            1 => {
                if let Some(v) = expect_opt_vec3(entity_index, &prop.value)? {
                    zone.direction_d3d9 =
                        normalize_or_default([-v[0], v[1], v[2]], [0.0, -1.0, 0.0]);
                }
            }
            2 => {
                if let Some(v) = expect_opt_vec3(entity_index, &prop.value)? {
                    zone.ambient_rgb = v;
                }
            }
            3 => {
                if let Some(v) = expect_opt_vec3(entity_index, &prop.value)? {
                    zone.directional_rgb = v;
                }
            }
            4 => zone.lights_level = expect_bool(entity_index, &prop.value)?,
            5 => zone.enabled = expect_bool(entity_index, &prop.value)?,
            _ => {}
        }
    }

    Ok(zone)
}

fn extract_point_light(
    entity_index: usize,
    aabb_center_d3d9: [f32; 3],
    properties: &[EntityProperty<'_>],
) -> Result<PointLight, LightingError> {
    let mut light = PointLight {
        entity_index,
        aabb_center_d3d9,
        aabb_half_extents: [1.0, 1.0, 1.0],
        position_d3d9: aabb_center_d3d9,
        colour_rgb: [1.0, 1.0, 1.0],
        func_colour_0: [1.0, 0.0, 0.0],
        func_colour_1: [0.0, 1.0, 0.0],
        reference_brightness: 0.9,
        reference_distance: 1.0,
        distance_func: DistanceFalloff::Medium,
        pulse_func: LightPulseFunc::None,
        func_frequency: 0.2,
        lights_level: false,
        enabled: true,
    };

    for prop in properties {
        if prop.owner_class_index != CLASS_LIGHT_POINT as i32 {
            continue;
        }
        match prop.member_index {
            0 => {
                if let Some(v) = expect_opt_vec3(entity_index, &prop.value)? {
                    light.aabb_half_extents = [v[0].abs(), v[1].abs(), v[2].abs()];
                }
            }
            1 => {
                if let Some(v) = expect_opt_vec3(entity_index, &prop.value)? {
                    light.colour_rgb = v;
                }
            }
            2 => {
                if let Some(v) = expect_opt_vec3(entity_index, &prop.value)? {
                    light.position_d3d9 = [-v[0], v[1], v[2]];
                }
            }
            3 => light.lights_level = expect_bool(entity_index, &prop.value)?,
            5 => light.enabled = expect_bool(entity_index, &prop.value)?,
            6 => light.reference_brightness = expect_f32(entity_index, &prop.value)?,
            7 => light.reference_distance = expect_f32(entity_index, &prop.value)?,
            8 => {
                light.distance_func =
                    DistanceFalloff::from_raw(expect_enum(entity_index, &prop.value)?)
            }
            11 => {
                if let Some(v) = expect_opt_vec3(entity_index, &prop.value)? {
                    light.func_colour_0 = v;
                }
            }
            12 => {
                if let Some(v) = expect_opt_vec3(entity_index, &prop.value)? {
                    light.func_colour_1 = v;
                }
            }
            13 => {
                light.pulse_func = LightPulseFunc::from_raw(expect_enum(entity_index, &prop.value)?)
            }
            14 => light.func_frequency = expect_f32(entity_index, &prop.value)?,
            _ => {}
        }
    }

    Ok(light)
}

fn extract_spot_light(
    entity_index: usize,
    aabb_center_d3d9: [f32; 3],
    properties: &[EntityProperty<'_>],
) -> Result<SpotLight, LightingError> {
    let mut spot = SpotLight {
        entity_index,
        aabb_center_d3d9,
        aabb_half_extents: [1.0, 1.0, 1.0],
        position_d3d9: aabb_center_d3d9,
        direction_d3d9: [0.0, -1.0, 0.0],
        colour_rgb: [1.0, 1.0, 1.0],
        cutoff_angle_deg: 25.0,
        angle_func: AngleFalloff::Flat,
        reference_brightness: 0.9,
        reference_distance: 1.0,
        distance_func: DistanceFalloff::Medium,
        lights_level: false,
        enabled: true,
    };

    for prop in properties {
        if prop.owner_class_index != CLASS_LIGHT_SPOT as i32 {
            continue;
        }
        match prop.member_index {
            0 => {
                if let Some(v) = expect_opt_vec3(entity_index, &prop.value)? {
                    spot.colour_rgb = v;
                }
            }
            1 => {
                if let Some(v) = expect_opt_vec3(entity_index, &prop.value)? {
                    spot.aabb_half_extents = [v[0].abs(), v[1].abs(), v[2].abs()];
                }
            }
            2 => {
                if let Some(v) = expect_opt_vec3(entity_index, &prop.value)? {
                    spot.direction_d3d9 =
                        normalize_or_default([-v[0], v[1], v[2]], [0.0, -1.0, 0.0]);
                }
            }
            3 => {
                if let Some(v) = expect_opt_vec3(entity_index, &prop.value)? {
                    spot.position_d3d9 = [-v[0], v[1], v[2]];
                }
            }
            4 => spot.lights_level = expect_bool(entity_index, &prop.value)?,
            5 => spot.enabled = expect_bool(entity_index, &prop.value)?,
            6 => spot.cutoff_angle_deg = expect_f32(entity_index, &prop.value)?,
            7 => spot.angle_func = AngleFalloff::from_raw(expect_enum(entity_index, &prop.value)?),
            8 => spot.reference_brightness = expect_f32(entity_index, &prop.value)?,
            9 => spot.reference_distance = expect_f32(entity_index, &prop.value)?,
            10 => {
                spot.distance_func =
                    DistanceFalloff::from_raw(expect_enum(entity_index, &prop.value)?)
            }
            _ => {}
        }
    }

    Ok(spot)
}

fn parse_entity_template_payload(data: &[u8]) -> Result<Vec<LevelDescriptorEntry>, LightingError> {
    if data.len() < ENTITY_TEMPLATE_HEADER_MIN {
        return Err(LightingError::InvalidLevelDescriptor);
    }
    let class_count = u32_le(&data[0x00..]) as usize;
    let classes_off = u32_le(&data[0x04..]) as usize;
    let vec3_pool_off = u32_le(&data[0x38..]) as usize;
    let vec4_pool_off = u32_le(&data[0x3c..]) as usize;
    let templates_off = u32_le(&data[0x44..]) as usize;
    let strings_off = u32_le(&data[0x48..]) as usize;

    let class_idx = CLASS_STATIC_LEVEL_DESCRIPTOR as usize;
    if class_count <= class_idx || classes_off >= data.len() || templates_off >= data.len() {
        return Err(LightingError::InvalidLevelDescriptor);
    }
    let class_rec_off = classes_off
        .checked_add(class_idx * ENTITY_TEMPLATE_CLASS_RECORD_SIZE)
        .filter(|&off| off + ENTITY_TEMPLATE_CLASS_RECORD_SIZE <= data.len())
        .ok_or(LightingError::InvalidLevelDescriptor)?;
    let default_props_off = u32_le(&data[class_rec_off + 0x04..]) as usize;

    let mut base_defaults = LevelLightingDefaults::default();
    let mut base_skew = SkewParams::default();
    let mut base_sky = None;
    if default_props_off != 0 {
        apply_descriptor_props(
            data,
            default_props_off,
            vec3_pool_off,
            vec4_pool_off,
            strings_off,
            &mut base_defaults,
            &mut base_skew,
            &mut None,
            &mut None,
            &mut None,
            &mut base_sky,
        )?;
    }

    let mut entries = Vec::new();
    let mut table_end = data.len();
    let mut pos = templates_off;
    while pos < table_end && pos + 8 <= data.len() {
        let prop_list_off = u32_le(&data[pos..]) as usize;
        let cls = u32_le(&data[pos + 4..]) as usize;
        if cls >= class_count {
            break;
        }
        if prop_list_off != 0 {
            if prop_list_off < templates_off + 8 || prop_list_off >= data.len() {
                break;
            }
            table_end = table_end.min(prop_list_off);
            if cls == class_idx {
                let mut defaults = base_defaults;
                let mut skew = base_skew;
                let mut level_name = None;
                let mut hunk_filename = None;
                let mut placement_filename = None;
                let mut sky_model_name = base_sky.clone();
                apply_descriptor_props(
                    data,
                    prop_list_off,
                    vec3_pool_off,
                    vec4_pool_off,
                    strings_off,
                    &mut defaults,
                    &mut skew,
                    &mut level_name,
                    &mut hunk_filename,
                    &mut placement_filename,
                    &mut sky_model_name,
                )?;
                entries.push(LevelDescriptorEntry {
                    level_name,
                    hunk_filename,
                    placement_filename,
                    sky_model_name,
                    skew,
                    defaults,
                });
            }
        }
        pos += 8;
    }

    Ok(entries)
}

#[allow(clippy::too_many_arguments)]
fn apply_descriptor_props(
    data: &[u8],
    prop_list_off: usize,
    vec3_pool_off: usize,
    vec4_pool_off: usize,
    strings_off: usize,
    defaults: &mut LevelLightingDefaults,
    skew: &mut SkewParams,
    level_name: &mut Option<String>,
    hunk_filename: &mut Option<String>,
    placement_filename: &mut Option<String>,
    sky_model_name: &mut Option<String>,
) -> Result<(), LightingError> {
    let hdr = data
        .get(prop_list_off..)
        .and_then(|s| s.get(..8))
        .ok_or(LightingError::InvalidLevelDescriptor)?;
    let count = u32_le(&hdr[0..]) as usize;
    let arr_off = u32_le(&hdr[4..]) as usize;
    if count == 0 {
        return Ok(());
    }
    let byte_len = count
        .checked_mul(ENTITY_TEMPLATE_PROP_RECORD_SIZE)
        .ok_or(LightingError::InvalidLevelDescriptor)?;
    let props = data
        .get(arr_off..)
        .and_then(|s| s.get(..byte_len))
        .ok_or(LightingError::InvalidLevelDescriptor)?;

    for rec in props.as_chunks::<ENTITY_TEMPLATE_PROP_RECORD_SIZE>().0 {
        let prop_type = u32_le(&rec[4..]);
        let raw_val = u32_le(&rec[8..]);
        let owner = i32::from_le_bytes(rec[12..16].try_into().expect("four-byte field"));
        let member = i32::from_le_bytes(rec[16..20].try_into().expect("four-byte field"));
        if owner != CLASS_STATIC_LEVEL_DESCRIPTOR as i32 {
            continue;
        }
        match member {
            0 if prop_type == 15 || prop_type == 16 => {
                defaults.fog.mode = FogMode::from_raw(raw_val);
            }
            4 if prop_type == 11 => {
                *level_name = read_pool_cstr(data, strings_off, raw_val)?;
            }
            5 if prop_type == 11 => {
                *hunk_filename = read_pool_cstr(data, strings_off, raw_val)?;
            }
            6 if prop_type == 11 => {
                *placement_filename = read_pool_cstr(data, strings_off, raw_val)?;
            }
            7 if prop_type == 17 => {
                let hi = (raw_val >> 16) as u16;
                if hi != 0xffff {
                    *sky_model_name = read_pool_cstr(data, strings_off, u32::from(hi))?;
                }
            }
            7 if prop_type == 11 => {
                *sky_model_name = read_pool_cstr(data, strings_off, raw_val)?;
            }
            23 if prop_type == 9 => {
                if let Some(v) = read_pool_vec::<3>(data, vec3_pool_off, raw_val)? {
                    defaults.ambient_rgb = v;
                }
            }
            24 if prop_type == 9 => {
                if let Some(v) = read_pool_vec::<3>(data, vec3_pool_off, raw_val)? {
                    defaults.directional_dir_d3d9 =
                        normalize_or_default([-v[0], v[1], v[2]], [0.0, -1.0, 0.0]);
                }
            }
            25 if prop_type == 9 => {
                if let Some(v) = read_pool_vec::<3>(data, vec3_pool_off, raw_val)? {
                    defaults.directional_rgb = v;
                }
            }
            26 if prop_type == 7 => {
                defaults.fog.start = f32::from_bits(raw_val);
            }
            27 if prop_type == 7 => {
                defaults.fog.end = f32::from_bits(raw_val);
            }
            28 if prop_type == 10 => {
                if let Some(argb) = read_pool_vec::<4>(data, vec4_pool_off, raw_val)? {
                    defaults.fog.colour_rgba = [argb[1], argb[2], argb[3], argb[0]];
                }
            }
            36 if prop_type == 7 => {
                skew.amplitude = f32::from_bits(raw_val);
            }
            37 if prop_type == 7 => {
                skew.speed = f32::from_bits(raw_val);
            }
            38 if prop_type == 7 => {
                skew.tree_amplitude = f32::from_bits(raw_val);
            }
            39 if prop_type == 7 => {
                skew.tree_speed = f32::from_bits(raw_val);
            }
            _ => {}
        }
    }
    Ok(())
}

fn read_pool_cstr(
    data: &[u8],
    pool_off: usize,
    raw_val: u32,
) -> Result<Option<String>, LightingError> {
    let rel = raw_val as i32;
    if rel < 0 {
        return Ok(None);
    }
    let off = pool_off
        .checked_add(rel as usize)
        .ok_or(LightingError::InvalidLevelDescriptor)?;
    let tail = data
        .get(off..)
        .ok_or(LightingError::InvalidLevelDescriptor)?;
    let len = tail
        .iter()
        .position(|&b| b == 0)
        .ok_or(LightingError::InvalidLevelDescriptor)?;
    let s = std::str::from_utf8(&tail[..len]).map_err(|_| LightingError::InvalidLevelDescriptor)?;
    Ok(Some(s.to_owned()))
}

fn read_pool_vec<const N: usize>(
    data: &[u8],
    pool_off: usize,
    raw_val: u32,
) -> Result<Option<[f32; N]>, LightingError> {
    let rel = raw_val as i32;
    if rel < 0 || pool_off == 0 {
        return Ok(None);
    }
    let off = pool_off
        .checked_add(rel as usize)
        .ok_or(LightingError::InvalidLevelDescriptor)?;
    let bytes = data
        .get(off..)
        .and_then(|s| s.get(..N * 4))
        .ok_or(LightingError::InvalidLevelDescriptor)?;
    let mut out = [0.0_f32; N];
    for (dst, chunk) in out.iter_mut().zip(bytes.as_chunks::<4>().0) {
        *dst = f32::from_le_bytes(*chunk);
    }
    Ok(Some(out))
}

fn normalize_level_key(raw: &str) -> String {
    let mut s = raw.trim();
    if let Some((_, tail)) = s.rsplit_once(['/', '\\', '|']) {
        s = tail;
    }
    for ext in [".files", ".hnk", ".scene"] {
        if s.len() > ext.len() && s[s.len() - ext.len()..].eq_ignore_ascii_case(ext) {
            s = &s[..s.len() - ext.len()];
        }
    }
    if let Some(pos) = s.to_ascii_lowercase().rfind("_load_") {
        s = &s[..pos];
    }
    s.to_ascii_lowercase()
}

fn expect_opt_vec3(
    entity_index: usize,
    val: &PropertyValue<'_>,
) -> Result<Option<[f32; 3]>, LightingError> {
    match val {
        PropertyValue::Vec3(v) => Ok(*v),
        _ => Err(LightingError::InvalidEntityProperty { entity_index }),
    }
}

fn expect_bool(entity_index: usize, val: &PropertyValue<'_>) -> Result<bool, LightingError> {
    match val {
        PropertyValue::Bool(b) => Ok(*b),
        PropertyValue::U32(v) => Ok(*v != 0),
        _ => Err(LightingError::InvalidEntityProperty { entity_index }),
    }
}

fn expect_f32(entity_index: usize, val: &PropertyValue<'_>) -> Result<f32, LightingError> {
    match val {
        PropertyValue::F32(v) => Ok(*v),
        _ => Err(LightingError::InvalidEntityProperty { entity_index }),
    }
}

fn expect_enum(entity_index: usize, val: &PropertyValue<'_>) -> Result<u32, LightingError> {
    match val {
        PropertyValue::Enum(v) | PropertyValue::U32(v) | PropertyValue::HashOrU32(v) => Ok(*v),
        _ => Err(LightingError::InvalidEntityProperty { entity_index }),
    }
}

fn aabb_contains(pos: [f32; 3], center: [f32; 3], half_extents: [f32; 3]) -> bool {
    (pos[0] - center[0]).abs() <= half_extents[0]
        && (pos[1] - center[1]).abs() <= half_extents[1]
        && (pos[2] - center[2]).abs() <= half_extents[2]
}

fn aabb_dist_sq(pos: [f32; 3], center: [f32; 3], half_extents: [f32; 3]) -> f32 {
    let dx = ((pos[0] - center[0]).abs() - half_extents[0]).max(0.0);
    let dy = ((pos[1] - center[1]).abs() - half_extents[1]).max(0.0);
    let dz = ((pos[2] - center[2]).abs() - half_extents[2]).max(0.0);
    dx * dx + dy * dy + dz * dz
}

fn dist_sq(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    dx * dx + dy * dy + dz * dz
}

fn normalize_or_default(v: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    let len_sq = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if len_sq > 1e-12 && len_sq.is_finite() {
        let inv = len_sq.sqrt().recip();
        [v[0] * inv, v[1] * inv, v[2] * inv]
    } else {
        fallback
    }
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn max3(v: [f32; 3]) -> f32 {
    v[0].max(v[1]).max(v[2])
}

fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}
