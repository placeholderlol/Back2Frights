//! Interpretation of PC model draw states and `.fxo` shader parameters for the native inspection viewer.

use back2frights_packfile::assets::{DrawRecord, Material};

use crate::material::{
    CullMode, DepthTest, MaterialLighting, MaterialMode, MaterialState, ShaderTechnique,
};

/// Queue indices passed to the PC world-pass dispatcher at 0x4aa4a0.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum WorldQueue {
    Cutout = 3,
    CutoutSecondary = 4,
    Additive = 5,
    Transparent = 6,
    DoubleSidedTransparent = 7,
    TransparentDepthWrite = 8,
    TransparentDepthWriteSecondary = 9,
    CutoutLate = 10,
    ReverseSubtract = 11,
    SpatialCutout = 12,
}

impl WorldQueue {
    fn from_draw_value(value: u16) -> Option<Self> {
        Some(match value {
            // Named model construction supplies queue 3 as the default.
            0 | 3 => Self::Cutout,
            4 => Self::CutoutSecondary,
            5 => Self::Additive,
            6 => Self::Transparent,
            7 => Self::DoubleSidedTransparent,
            8 => Self::TransparentDepthWrite,
            9 => Self::TransparentDepthWriteSecondary,
            10 => Self::CutoutLate,
            11 => Self::ReverseSubtract,
            12 => Self::SpatialCutout,
            _ => return None,
        })
    }

    fn render_order(self) -> i32 {
        match self {
            Self::Cutout => 1,
            Self::SpatialCutout => 2,
            Self::CutoutSecondary => 3,
            Self::CutoutLate => 4,
            Self::TransparentDepthWrite => 5,
            Self::TransparentDepthWriteSecondary => 6,
            Self::DoubleSidedTransparent => 7,
            Self::Transparent => 8,
            Self::ReverseSubtract => 9,
            Self::Additive => 10,
        }
    }

    pub(crate) fn writes_opaque_color(self) -> bool {
        matches!(
            self,
            Self::Cutout | Self::CutoutSecondary | Self::CutoutLate | Self::SpatialCutout
        )
    }

    fn is_additive_or_subtractive(self) -> bool {
        matches!(self, Self::Additive | Self::ReverseSubtract)
    }
}

const DEFAULT_STEP_UV: [f32; 2] = [0.00048828125, 0.00048828125];

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct PcDrawState {
    pub(crate) queue: WorldQueue,
    cull: CullMode,
    shader: ShaderTechnique,
    dynamically_lit: bool,
    uv_scroll_bits: [u32; 2],
    uv_step_bits: [u32; 2],
    specular_color_bits: [u32; 3],
    specular_power_bits: u32,
    reflectivity_bits: u32,
    secondary_texture_index: Option<usize>,
}

impl PcDrawState {
    pub(crate) fn from_draw_and_material(
        draw: &DrawRecord<'_>,
        material: &Material<'_>,
        use_spatial_scene: bool,
        secondary_texture_index: Option<usize>,
    ) -> Option<Self> {
        let mut queue = WorldQueue::from_draw_value(draw.render_queue)?;
        if use_spatial_scene && queue == WorldQueue::Cutout {
            queue = WorldQueue::SpatialCutout;
        }
        // D3D9's cull values name the winding being rejected.
        let cull = match draw.cull_selector() {
            0 => CullMode::None,
            1 => CullMode::Back,
            2 | 3 => CullMode::Front,
            _ => return None,
        };

        let mut uv_scroll = [0.0_f32; 2];
        let mut uv_step = [0.0_f32; 2];
        let mut specular_color = [1.0_f32; 3];
        let mut specular_power = 3.0_f32;
        let mut reflectivity = 0.4_f32;
        let mut secondary_tex = None;
        let mut dynamically_lit = false;

        let shader = match material.shader_name.to_ascii_lowercase().as_str() {
            "diffuse_uvanim" => {
                uv_scroll = material
                    .float4_param("scrollUV")
                    .map_or([0.0, 0.0], |v| [v[0], v[1]]);
                uv_step = material
                    .float4_param("stepUV")
                    .map_or(DEFAULT_STEP_UV, |v| [v[0], v[1]]);
                ShaderTechnique::UvAnim
            }
            "sky" => {
                uv_scroll = material
                    .float4_param("scrollUV")
                    .map_or([0.0, 0.0], |v| [v[0], v[1]]);
                uv_step = material
                    .float4_param("stepUV")
                    .map_or(DEFAULT_STEP_UV, |v| [v[0], v[1]]);
                ShaderTechnique::Sky
            }
            "waterwii" => {
                reflectivity = material.float_param("fReflectivity").unwrap_or(0.4);
                secondary_tex = secondary_texture_index;
                ShaderTechnique::WaterWii
            }
            "diffuse_specular" | "diffuse_specular_outline" => {
                dynamically_lit = !queue.is_additive_or_subtractive();
                specular_color = material
                    .float4_param("specularColour")
                    .map_or([1.0, 1.0, 1.0], |v| [v[0], v[1], v[2]]);
                specular_power = material.float_param("specularPower").unwrap_or(3.0);
                secondary_tex = secondary_texture_index;
                ShaderTechnique::Specular
            }
            _ => {
                dynamically_lit = !queue.is_additive_or_subtractive() && draw.is_dynamically_lit();
                ShaderTechnique::Standard
            }
        };

        Some(Self {
            queue,
            cull,
            shader,
            dynamically_lit,
            uv_scroll_bits: uv_scroll.map(f32::to_bits),
            uv_step_bits: uv_step.map(f32::to_bits),
            specular_color_bits: specular_color.map(f32::to_bits),
            specular_power_bits: specular_power.to_bits(),
            reflectivity_bits: reflectivity.to_bits(),
            secondary_texture_index: secondary_tex,
        })
    }

