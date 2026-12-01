//! Parsers for independently verified payload layouts in the PC Packfile.

mod animation;
mod audio;
mod collision;
mod cutscene;
mod datatable;
mod files;
mod graphics;
mod hunk;
mod lighting;
mod model;
mod placement;
mod regions;
mod texture_decode;

pub use animation::{
    AnimationClipData, AnimationError, AnimationEvaluator, AnimationEvent, AnimationKeyframe,
    AnimationTrack, DefaultAnimationEvaluator, PlaybackMode, SkeletonPose, SkinnedVertex,
    TrackChannelMask, evaluate_skeleton_pose, parse_all_animation_clips, parse_animation_clip,
    skin_batch_vertices, wrap_clip_time,
};
pub use audio::{
    AudioError, SampleChunkVersion, SqueakSample, SqueakStream, StreamChunkVersion, StreamSource,
    WaveFormat,
};
pub use collision::{
    ClankBody, ClankChunkVersion, ClankShape, ColliderInstance, CollisionError, CollisionQuery,
    CollisionWorld, GroundHit, MoveSweepResult, RayHit,
};
pub use cutscene::{
    CutsceneCameraPose, CutsceneDescription, CutsceneError, CutsceneFrameState, CutsceneShot,
    CutsceneTimeline, build_cutscene_shots, evaluate_cutscene_camera, parse_cutscene_descriptions,
    sample_camera_fov_y_deg,
};
pub use datatable::{DataTable, DataTableError, DataTableVersion};
pub use files::{
    Directive, Manifest, ManifestChain, ManifestError, ManifestResolveError, ResolvedEntry,
    ResolvedHunk, ResolvedManifest,
};
pub use graphics::{
    AnimationClip, AnimationClips, GraphicsError, MeshBuffer, MeshBuffers, MipLevel, Texture2d,
    TextureFormat, VertexElement,
};
pub use hunk::{Chunk, HunkError, HunkFile, Resource, Resources};
pub use lighting::{
    AngleFalloff, DirectionalLightZone, DistanceFalloff, DynamicLightSample, EvaluatedLighting,
    FogMode, FogState, LevelDescriptorEntry, LevelLightingDefaults, LightPulseFunc, LightingError,
    PointLight, SceneLighting, ShCoefficients, SkewParams, SpotLight,
};
pub use model::{
    Attachment, DecodedVertex, DrawBatch, DrawRecord, Material, MaterialParam, MaterialParamValue,
    Model, NodeHashEntry, PrimitiveType, SkinData,
};
pub use placement::{
    EntityLink, EntityPlacement, EntityProperty, EntityRecord, EntityRef, PlacementError,
    PropertyValue, placement_matrix_to_d3d9,
};
pub use regions::{
    AreaTriggerVolume, LevelRegionSpec, PIN_LEVEL_STARTUP, PIN_REGION_CREATE_DATA,
    PIN_REGION_CRITICAL_LOAD, PIN_REGION_LOAD, PIN_REGION_REF_LOAD, PIN_REGION_REF_UNLOAD,
    PIN_REGION_UNLOAD, PIN_TRIGGER_ENTER, PIN_TRIGGER_EXIT, RegionAction, RegionController,
    RegionError, RegionGraph, RegionTransition, TriggerEvent, TriggerRegionLink,
};

fn u16_le(bytes: &[u8]) -> u16 {
    u16::from_le_bytes(bytes[..2].try_into().expect("two-byte field"))
}

fn u32_le(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().expect("four-byte field"))
}

pub(crate) fn strip_prefix_ignore_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &s[prefix.len()..])
}

pub(crate) fn strip_suffix_ignore_ascii_case<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    let start = s.len().checked_sub(suffix.len())?;
    let tail = s.get(start..)?;
    tail.eq_ignore_ascii_case(suffix).then(|| &s[..start])
}

pub(crate) fn has_suffix_ignore_ascii_case(s: &str, suffix: &str) -> bool {
    strip_suffix_ignore_ascii_case(s, suffix).is_some()
}
