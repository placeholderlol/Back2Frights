use std::collections::BTreeSet;

use back2frights_packfile::assets::{
    AnimationClipData, HunkFile, Model, PlaybackMode, evaluate_skeleton_pose,
    parse_all_animation_clips,
};

use crate::{
    ViewerError,
    scene::{GpuVertex, SceneData},
};

/// Mapping from a model `(draw_index, batch_index)` to its assembled [`SceneData`] batch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AnimatedBatchBinding {
    pub draw_index: usize,
    pub batch_index: usize,
    pub scene_batch_index: usize,
}

/// Summary metadata for a single clip on a `RenderModelTemplate`.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipSummary {
    pub index: usize,
    pub name: String,
    pub hash: u32,
    pub duration_sec: f32,
    pub track_count: usize,
    pub event_count: usize,
}

/// Stateful skeletal animation controller for a single loaded `RenderModelTemplate`.
#[derive(Clone, Debug)]
pub struct AnimatedModel {
    hunk_bytes: Vec<u8>,
    model_name: String,
    clips: Vec<AnimationClipData>,
    batch_bindings: Vec<AnimatedBatchBinding>,
    scene_batches: Vec<usize>,
    active_clip: Option<usize>,
    playing: bool,
    time_sec: f32,
    mode: PlaybackMode,
}

impl AnimatedModel {
    /// Parse all animation clips for `model_name` from `hunk_bytes` and bind them to `SceneData` batches.
    pub fn from_hunk_bytes(
        hunk_bytes: Vec<u8>,
        model_name: String,
        batch_bindings: Vec<AnimatedBatchBinding>,
    ) -> Result<Self, ViewerError> {
        let clips = {
            let hunk = HunkFile::parse(&hunk_bytes)?;
            let resource = find_model_resource(&hunk, &model_name)?;
            parse_all_animation_clips(&resource)?
        };
        let scene_batches: Vec<usize> = batch_bindings
            .iter()
            .map(|b| b.scene_batch_index)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();

        Ok(Self {
            hunk_bytes,
            model_name,
            clips,
            batch_bindings,
            scene_batches,
            active_clip: None,
            playing: false,
            time_sec: 0.0,
            mode: PlaybackMode::Loop,
        })
    }

    pub fn model_name(&self) -> &str {
        &self.model_name
    }

    pub fn has_clips(&self) -> bool {
        !self.clips.is_empty()
    }

    pub fn clips(&self) -> &[AnimationClipData] {
        &self.clips
    }

    pub fn clip_summaries(&self) -> Vec<ClipSummary> {
        self.clips
            .iter()
            .enumerate()
            .map(|(index, clip)| ClipSummary {
                index,
                name: clip.name.clone(),
                hash: clip.hash,
                duration_sec: clip.duration_sec,
                track_count: clip.tracks.len(),
                event_count: clip.events.len(),
            })
            .collect()
    }

    pub fn active_clip_index(&self) -> Option<usize> {
        self.active_clip
    }

    pub fn active_clip(&self) -> Option<&AnimationClipData> {
        self.active_clip.and_then(|idx| self.clips.get(idx))
    }

    pub fn is_playing(&self) -> bool {
        self.playing && self.active_clip.is_some()
    }

    pub fn set_playing(&mut self, playing: bool) {
        if playing && self.active_clip.is_none() && !self.clips.is_empty() {
            self.active_clip = Some(0);
        }
        self.playing = playing && self.active_clip.is_some();
    }

    pub fn toggle_playing(&mut self) -> bool {
        if self.active_clip.is_none() && !self.clips.is_empty() {
            self.active_clip = Some(0);
            self.playing = true;
        } else if self.active_clip.is_some() {
            self.playing = !self.playing;
        }
        self.playing
    }

    pub fn time_sec(&self) -> f32 {
        self.time_sec
    }

    pub fn set_time_sec(&mut self, time_sec: f32) {
        self.time_sec = if time_sec.is_finite() { time_sec } else { 0.0 };
    }

    pub fn set_mode(&mut self, mode: PlaybackMode) {
        self.mode = mode;
    }