    pub(crate) fn material_state(self) -> MaterialState {
        let cutout = self.queue.writes_opaque_color();
        let mode = match self.queue {
            WorldQueue::Additive => MaterialMode::Additive,
            WorldQueue::ReverseSubtract => MaterialMode::ReverseSubtract,
            _ if cutout => MaterialMode::Cutout {
                // D3DCMP_GREATER with reference 127. The generic shader keeps >= cutoff.
                threshold: (127.0_f32 / 255.0).next_up(),
            },
            _ => MaterialMode::AlphaBlend,
        };
        let depth_write = cutout
            || matches!(
                self.queue,
                WorldQueue::TransparentDepthWrite | WorldQueue::TransparentDepthWriteSecondary
            );
        let lighting = if self.dynamically_lit {
            MaterialLighting::Preview
        } else {
            // Unlit shader techniques (`rigidmesh`, `diffuse_uvanim`, `sky`, `waterwii`)
            // and additive/subtractive effects use baked vertex/diffuse color without rim sheen.
            MaterialLighting::Unlit
        };
        MaterialState {
            mode,
            cull: self.cull,
            depth_test: DepthTest::LessEqual,
            depth_write: Some(depth_write),
            discard_zero_alpha: !cutout,
            lighting,
            render_order: self.queue.render_order(),
            shader: self.shader,
            uv_scroll: self.uv_scroll_bits.map(f32::from_bits),
            uv_step: self.uv_step_bits.map(f32::from_bits),
            specular_color: self.specular_color_bits.map(f32::from_bits),
            specular_power: f32::from_bits(self.specular_power_bits),
            reflectivity: f32::from_bits(self.reflectivity_bits),
            secondary_texture_index: self.secondary_texture_index,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use back2frights_packfile::assets::{MaterialParam, MaterialParamValue};

    use super::*;

    fn draw(queue: u16, cull: u16, flags: u16) -> DrawRecord<'static> {
        DrawRecord {
            bounds: [0.0; 8],
            flags: (u32::from(cull) << 16) | u32::from(flags),
            render_queue: queue,
            declaration_index: 0,
            buffer_index: 0,
            name: "",
            batches: Vec::new(),
            skin: None,
        }
    }

    fn material(
        shader_name: &'static str,
        params: Vec<MaterialParam<'static>>,
    ) -> Material<'static> {
        Material {
            shader_name,
            technique_name: None,
            params,
        }
    }

