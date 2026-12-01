//! Viewer-independent cutscene description parsing, shot sequencing, and skeleton camera evaluation.

use thiserror::Error;

use super::{
    AnimationClipData, AnimationError, DataTable, DataTableError, Model, PlaybackMode,
    evaluate_skeleton_pose, wrap_clip_time,
};

const MAX_CUTSCENE_ACTORS: usize = 15;
const MAX_CUTSCENE_SHOTS: usize = 34; // 0x22 in FUN_004e6a6c
const SHOT_FRAME_PAD_SEC: f32 = 1.0 / 30.0; // 0.033333335 in FUN_004e56f6
const DEFAULT_CAMERA_FOV_Y_DEG: f32 = 45.0;

/// Errors returned while parsing or evaluating a cutscene.
#[derive(Debug, Error)]
pub enum CutsceneError {
    #[error("data table error: {0}")]
    DataTable(#[from] DataTableError),
    #[error("animation error: {0}")]
    Animation(#[from] AnimationError),
    #[error("cutscene '{name}' not found in CutSceneDescriptionTable")]
    NotFound { name: String },
    #[error("cutscene row {row_index} is missing required name or camera model")]
    InvalidRow { row_index: usize },
    #[error("cutscene camera model '{model}' contains no shot clips")]
    NoShots { model: String },
}

/// One row decoded from `CutSceneDescriptionTable` (`104` bytes per row in `Scooby.exe`).
///
/// Verified via `FUN_004e6a6c`, `FUN_004e5e42`, `FUN_004e6e89`, and `FUN_004e7289`:
/// - `+0x00`: cutscene name (`char *`)
/// - `+0x0a` / `+0x0b`: fade-in / fade-out mode (`u8`)
/// - `+0x0c..+0x1c`: `pre_fade_out_sec`, `fade_in_sec`, `fade_out_sec`, `post_fade_in_sec` (`f32[4]`)
/// - `+0x1c`: synced cutscene audio resource hash (`u32`)
/// - `+0x20` / `+0x24`: start / end script event names (`char *`)
/// - `+0x28`: camera `RenderModelTemplate` name (`char *`)
/// - `+0x2c..+0x68`: up to 15 actor `RenderModelTemplate` names (`char *[15]`)
#[derive(Clone, Debug, PartialEq)]
pub struct CutsceneDescription {
    pub name: String,
    pub fade_in_mode: u8,
    pub fade_out_mode: u8,
    pub pre_fade_out_sec: f32,
    pub fade_in_sec: f32,
    pub fade_out_sec: f32,
    pub post_fade_in_sec: f32,
    pub audio_hash: u32,
    pub start_script: Option<String>,
    pub end_script: Option<String>,
    pub camera_model: String,
    pub actor_models: Vec<String>,
}

/// Parse all valid cutscene descriptions from a `CutSceneDescriptionTable` `TSEDataTable`.
pub fn parse_cutscene_descriptions(
    table: &DataTable<'_>,
) -> Result<Vec<CutsceneDescription>, CutsceneError> {
    let mut out = Vec::with_capacity(table.row_count());
    for row_index in 0..table.row_count() {
        let Some(name) = table.read_c_str_ptr(row_index, 0x00)? else {
            continue;
        };
        let Some(camera_model) = table.read_c_str_ptr(row_index, 0x28)? else {
            continue;
        };
        let fade_in_mode = table.read_u8(row_index, 0x0a).unwrap_or(0);
        let fade_out_mode = table.read_u8(row_index, 0x0b).unwrap_or(0);
        let pre_fade_out_sec = table.read_f32(row_index, 0x0c).unwrap_or(0.0);
        let fade_in_sec = table.read_f32(row_index, 0x10).unwrap_or(0.0);
        let fade_out_sec = table.read_f32(row_index, 0x14).unwrap_or(0.0);
        let post_fade_in_sec = table.read_f32(row_index, 0x18).unwrap_or(0.0);
        let audio_hash = table.read_u32(row_index, 0x1c).unwrap_or(0);
        let start_script = table.read_c_str_ptr(row_index, 0x20)?.map(str::to_owned);
        let end_script = table.read_c_str_ptr(row_index, 0x24)?.map(str::to_owned);

        let mut actor_models = Vec::new();
        for slot in 0..MAX_CUTSCENE_ACTORS {
            if let Some(actor) = table.read_c_str_ptr(row_index, 0x2c + slot * 4)?
                && !actor.is_empty()
            {
                actor_models.push(actor.to_owned());
            }
        }

        out.push(CutsceneDescription {
            name: name.to_owned(),
            fade_in_mode,
            fade_out_mode,
            pre_fade_out_sec,
            fade_in_sec,
            fade_out_sec,
            post_fade_in_sec,
            audio_hash,
            start_script,
            end_script,
            camera_model: camera_model.to_owned(),
            actor_models,
        });
    }
    Ok(out)
}

/// One sequential shot in a cutscene timeline (`"shot01"`, `"shot02"`, ...).
#[derive(Clone, Debug, PartialEq)]
pub struct CutsceneShot {
    pub index: usize,
    pub clip_name: String,
    pub camera_clip_index: usize,
    pub start_sec: f32,
    pub duration_sec: f32,
}

/// Build the ordered shot timeline from a cutscene camera model's animation clips.
///
/// Matches `FUN_004e6121` (`"shot%02d"` for `1..=34`) and `FUN_004e56f6`
/// (`duration = clip.duration_sec + 1/30s`).
pub fn build_cutscene_shots(camera_clips: &[AnimationClipData]) -> Vec<CutsceneShot> {
    let mut shots = Vec::new();
    let mut cursor = 0.0f32;
    for shot_num in 1..=MAX_CUTSCENE_SHOTS {
        let clip_name = format!("shot{shot_num:02}");
        let Some(camera_clip_index) = camera_clips
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case(&clip_name))
        else {
            if !shots.is_empty() {
                break;
            }
            continue;
        };
        let duration_sec = (camera_clips[camera_clip_index].duration_sec + SHOT_FRAME_PAD_SEC)
            .max(SHOT_FRAME_PAD_SEC);
        shots.push(CutsceneShot {
            index: shots.len(),
            clip_name,
            camera_clip_index,
            start_sec: cursor,
            duration_sec,
        });
        cursor += duration_sec;
    }

    // Fallback: if clips don't follow `shotNN`, play clips in directory order.
    if shots.is_empty() {
        for (idx, clip) in camera_clips.iter().take(MAX_CUTSCENE_SHOTS).enumerate() {
            let duration_sec = (clip.duration_sec + SHOT_FRAME_PAD_SEC).max(SHOT_FRAME_PAD_SEC);
            shots.push(CutsceneShot {
                index: idx,
                clip_name: clip.name.clone(),
                camera_clip_index: idx,
                start_sec: cursor,
                duration_sec,
            });
            cursor += duration_sec;
        }
    }

    shots
}

/// Evaluated cutscene timeline state at a specific timestamp `t`.
#[derive(Clone, Debug, PartialEq)]
pub struct CutsceneFrameState {
    pub shot_index: usize,
    pub camera_clip_index: usize,
    pub clip_name: String,
    pub shot_time_sec: f32,
    pub total_time_sec: f32,
    pub fade_alpha: f32,
    pub finished: bool,
}

/// Deterministic cutscene timeline evaluator.
#[derive(Clone, Debug)]
pub struct CutsceneTimeline {
    pub description: CutsceneDescription,
    pub shots: Vec<CutsceneShot>,
    pub total_duration_sec: f32,
}

impl CutsceneTimeline {
    pub fn new(
        description: CutsceneDescription,
        camera_clips: &[AnimationClipData],
    ) -> Result<Self, CutsceneError> {
        let shots = build_cutscene_shots(camera_clips);
        if shots.is_empty() {
            return Err(CutsceneError::NoShots {
                model: description.camera_model,
            });
        }
        let total_duration_sec = shots
            .last()
            .map_or(0.0, |last| last.start_sec + last.duration_sec);
        Ok(Self {
            description,
            shots,
            total_duration_sec,
        })
    }