    pub fn has_clip(&self, name: &str) -> bool {
        self.clips
            .iter()
            .any(|clip| clip.name.eq_ignore_ascii_case(name))
    }

    /// Collapse all vertices belonging to this model so it is hidden during shots without a clip.
    pub fn hide_in_scene(&self, scene: &mut SceneData) {
        for &batch_idx in &self.scene_batches {
            if let Some(batch) = scene.batches.get_mut(batch_idx) {
                for v in &mut batch.vertices {
                    v.position = [0.0; 3];
                }
            }
        }
    }

    pub fn animated_scene_batches(&self) -> &[usize] {
        &self.scene_batches
    }

    /// Select a clip by exact or case-insensitive name (or numeric index fallback).
    pub fn select_clip_by_name(&mut self, name: &str) -> Result<usize, ViewerError> {
        let exact = self.clips.iter().position(|clip| clip.name == name);
        let found = exact.or_else(|| {
            self.clips
                .iter()
                .position(|clip| clip.name.eq_ignore_ascii_case(name))
        });
        let index = found.ok_or_else(|| ViewerError::ClipNotFound {
            clip: name.to_owned(),
            model: self.model_name.clone(),
        })?;
        self.active_clip = Some(index);
        Ok(index)
    }

    /// Cycle to the next (`+1`) or previous (`-1`) clip, resetting time to `0.0`.
    pub fn cycle_clip(&mut self, delta: isize) -> Option<&AnimationClipData> {
        if self.clips.is_empty() {
            return None;
        }
        let len = self.clips.len() as isize;
        let next = match self.active_clip {
            Some(cur) => (cur as isize + delta).rem_euclid(len) as usize,
            None => {
                if delta >= 0 {
                    0
                } else {
                    (len - 1) as usize
                }
            }
        };
        self.active_clip = Some(next);
        self.time_sec = 0.0;
        self.clips.get(next)
    }

    /// Advance playback time by `dt` seconds if currently playing.
    ///
    /// Returns `true` when the pose needs re-evaluation.
    pub fn advance(&mut self, dt: f32) -> bool {
        if !self.is_playing() || !dt.is_finite() || dt <= 0.0 {
            return false;
        }
        self.time_sec += dt;
        true
    }

    /// Evaluate the active clip (or bind pose if none selected) and update `scene` vertices.
    pub fn apply_to_scene(&self, scene: &mut SceneData) -> Result<(), ViewerError> {
        let hunk = HunkFile::parse(&self.hunk_bytes)?;
        let resource = find_model_resource(&hunk, &self.model_name)?;
        let model = Model::parse(&resource)?;

        let node_world = if let Some(clip) = self.active_clip() {
            evaluate_skeleton_pose(&model, clip, self.time_sec, self.mode)?.node_world
        } else {
            model.bind_pose_world_matrices()
        };

        for &batch_idx in &self.scene_batches {
            if let Some(batch) = scene.batches.get_mut(batch_idx) {
                batch.vertices.clear();
            }
        }

        for binding in &self.batch_bindings {
            let decoded = model.decode_batch_vertices_with_world(
                binding.draw_index,
                binding.batch_index,
                &node_world,
            )?;
            if decoded.is_empty() {
                continue;
            }
            let target = &mut scene.batches[binding.scene_batch_index];
            target
                .vertices
                .extend(decoded.into_iter().map(|v| GpuVertex {
                    position: v.position,
                    normal: v.normal,
                    uv: v.uv,
                    color: v.color,
                }));
        }

        Ok(())
    }
}

fn find_model_resource<'a>(
    hunk: &'a HunkFile<'a>,
    model_name: &str,
) -> Result<back2frights_packfile::assets::Resource<'a>, ViewerError> {
    for resource in hunk.resources() {
        let resource = resource?;
        if resource.class == b"RenderModelTemplate"
            && String::from_utf8_lossy(resource.name) == model_name
        {
            return Ok(resource);
        }
    }
    Err(ViewerError::ModelNotFound(model_name.to_owned()))
}
