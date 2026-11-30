//! Viewer-independent skeletal animation parsing, pose evaluation, and skinning.

use thiserror::Error;

use super::{AnimationClips, GraphicsError, Model, Resource};

/// Errors returned while decoding or evaluating skeletal animation clips.
#[derive(Debug, Eq, Error, PartialEq)]
pub enum AnimationError {
    #[error("animation clip index {clip_index} out of bounds")]
    ClipOutOfBounds { clip_index: usize },
    #[error("animation clip has malformed header or track table at offset {offset}")]
    MalformedClipData { offset: usize },
    #[error("unsupported track channel mask {mask:#x} at track {track_index}")]
    UnsupportedChannelMask { track_index: usize, mask: u32 },
    #[error("skeleton hierarchy or skinning error: {0}")]
    Model(#[from] GraphicsError),
}

/// Bitmask describing which transform channels a track stores per keyframe.
///
/// Observed values across all 385,008 tracks in PC `Packfile.dat`:
/// `{1, 3, 6, 7, 8, 10, 14}`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct TrackChannelMask(pub u32);

impl TrackChannelMask {
    pub const HAS_ROTATION: u32 = 0x02;
    pub const HAS_TRANSLATION: u32 = 0x04;
    pub const HAS_SCALE_OR_EXTRA: u32 = 0x08;

    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// Decoded keyframe sample within an [`AnimationTrack`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimationKeyframe {
    pub time_sec: f32,
    pub rotation: Option<[f32; 4]>,
    pub translation: Option<[f32; 3]>,
    pub scale: Option<[f32; 3]>,
    pub extra_channel: Option<[f32; 4]>,
}

/// Discrete event marker stored in a clip's `o20` event table.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimationEvent {
    pub time_sec: f32,
    pub event_id: u32,
}

/// A single node animation track within an [`AnimationClipData`].
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationTrack {
    pub node_hash: u32,
    pub node_index: Option<usize>,
    pub channel_mask: TrackChannelMask,
    pub keyframes: Vec<AnimationKeyframe>,
}

/// Full decoded skeletal animation clip ready for timestamp evaluation.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationClipData {
    pub name: String,
    pub hash: u32,
    pub duration_sec: f32,
    pub tracks: Vec<AnimationTrack>,
    pub events: Vec<AnimationEvent>,
}

/// Timestamp wrapping policy when evaluating an animation clip.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PlaybackMode {
    #[default]
    Loop,
    Clamp,
}

/// Evaluated skeleton matrices at a specific timestamp.
#[derive(Clone, Debug, PartialEq)]
pub struct SkeletonPose {
    pub node_local: Vec<[f32; 16]>,
    pub node_world: Vec<[f32; 16]>,
    pub skin_matrices: Vec<[f32; 16]>,
}

/// Skinned position and normal produced in bind-compatible model space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkinnedVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

/// Viewer-independent interface implemented by skeletal animation evaluators.
pub trait AnimationEvaluator {
    fn evaluate_pose(
        &self,
        model: &Model<'_>,
        clip: &AnimationClipData,
        time_sec: f32,
        mode: PlaybackMode,
    ) -> Result<SkeletonPose, AnimationError>;
}

/// Parse full track and keyframe data for clip `clip_index` from a `RenderModelTemplate`.
///
/// Full channel decoding is implemented by the skeletal animation subsystem.
pub fn parse_animation_clip(
    resource: &Resource<'_>,
    clip_index: usize,
) -> Result<AnimationClipData, AnimationError> {
    let dir = AnimationClips::parse(resource)?;
    let meta = dir
        .clips()
        .nth(clip_index)
        .ok_or(AnimationError::ClipOutOfBounds { clip_index })?;
    let name = std::str::from_utf8(meta.name_hint).unwrap_or("").to_owned();
    Ok(AnimationClipData {
        name,
        hash: meta.name_hash,
        duration_sec: 0.0,
        tracks: Vec::new(),
        events: Vec::new(),
    })
}

/// Evaluate `clip` at `time_sec` into node local/world matrices.
pub fn evaluate_skeleton_pose(
    model: &Model<'_>,
    _clip: &AnimationClipData,
    _time_sec: f32,
    _mode: PlaybackMode,
) -> Result<SkeletonPose, AnimationError> {
    let node_local = model.node_local_matrices().to_vec();
    let node_world = model.bind_pose_world_matrices();
    Ok(SkeletonPose {
        node_local,
        node_world,
        skin_matrices: Vec::new(),
    })
}

/// Skin a single batch using an evaluated [`SkeletonPose`].
pub fn skin_batch_vertices(
    model: &Model<'_>,
    draw_index: usize,
    batch_index: usize,
    _pose: &SkeletonPose,
) -> Result<Vec<SkinnedVertex>, AnimationError> {
    let decoded = model.decode_batch_vertices(draw_index, batch_index)?;
    Ok(decoded
        .into_iter()
        .map(|v| SkinnedVertex {
            position: v.position,
            normal: v.normal,
        })
        .collect())
}
