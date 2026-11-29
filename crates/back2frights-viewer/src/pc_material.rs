//! Interpretation of PC model draw states for the native inspection viewer.

use back2frights_packfile::assets::DrawRecord;

use crate::material::{CullMode, DepthTest, MaterialLighting, MaterialMode, MaterialState};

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
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct PcDrawState {
    pub(crate) queue: WorldQueue,
    cull: CullMode,
}

impl PcDrawState {
    pub(crate) fn from_draw(draw: &DrawRecord<'_>, use_spatial_scene: bool) -> Option<Self> {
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
        Some(Self { queue, cull })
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
        let lighting = match self.queue {
            // Keep black at zero for these blends. The preview rim adds light to black texels.
            WorldQueue::Additive | WorldQueue::ReverseSubtract => MaterialLighting::Unlit,
            _ => MaterialLighting::Preview,
        };
        MaterialState {
            mode,
            cull: self.cull,
            depth_test: DepthTest::LessEqual,
            depth_write: Some(depth_write),
            discard_zero_alpha: !cutout,
            lighting,
            render_order: self.queue.render_order(),
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(queue: u16, cull: u16) -> DrawRecord<'static> {
        DrawRecord {
            bounds: [0.0; 8],
            flags: u32::from(cull) << 16,
            render_queue: queue,
            declaration_index: 0,
            buffer_index: 0,
            name: "",
            batches: Vec::new(),
            skin: None,
        }
    }

    #[test]
    fn world_queue_order_depth_and_blend_are_independent_of_shader_names() {
        for (index, queue) in [3, 12, 4, 10, 8, 9, 7, 6, 11, 5].into_iter().enumerate() {
            let state = PcDrawState::from_draw(&draw(queue, 0), false)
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
        let value = draw(0, 2);
        let placed = PcDrawState::from_draw(&value, false).unwrap();
        let region = PcDrawState::from_draw(&value, true).unwrap();
        assert_eq!(placed.queue, WorldQueue::Cutout);
        assert_eq!(region.queue, WorldQueue::SpatialCutout);
        assert_eq!(placed.cull, CullMode::Front);
        assert!(PcDrawState::from_draw(&draw(13, 2), false).is_none());
        assert!(PcDrawState::from_draw(&draw(5, 4), false).is_none());
    }
}