    /// Evaluate the active shot, local shot time, and black fade alpha at `time_sec`.
    pub fn evaluate(&self, time_sec: f32) -> CutsceneFrameState {
        let t = if time_sec.is_finite() {
            time_sec.max(0.0)
        } else {
            0.0
        };
        let finished = t >= self.total_duration_sec;
        let clamped_t = t.min((self.total_duration_sec - 1e-4).max(0.0));

        let shot = self
            .shots
            .iter()
            .rfind(|s| clamped_t >= s.start_sec)
            .unwrap_or(&self.shots[0]);
        let shot_time_sec = (clamped_t - shot.start_sec).clamp(0.0, shot.duration_sec);

        let mut fade_alpha = 0.0f32;
        if self.description.fade_in_sec > 0.0 && clamped_t < self.description.fade_in_sec {
            fade_alpha = fade_alpha.max(1.0 - clamped_t / self.description.fade_in_sec);
        }
        if self.description.fade_out_sec > 0.0 {
            let fade_out_start = (self.total_duration_sec - self.description.fade_out_sec).max(0.0);
            if clamped_t > fade_out_start {
                fade_alpha =
                    fade_alpha.max((clamped_t - fade_out_start) / self.description.fade_out_sec);
            }
        }
        if finished {
            fade_alpha = 1.0;
        }

        CutsceneFrameState {
            shot_index: shot.index,
            camera_clip_index: shot.camera_clip_index,
            clip_name: shot.clip_name.clone(),
            shot_time_sec,
            total_time_sec: t,
            fade_alpha: fade_alpha.clamp(0.0, 1.0),
            finished,
        }
    }
}

/// World-space camera pose evaluated from a cutscene `*Camera` skeleton clip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CutsceneCameraPose {
    pub eye: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    pub fov_y_deg: f32,
}