    #[test]
    fn world_queue_order_depth_and_blend_are_independent_of_shader_names() {
        let mat = material("diffuse", Vec::new());
        for (index, queue) in [3, 12, 4, 10, 8, 9, 7, 6, 11, 5].into_iter().enumerate() {
            let state = PcDrawState::from_draw_and_material(&draw(queue, 0, 0), &mat, false, None)
                .unwrap()
                .material_state();
            assert_eq!(state.render_order, index as i32 + 1);
            assert_eq!(state.depth_test, DepthTest::LessEqual);
            assert_eq!(state.depth_write, Some(index < 6));
            assert_eq!(state.discard_zero_alpha, index >= 4);
            match index {
                0..=3 => assert!(matches!(
                    state.mode,
                    MaterialMode::Cutout { threshold }
                        if 127.0 / 255.0 < threshold && threshold <= 128.0 / 255.0
                )),
                4..=7 => assert_eq!(state.mode, MaterialMode::AlphaBlend),
                8 => assert_eq!(state.mode, MaterialMode::ReverseSubtract),
                9 => assert_eq!(state.mode, MaterialMode::Additive),
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn model_default_is_remapped_in_spatial_scene_and_unknown_values_fall_back() {
        let value = draw(0, 2, 0);
        let mat = material("diffuse", Vec::new());
        let placed = PcDrawState::from_draw_and_material(&value, &mat, false, None).unwrap();
        let region = PcDrawState::from_draw_and_material(&value, &mat, true, None).unwrap();
        assert_eq!(placed.queue, WorldQueue::Cutout);
        assert_eq!(region.queue, WorldQueue::SpatialCutout);
        assert_eq!(placed.cull, CullMode::Front);
        assert!(PcDrawState::from_draw_and_material(&draw(13, 2, 0), &mat, false, None).is_none());
        assert!(PcDrawState::from_draw_and_material(&draw(5, 4, 0), &mat, false, None).is_none());
    }

    #[test]
    fn maps_all_pc_shaders_and_dynamic_lighting_flags() {
        for shader_name in ["diffuse", "diffuse_outline", "diffuse_rim"] {
            let mat = material(shader_name, Vec::new());
            let static_state =
                PcDrawState::from_draw_and_material(&draw(0, 2, 0), &mat, false, Some(9))
                    .unwrap()
                    .material_state();
            assert_eq!(static_state.shader, ShaderTechnique::Standard);
            assert_eq!(static_state.lighting, MaterialLighting::Unlit);
            assert_eq!(static_state.secondary_texture_index, None);

            let lit_state =
                PcDrawState::from_draw_and_material(&draw(0, 2, 0x0400), &mat, false, None)
                    .unwrap()
                    .material_state();
            assert_eq!(lit_state.shader, ShaderTechnique::Standard);
            assert_eq!(lit_state.lighting, MaterialLighting::Preview);

            let additive_lit =
                PcDrawState::from_draw_and_material(&draw(5, 2, 0x0400), &mat, false, None)
                    .unwrap()
                    .material_state();
            assert_eq!(additive_lit.lighting, MaterialLighting::Unlit);
        }

        let uvanim = material(
            "diffuse_uvanim",
            vec![
                MaterialParam {
                    name: "scrollUV",
                    kind: 2,
                    register: 2,
                    value: MaterialParamValue::Float4([0.5, -1.25, 0.0, 0.0]),
                },
                MaterialParam {
                    name: "stepUV",
                    kind: 2,
                    register: 2,
                    value: MaterialParamValue::Float4([0.0625, 0.125, 0.0, 0.0]),
                },
            ],
        );
        let uvanim_state =
            PcDrawState::from_draw_and_material(&draw(6, 0, 0x0400), &uvanim, false, None)
                .unwrap()
                .material_state();
        assert_eq!(uvanim_state.shader, ShaderTechnique::UvAnim);
        assert_eq!(uvanim_state.lighting, MaterialLighting::Unlit);
        assert_eq!(uvanim_state.uv_scroll, [0.5, -1.25]);
        assert_eq!(uvanim_state.uv_step, [0.0625, 0.125]);
        assert!(uvanim_state.is_animated());

        let sky = material("sky", Vec::new());
        let sky_state = PcDrawState::from_draw_and_material(&draw(6, 2, 0), &sky, false, None)
            .unwrap()
            .material_state();
        assert_eq!(sky_state.shader, ShaderTechnique::Sky);
        assert_eq!(sky_state.uv_step, DEFAULT_STEP_UV);
        assert!(!sky_state.is_animated());

        let spec = material(
            "diffuse_specular_outline",
            vec![
                MaterialParam {
                    name: "specularColour",
                    kind: 2,
                    register: 3,
                    value: MaterialParamValue::Float4([0.9, 0.8, 0.7, 0.0]),
                },
                MaterialParam {
                    name: "specularPower",
                    kind: 1,
                    register: 1,
                    value: MaterialParamValue::Float(Some(5.0)),
                },
            ],
        );
        let spec_state = PcDrawState::from_draw_and_material(&draw(0, 2, 0), &spec, false, Some(3))
            .unwrap()
            .material_state();
        assert_eq!(spec_state.shader, ShaderTechnique::Specular);
        assert_eq!(spec_state.lighting, MaterialLighting::Preview);
        assert_eq!(spec_state.specular_color, [0.9, 0.8, 0.7]);
        assert_eq!(spec_state.specular_power, 5.0);
        assert_eq!(spec_state.secondary_texture_index, Some(3));

        let spec_legacy = material("diffuse_specular", Vec::new());
        let spec_legacy_state =
            PcDrawState::from_draw_and_material(&draw(0, 2, 0), &spec_legacy, false, None)
                .unwrap()
                .material_state();
        assert_eq!(spec_legacy_state.shader, ShaderTechnique::Specular);
        assert_eq!(spec_legacy_state.specular_power, 3.0);

        let water = material("waterwii", Vec::new());
        let water_state =
            PcDrawState::from_draw_and_material(&draw(7, 0, 0), &water, false, Some(4))
                .unwrap()
                .material_state();
        assert_eq!(water_state.shader, ShaderTechnique::WaterWii);
        assert_eq!(water_state.lighting, MaterialLighting::Unlit);
        assert_eq!(water_state.reflectivity, 0.4);
        assert_eq!(water_state.secondary_texture_index, Some(4));
        assert!(water_state.is_animated());
    }
}
