//! Multi-actor in-engine cutscene playback for `back2frights-viewer`.

use std::collections::{HashMap, HashSet};

use back2frights_packfile::{
    assets::{
        AnimationClipData, CutsceneCameraPose, CutsceneError, CutsceneFrameState, CutsceneTimeline,
        DataTable, HunkFile, Model, PlaybackMode, SqueakStream, StreamSource,
        evaluate_cutscene_camera, parse_all_animation_clips, parse_cutscene_descriptions,
    },
    packfile_name_hash,
};

use crate::{
    ViewerError,
    animation::AnimatedModel,
    scene::{SceneData, SceneRenderData},
};

/// Summary of a cutscene available in a loaded level's hunk set.
#[derive(Clone, Debug)]
pub struct AvailableCutscene {
    pub name: String,
    pub camera_model: String,
    pub shot_count: usize,
    pub total_duration_sec: f32,
    pub actor_count: usize,
    pub audio_hash: u32,
}

/// Live or offscreen cutscene controller driving animated actors and a skeleton camera.
#[derive(Clone, Debug)]
pub struct CutscenePlayer {
    timeline: CutsceneTimeline,
    camera_hunk_bytes: Vec<u8>,
    camera_model_name: String,
    camera_clips: Vec<AnimationClipData>,
    actors: Vec<AnimatedModel>,
    audio_stream_file: Option<String>,
    last_shot_index: Option<usize>,
}

/// List all cutscenes from `CutSceneDescriptionTable` whose camera model is present in `hunks`.
pub fn list_available_cutscenes(
    hunk_buffers: &[Vec<u8>],
) -> Result<Vec<AvailableCutscene>, ViewerError> {
    let mut descriptions = Vec::new();
    let mut model_hunks: HashMap<String, usize> = HashMap::new();

    for (hunk_idx, bytes) in hunk_buffers.iter().enumerate() {
        let hunk = HunkFile::parse(bytes)?;
        for resource in hunk.resources() {
            let resource = resource?;
            if resource.class == b"TSEDataTable"
                && resource
                    .name
                    .eq_ignore_ascii_case(b"CutSceneDescriptionTable")
            {
                let table = DataTable::parse(&resource)?;
                descriptions.extend(parse_cutscene_descriptions(&table)?);
            } else if resource.class == b"RenderModelTemplate" {
                let key = String::from_utf8_lossy(resource.name).to_ascii_lowercase();
                model_hunks.entry(key).or_insert(hunk_idx);
            }
        }
    }

    let mut out = Vec::new();
    let mut seen_names = HashSet::new();
    for desc in descriptions {
        let name_key = desc.name.to_ascii_lowercase();
        if !seen_names.insert(name_key) {
            continue;
        }
        let cam_key = desc.camera_model.to_ascii_lowercase();
        let Some(&cam_hunk_idx) = model_hunks.get(&cam_key) else {
            continue;
        };
        let hunk = HunkFile::parse(&hunk_buffers[cam_hunk_idx])?;
        let Some(cam_res) = find_model_case_insensitive(&hunk, &desc.camera_model)? else {
            continue;
        };
        let clips = parse_all_animation_clips(&cam_res)?;
        let Ok(timeline) = CutsceneTimeline::new(desc.clone(), &clips) else {
            continue;
        };
        out.push(AvailableCutscene {
            name: desc.name,
            camera_model: desc.camera_model,
            shot_count: timeline.shots.len(),
            total_duration_sec: timeline.total_duration_sec,
            actor_count: desc.actor_models.len(),
            audio_hash: desc.audio_hash,
        });
    }
    Ok(out)
}