/// Evaluate a cutscene `*Camera` skeleton clip at `shot_time_sec`.
///
/// Uses the same `evaluate_skeleton_pose` path as `FUN_004e6465` (`FUN_004a4a10`).
/// Selects the first animated bone (or bone 0) as the camera transform in D3D9 space.
pub fn evaluate_cutscene_camera(
    model: &Model<'_>,
    clip: &AnimationClipData,
    shot_time_sec: f32,
) -> Result<CutsceneCameraPose, CutsceneError> {
    let pose = evaluate_skeleton_pose(model, clip, shot_time_sec, PlaybackMode::Clamp)?;
    let bone_idx = clip
        .tracks
        .first()
        .and_then(|t| t.node_index)
        .filter(|&idx| idx < pose.node_world.len())
        .unwrap_or(0);
    let m = pose.node_world.get(bone_idx).copied().unwrap_or([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]);

    // Row-major D3D9 bone world matrix:
    // row 0 = right (+X), row 1 = up (+Y), row 2 = forward (+Z), row 3 = translation.
    let eye = [m[12], m[13], m[14]];
    let forward = normalize_or([m[8], m[9], m[10]], [0.0, 0.0, 1.0]);
    let up = normalize_or([m[4], m[5], m[6]], [0.0, 1.0, 0.0]);
    let fov_y_deg = sample_camera_fov_y_deg(clip, shot_time_sec);

    Ok(CutsceneCameraPose {
        eye,
        forward,
        up,
        fov_y_deg,
    })
}

/// Evaluate authored per-keyframe camera vertical FOV (degrees) from the camera clip's
/// `extra_channel[3]` (`Scooby.exe` `FUN_004e6465`, `ev_742e8260...`).
///
/// Falls back to [`DEFAULT_CAMERA_FOV_Y_DEG`] (`45.0°`) when no extra channel is authored
/// or the sampled value is outside `(1.0..=170.0)`.
pub fn sample_camera_fov_y_deg(clip: &AnimationClipData, shot_time_sec: f32) -> f32 {
    let Some(track) = clip.tracks.first() else {
        return DEFAULT_CAMERA_FOV_Y_DEG;
    };
    if track.keyframes.is_empty() {
        return DEFAULT_CAMERA_FOV_Y_DEG;
    }
    let t = wrap_clip_time(shot_time_sec, clip.duration_sec, PlaybackMode::Clamp);
    let keys = &track.keyframes;
    let raw_fov = if keys.len() == 1 || t <= keys[0].time_sec {
        keys[0].extra_channel.map(|e| e[3].abs())
    } else if t >= keys[keys.len() - 1].time_sec {
        keys[keys.len() - 1].extra_channel.map(|e| e[3].abs())
    } else {
        let next_idx = keys.partition_point(|k| k.time_sec <= t);
        let prev = &keys[next_idx - 1];
        let next = &keys[next_idx];
        match (prev.extra_channel, next.extra_channel) {
            (Some(a), Some(b)) => {
                let dt = next.time_sec - prev.time_sec;
                let alpha = if dt > 1e-6 {
                    ((t - prev.time_sec) / dt).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                Some((a[3] + (b[3] - a[3]) * alpha).abs())
            }
            (Some(a), None) => Some(a[3].abs()),
            (None, Some(b)) => Some(b[3].abs()),
            (None, None) => None,
        }
    };
    match raw_fov {
        Some(fov) if fov.is_finite() && (1.0..=170.0).contains(&fov) => fov,
        _ => DEFAULT_CAMERA_FOV_Y_DEG,
    }
}

fn normalize_or(v: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    let len_sq = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if len_sq > 1e-10 && len_sq.is_finite() {
        let inv = 1.0 / len_sq.sqrt();
        [v[0] * inv, v[1] * inv, v[2] * inv]
    } else {
        fallback
    }
}