impl CutscenePlayer {
    /// Load a named cutscene (or auto-select the first available cutscene in the level hunks),
    /// bind its animated actor meshes into `scene`, and prepare its skeleton camera.
    pub fn from_level_hunks(
        hunk_buffers: &[Vec<u8>],
        requested_name: Option<&str>,
        scene: &mut SceneData,
        render_data: &mut SceneRenderData,
        use_pc_states: bool,
    ) -> Result<Self, ViewerError> {
        let mut descriptions = Vec::new();
        let mut model_hunks: HashMap<String, (usize, String)> = HashMap::new();
        let mut stream_by_hash: HashMap<u32, String> = HashMap::new();

        for (hunk_idx, bytes) in hunk_buffers.iter().enumerate() {
            let hunk = HunkFile::parse(bytes)?;
            for resource in hunk.resources() {
                let resource = resource?;
                if resource.class == b"TSEDataTable"
                    && resource
                        .name
                        .eq_ignore_ascii_case(b"CutSceneDescriptionTable")
                {
                    let table = DataTable::parse(&resource)?;
                    descriptions.extend(parse_cutscene_descriptions(&table)?);
                } else if resource.class == b"RenderModelTemplate" {
                    let exact = String::from_utf8_lossy(resource.name).into_owned();
                    let key = exact.to_ascii_lowercase();
                    model_hunks.entry(key).or_insert((hunk_idx, exact));
                } else if resource.class == b"SqueakStream"
                    && let Ok(stream) = SqueakStream::parse(&resource)
                    && let StreamSource::ExternalFile { filename, .. } = stream.source
                {
                    let h_fold = packfile_name_hash(stream.name.as_bytes());
                    stream_by_hash
                        .entry(h_fold)
                        .or_insert_with(|| filename.to_owned());
                }
            }
        }

        let selected_desc = if let Some(target) = requested_name {
            descriptions
                .into_iter()
                .find(|d| d.name.eq_ignore_ascii_case(target))
                .ok_or_else(|| {
                    ViewerError::Cutscene(CutsceneError::NotFound {
                        name: target.to_owned(),
                    })
                })?
        } else {
            descriptions
                .into_iter()
                .find(|d| model_hunks.contains_key(&d.camera_model.to_ascii_lowercase()))
                .ok_or_else(|| {
                    ViewerError::Cutscene(CutsceneError::NotFound {
                        name: "<default>".to_owned(),
                    })
                })?
        };

        let cam_key = selected_desc.camera_model.to_ascii_lowercase();
        let &(cam_hunk_idx, ref cam_exact_name) = model_hunks
            .get(&cam_key)
            .ok_or_else(|| ViewerError::ModelNotFound(selected_desc.camera_model.clone()))?;
        let camera_hunk_bytes = hunk_buffers[cam_hunk_idx].clone();
        let camera_clips = {
            let hunk = HunkFile::parse(&camera_hunk_bytes)?;
            let res = find_model_case_insensitive(&hunk, cam_exact_name)?
                .ok_or_else(|| ViewerError::ModelNotFound(cam_exact_name.clone()))?;
            parse_all_animation_clips(&res)?
        };
        let timeline = CutsceneTimeline::new(selected_desc.clone(), &camera_clips)?;

        let mut actors = Vec::new();
        for actor_name in &selected_desc.actor_models {
            let key = actor_name.to_ascii_lowercase();
            let Some(&(actor_hunk_idx, ref exact_name)) = model_hunks.get(&key) else {
                continue;
            };
            if let Ok(mut anim) = scene.append_animated_model_from_hunk(
                render_data,
                &hunk_buffers[actor_hunk_idx],
                exact_name,
                use_pc_states,
            ) {
                anim.set_mode(PlaybackMode::Clamp);
                actors.push(anim);
            }
        }

        let audio_stream_file = stream_by_hash.get(&selected_desc.audio_hash).cloned();

        Ok(Self {
            timeline,
            camera_hunk_bytes,
            camera_model_name: cam_exact_name.clone(),
            camera_clips,
            actors,
            audio_stream_file,
            last_shot_index: None,
        })
    }

    pub fn name(&self) -> &str {
        &self.timeline.description.name
    }

    pub fn shot_count(&self) -> usize {
        self.timeline.shots.len()
    }

    pub fn total_duration_sec(&self) -> f32 {
        self.timeline.total_duration_sec
    }

    pub fn actor_count(&self) -> usize {
        self.actors.len()
    }

    pub fn audio_stream_file(&self) -> Option<&str> {
        self.audio_stream_file.as_deref()
    }

    pub fn audio_hash(&self) -> u32 {
        self.timeline.description.audio_hash
    }

    /// Evaluate the cutscene at `time_sec`, updating all actor vertices in `scene` and returning
    /// `(frame_state, camera_pose, dirty_scene_batch_indices)`.
    pub fn apply_at_time(
        &mut self,
        scene: &mut SceneData,
        time_sec: f32,
    ) -> Result<(CutsceneFrameState, CutsceneCameraPose, Vec<usize>), ViewerError> {
        let state = self.timeline.evaluate(time_sec);
        let shot_changed = self.last_shot_index != Some(state.shot_index);
        self.last_shot_index = Some(state.shot_index);

        let mut dirty_batches = Vec::new();
        for actor in &mut self.actors {
            if actor.has_clip(&state.clip_name) {
                let _ = actor.select_clip_by_name(&state.clip_name);
                actor.set_time_sec(state.shot_time_sec);
                actor.apply_to_scene(scene)?;
                dirty_batches.extend_from_slice(actor.animated_scene_batches());
            } else if shot_changed || time_sec == 0.0 {
                actor.hide_in_scene(scene);
                dirty_batches.extend_from_slice(actor.animated_scene_batches());
            }
        }

        let cam_hunk = HunkFile::parse(&self.camera_hunk_bytes)?;
        let cam_res = find_model_case_insensitive(&cam_hunk, &self.camera_model_name)?
            .ok_or_else(|| ViewerError::ModelNotFound(self.camera_model_name.clone()))?;
        let cam_model = Model::parse(&cam_res)?;
        let cam_clip = &self.camera_clips[state.camera_clip_index];
        let camera_pose = evaluate_cutscene_camera(&cam_model, cam_clip, state.shot_time_sec)?;

        Ok((state, camera_pose, dirty_batches))
    }
}

fn find_model_case_insensitive<'a>(
    hunk: &'a HunkFile<'a>,
    model_name: &str,
) -> Result<Option<back2frights_packfile::assets::Resource<'a>>, ViewerError> {
    for resource in hunk.resources() {
        let resource = resource?;
        if resource.class == b"RenderModelTemplate"
            && String::from_utf8_lossy(resource.name).eq_ignore_ascii_case(model_name)
        {
            return Ok(Some(resource));
        }
    }
    Ok(None)
}
