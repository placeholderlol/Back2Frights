use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use back2frights_packfile::{
    Packfile,
    assets::{
        CollisionWorld, EntityPlacement, HunkFile, LevelDescriptorEntry, LevelLightingDefaults,
        ManifestChain, Model, RegionGraph, SceneLighting, SkewParams, Texture2d, TextureFormat,
    },
    packfile_name_hash,
};
use bytemuck::{Pod, Zeroable};
use glam::{Mat3, Mat4, Vec3, Vec4};

use crate::{
    ViewerError,
    animation::{AnimatedBatchBinding, AnimatedModel},
    material::{DepthTest, MaterialSettings, ShaderTechnique},
    pc_material::PcDrawState,
    regions::resolve_explicit_region_indices,
    skewing::{
        SkewDrawSlice, SkewingAnimator, SkewingModelInstance, compute_bind_worlds,
        detect_skew_nodes,
    },
};

const MAX_HUNK_BYTES: usize = 128 * 1024 * 1024;

/// Selector identifying a `.hnk` archive entry inside `Packfile.dat`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HunkSelector {
    /// Zero-based entry index in `Packfile.dat`.
    Entry(usize),
    /// Hunk stem resolved as `pc/hunkfiles/{stem}.hnk` via `packfile_name_hash`.
    Hunk(String),
}

/// Source selector identifying either a `.hnk` hunk or a `.files` manifest chain.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SceneSource {
    Hunk(HunkSelector),
    Manifest(String),
}

impl HunkSelector {
    fn resolve_index<R: std::io::Read + std::io::Seek>(
        &self,
        archive: &Packfile<R>,
    ) -> Result<usize, ViewerError> {
        match self {
            Self::Entry(index) => Ok(archive.entry(*index)?.index),
            Self::Hunk(stem) => {
                let normalized = stem
                    .strip_suffix(".hnk")
                    .or_else(|| stem.strip_suffix(".HNK"))
                    .unwrap_or(stem);
                let path = format!("pc/hunkfiles/{normalized}.hnk");
                let hash = packfile_name_hash(path.as_bytes());
                Ok(archive.entry_by_hash(hash)?.index)
            }
        }
    }
}

/// Options for loading a renderable single-model scene from `Packfile.dat`.
#[derive(Clone, Debug)]
pub struct SceneLoadOptions {
    pub primary: HunkSelector,
    pub extra: Vec<HunkSelector>,
    pub model_name: Option<String>,
}

/// Options for loading a full level or region scene via manifests, hunks, and `EntityPlacement`.
#[derive(Clone, Debug)]
pub struct LevelLoadOptions {
    pub primary: SceneSource,
    pub extra: Vec<SceneSource>,
    pub locale: Option<String>,
    pub all_regions: bool,
    pub trigger_regions: bool,
    pub regions: Vec<String>,
    pub hide_gameplay_characters: bool,
}

/// Returns true if an `EntityPlacement` model stem represents a live gameplay character,
/// enemy, boss, NPC, or boss-fight hazard prop that should be hidden while an in-engine
/// cutscene is playing.
pub(crate) fn is_gameplay_character_stem(stem: &str) -> bool {
    let lower = stem.to_ascii_lowercase();
    lower.starts_with("boss")
        || lower.starts_with("enemy")
        || lower.starts_with("character")
        || lower.starts_with("npc")
        || lower.starts_with("player")
        || lower.ends_with("parcan")
}

/// Summary counters returned when assembling a level scene.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LevelLoadStats {
    pub hunks_loaded: usize,
    pub regions_loaded: usize,
    pub static_region_models: usize,
    pub placed_instances: usize,
    pub unique_models_used: usize,
    pub missing_models: Vec<String>,
}

/// Summary of a `RenderModelTemplate` found inside loaded hunks.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ModelSummary {
    pub name: String,
    pub draw_count: usize,
    pub total_batches: usize,
    pub total_triangles: u32,
    pub material_count: usize,
    pub skinned_draws: usize,
}

/// Summary of a `RenderTextureSet` found inside loaded hunks.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TextureSummary {
    pub resource_name: String,
    pub texture_name: String,
    pub width: u16,
    pub height: u16,
    pub mip_count: u16,
    pub format: TextureFormat,
}

/// Inventory of models and textures present in one or more hunks.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct HunkListing {
    pub models: Vec<ModelSummary>,
    pub textures: Vec<TextureSummary>,
}

/// Interleaved GPU vertex matching `shader.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct GpuVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

/// A decoded 2D texture with its full RGBA8 mip chain.
#[derive(Clone, Debug)]
pub struct SceneTexture {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub mips: Vec<Vec<u8>>,
}

/// A single draw batch ready for GPU upload.
#[derive(Clone, Debug)]
pub struct SceneBatch {
    pub draw_name: String,
    pub vertices: Vec<GpuVertex>,
    pub indices: Vec<u32>,
    pub diffuse_color: [f32; 4],
    pub texture_index: Option<usize>,
    pub texture_stem: Option<String>,
    pub region_index: Option<usize>,
}

/// Row-major D3D9 identity matrix.
pub const IDENTITY_TRANSFORM: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 1.0, 0.0, //
    0.0, 0.0, 0.0, 1.0, //
];

/// A model paired with a row-major D3D9 world transform (`v_world = v_local * M`).
#[derive(Clone, Copy, Debug)]
pub struct ModelInstance<'a> {
    pub model: &'a Model<'a>,
    pub world_transform: [f32; 16],
}

impl<'a> ModelInstance<'a> {
    /// Pair `model` with [`IDENTITY_TRANSFORM`].
    pub fn identity(model: &'a Model<'a>) -> Self {
        Self {
            model,
            world_transform: IDENTITY_TRANSFORM,
        }
    }
}

/// Decoded model geometry, materials, textures, and bounding volume.
#[derive(Clone, Debug)]
pub struct SceneData {
    pub model_name: String,
    pub batches: Vec<SceneBatch>,
    pub textures: Vec<SceneTexture>,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub center: [f32; 3],
    pub radius: f32,
    pub missing_textures: Vec<String>,
    pub region_graph: Option<RegionGraph>,
    pub region_names: Vec<String>,
    pub scene_lighting: Option<SceneLighting>,
    pub collision_world: Option<CollisionWorld>,
}

/// PC draw states and original resource identifiers for the generated scene.
#[derive(Clone, Debug, Default)]
pub struct SceneRenderData {
    pub materials: MaterialSettings,
    pub provenance: SceneProvenance,
    pub animation: Option<AnimatedModel>,
    pub skewing: Option<SkewingAnimator>,
    batch_bindings: Vec<AnimatedBatchBinding>,
}

/// Source information for the triangles contributed by each original batch.
#[derive(Clone, Debug)]
pub struct DrawSource {
    end_triangle: usize,
    pub model: String,
    pub instance_index: usize,
    pub draw: String,
    pub draw_index: usize,
    pub material_index: usize,
    pub effect: String,
    pub technique: Option<String>,
    pub draw_flags: u16,
    pub draw_queue: u16,
    pub cull_selector: u16,
}

impl std::fmt::Display for DrawSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "model {:?} instance {} draw {:?} #{} material #{} effect {:?} technique {:?} flags {:#06x} queue {} cull {}",
            self.model,
            self.instance_index,
            self.draw,
            self.draw_index,
            self.material_index,
            self.effect,
            self.technique,
            self.draw_flags,
            self.draw_queue,
            self.cull_selector
        )
    }
}

/// Original draw ranges indexed by viewer batch and triangle.
#[derive(Clone, Debug, Default)]
pub struct SceneProvenance {
    batches: Vec<Vec<DrawSource>>,
}

impl SceneProvenance {
    pub fn source(&self, batch_index: usize, triangle_index: usize) -> Option<&DrawSource> {
        let ranges = self.batches.get(batch_index)?;
        let index = ranges.partition_point(|range| range.end_triangle <= triangle_index);
        ranges.get(index)
    }
}

/// List all models and textures in the selected primary and extra hunks from `Packfile.dat`.
pub fn list_hunks_from_packfile(
    packfile_path: impl AsRef<Path>,
    primary: &HunkSelector,
    extra: &[HunkSelector],
) -> Result<HunkListing, ViewerError> {
    list_sources_from_packfile(
        packfile_path,
        &SceneSource::Hunk(primary.clone()),
        &extra
            .iter()
            .cloned()
            .map(SceneSource::Hunk)
            .collect::<Vec<_>>(),
        None,
    )
}

/// List all models and textures in the selected primary and extra sources (hunks or manifests).
pub fn list_sources_from_packfile(
    packfile_path: impl AsRef<Path>,
    primary: &SceneSource,
    extra: &[SceneSource],
    locale: Option<&str>,
) -> Result<HunkListing, ViewerError> {
    let mut archive = Packfile::open(packfile_path)?;
    let resolved = resolve_sources(&mut archive, primary, extra, locale)?;
    let buffers = read_entries(&mut archive, &resolved.entries)?;
    let refs: Vec<&[u8]> = buffers.iter().map(Vec::as_slice).collect();
    let (first, rest) = refs.split_first().ok_or(ViewerError::NoRenderableModel)?;
    list_hunks_from_bytes(first, rest)
}

/// List all models and textures from raw in-memory `.hnk` buffers.
pub fn list_hunks_from_bytes(
    primary_hunk: &[u8],
    extra_hunks: &[&[u8]],
) -> Result<HunkListing, ViewerError> {
    let mut listing = HunkListing::default();
    for bytes in std::iter::once(primary_hunk).chain(extra_hunks.iter().copied()) {
        let hunk = HunkFile::parse(bytes)?;
        for resource in hunk.resources() {
            let resource = resource?;
            if resource.class == b"RenderModelTemplate" {
                let model = Model::parse(&resource)?;
                let total_batches = model.draws().iter().map(|d| d.batches.len()).sum();
                let total_triangles = model
                    .draws()
                    .iter()
                    .flat_map(|d| d.batches.iter())
                    .map(|b| b.primitive_count)
                    .sum();
                let skinned_draws = model.draws().iter().filter(|d| d.is_skinned()).count();
                listing.models.push(ModelSummary {
                    name: String::from_utf8_lossy(resource.name).into_owned(),
                    draw_count: model.draws().len(),
                    total_batches,
                    total_triangles,
                    material_count: model.materials().len(),
                    skinned_draws,
                });
            } else if resource.class == b"RenderTextureSet" {
                let tex = Texture2d::parse(&resource)?;
                listing.textures.push(TextureSummary {
                    resource_name: String::from_utf8_lossy(resource.name).into_owned(),
                    texture_name: String::from_utf8_lossy(tex.name()).into_owned(),
                    width: tex.width(),
                    height: tex.height(),
                    mip_count: tex.mip_count(),
                    format: tex.format(),
                });
            }
        }
    }
    Ok(listing)
}

/// Tuple returned when loading a level together with its raw `.hnk` buffers for cutscene playback.
pub type LoadedLevelWithHunks = (SceneData, LevelLoadStats, SceneRenderData, Vec<Vec<u8>>);

impl SceneData {
    /// Load a `RenderModelTemplate` and all available textures from `Packfile.dat`.
    pub fn from_packfile(
        packfile_path: impl AsRef<Path>,
        options: &SceneLoadOptions,
    ) -> Result<Self, ViewerError> {
        Self::from_sources_packfile(
            packfile_path,
            &SceneSource::Hunk(options.primary.clone()),
            &options
                .extra
                .iter()
                .cloned()
                .map(SceneSource::Hunk)
                .collect::<Vec<_>>(),
            None,
            options.model_name.as_deref(),
        )
    }

    /// Load a single `RenderModelTemplate` from `Packfile.dat` using hunks or `.files` manifests.
    pub fn from_sources_packfile(
        packfile_path: impl AsRef<Path>,
        primary: &SceneSource,
        extra: &[SceneSource],
        locale: Option<&str>,
        model_name: Option<&str>,
    ) -> Result<Self, ViewerError> {
        Self::load_from_sources(packfile_path, primary, extra, locale, model_name, false)
            .map(|(scene, _)| scene)
    }

    /// Load a model together with PC draw-state overrides keyed to the assembled batches.
    pub fn from_sources_packfile_with_states(
        packfile_path: impl AsRef<Path>,
        primary: &SceneSource,
        extra: &[SceneSource],
        locale: Option<&str>,
        model_name: Option<&str>,
    ) -> Result<(Self, SceneRenderData), ViewerError> {
        Self::load_from_sources(packfile_path, primary, extra, locale, model_name, true)
    }

    /// Load a single model together with optional PC draw-state overrides and skeletal animation data.
    pub fn load_from_sources(
        packfile_path: impl AsRef<Path>,
        primary: &SceneSource,
        extra: &[SceneSource],
        locale: Option<&str>,
        model_name: Option<&str>,
        use_pc_states: bool,
    ) -> Result<(Self, SceneRenderData), ViewerError> {
        let mut archive = Packfile::open(packfile_path)?;
        let resolved = resolve_sources(&mut archive, primary, extra, locale)?;
        let mut buffers = read_entries(&mut archive, &resolved.entries)?;
        let refs: Vec<&[u8]> = buffers.iter().map(Vec::as_slice).collect();
        let (first, rest) = refs.split_first().ok_or(ViewerError::NoRenderableModel)?;
        let (scene, mut render_data) =
            Self::build_from_hunks(first, rest, model_name, use_pc_states)?;
        let primary_hunk = buffers.remove(0);
        let bindings = std::mem::take(&mut render_data.batch_bindings);
        render_data.animation = Some(AnimatedModel::from_hunk_bytes(
            primary_hunk,
            scene.model_name.clone(),
            bindings,
        )?);
        Ok((scene, render_data))
    }

    /// Load a full level or region scene from `Packfile.dat` using manifests, hunks, and `EntityPlacement`.
    pub fn from_level_packfile(
        packfile_path: impl AsRef<Path>,
        options: &LevelLoadOptions,
    ) -> Result<(Self, LevelLoadStats), ViewerError> {
        Self::load_level_packfile(packfile_path, options, false)
            .map(|(scene, stats, _, _)| (scene, stats))
    }

    /// Load a level together with PC draw-state overrides keyed to the assembled batches.
    pub fn from_level_packfile_with_states(
        packfile_path: impl AsRef<Path>,
        options: &LevelLoadOptions,
    ) -> Result<(Self, LevelLoadStats, SceneRenderData), ViewerError> {
        Self::load_level_packfile(packfile_path, options, true)
            .map(|(scene, stats, data, _)| (scene, stats, data))
    }

    /// Load a level together with PC draw-state overrides and the raw loaded `.hnk` buffers
    /// (used for cutscene discovery, skeleton cameras, and animated actors).
    pub fn from_level_packfile_with_states_and_hunks(
        packfile_path: impl AsRef<Path>,
        options: &LevelLoadOptions,
    ) -> Result<LoadedLevelWithHunks, ViewerError> {
        Self::load_level_packfile(packfile_path, options, true)
    }

    fn load_level_packfile(
        packfile_path: impl AsRef<Path>,
        options: &LevelLoadOptions,
        use_pc_states: bool,
    ) -> Result<LoadedLevelWithHunks, ViewerError> {
        let mut archive = Packfile::open(packfile_path)?;
        let locale = options.locale.as_deref();
        let resolved = resolve_sources(&mut archive, &options.primary, &options.extra, locale)?;
        let mut entries = resolved.entries;
        let mut aliases = resolved.aliases;
        let scene_name = resolved.scene_name;
        let mut buffers = read_entries(&mut archive, &entries)?;

        let mut seen_entries: HashSet<usize> = entries.iter().copied().collect();
        let root_graph = extract_region_graph_from_buffers(&buffers)?;

        if !options.regions.is_empty() {
            if let Some(graph) = &root_graph {
                let region_names: Vec<String> =
                    graph.regions.iter().map(|r| r.filename.clone()).collect();
                let target_indices =
                    resolve_explicit_region_indices(&region_names, Some(graph), &options.regions)?;
                for reg_idx in target_indices {
                    let spec = &graph.regions[reg_idx];
                    load_region_spec(
                        &mut archive,
                        spec,
                        locale,
                        &mut seen_entries,
                        &mut entries,
                        &mut aliases,
                        &mut buffers,
                    )?;
                }
            } else {
                let stems = collect_level_region_stems(&buffers)?;
                let target_indices =
                    resolve_explicit_region_indices(&stems, None, &options.regions)?;
                for reg_idx in target_indices {
                    load_region_stem(
                        &mut archive,
                        &stems[reg_idx],
                        locale,
                        &mut seen_entries,
                        &mut entries,
                        &mut aliases,
                        &mut buffers,
                    )?;
                }
            }
        } else if options.all_regions || options.trigger_regions {
            if let Some(graph) = &root_graph {
                for spec in &graph.regions {
                    load_region_spec(
                        &mut archive,
                        spec,
                        locale,
                        &mut seen_entries,
                        &mut entries,
                        &mut aliases,
                        &mut buffers,
                    )?;
                }
            } else {
                let region_stems = collect_level_region_stems(&buffers)?;
                for stem in region_stems {
                    load_region_stem(
                        &mut archive,
                        &stem,
                        locale,
                        &mut seen_entries,
                        &mut entries,
                        &mut aliases,
                        &mut buffers,
                    )?;
                }
            }
        }

        let level_descriptor = load_level_descriptor(&mut archive, &scene_name);
        let refs: Vec<&[u8]> = buffers.iter().map(Vec::as_slice).collect();
        let (scene, stats, render_data) = Self::build_level_hunks_with_lighting(
            &refs,
            &aliases,
            scene_name,
            use_pc_states,
            level_descriptor,
            options.hide_gameplay_characters,
        )?;
        Ok((scene, stats, render_data, buffers))
    }

    /// Append a dedicated animated actor model (such as a cutscene actor) into this scene,
    /// returning an [`AnimatedModel`] bound to its newly appended batches.
    pub fn append_animated_model_from_hunk(
        &mut self,
        render_data: &mut SceneRenderData,
        hunk_bytes: &[u8],
        model_name: &str,
        use_pc_states: bool,
    ) -> Result<crate::animation::AnimatedModel, ViewerError> {
        let mut texture_map: HashMap<String, usize> = self
            .textures
            .iter()
            .enumerate()
            .map(|(idx, tex)| (tex.name.to_ascii_lowercase(), idx))
            .collect();
        collect_textures(hunk_bytes, &mut self.textures, &mut texture_map)?;

        let hunk = HunkFile::parse(hunk_bytes)?;
        let mut found_model = None;
        for resource in hunk.resources() {
            let resource = resource?;
            if resource.class == b"RenderModelTemplate"
                && String::from_utf8_lossy(resource.name).eq_ignore_ascii_case(model_name)
            {
                let exact = String::from_utf8_lossy(resource.name).into_owned();
                found_model = Some((exact, Model::parse(&resource)?));
                break;
            }
        }
        let (exact_name, model) =
            found_model.ok_or_else(|| ViewerError::ModelNotFound(model_name.to_owned()))?;

        let mut bindings = Vec::new();
        let xform = InstanceTransform::from_row_major(&IDENTITY_TRANSFORM);
        let mut dummy_min = [f32::INFINITY; 3];
        let mut dummy_max = [f32::NEG_INFINITY; 3];

        for (draw_idx, draw) in model.draws().iter().enumerate() {
            for (batch_idx, batch) in draw.batches.iter().enumerate() {
                let decoded = model.decode_batch_vertices(draw_idx, batch_idx)?;
                if decoded.is_empty() {
                    continue;
                }
                let material = &model.materials()[batch.material_index];
                let texture_stem = material.diffuse_texture_stem();
                let texture_index = texture_stem
                    .and_then(|stem| texture_map.get(&stem.to_ascii_lowercase()).copied());
                let diffuse_color = material.diffuse_color();

                let scene_batch_index = self.batches.len();
                let mut scene_batch = SceneBatch {
                    draw_name: format!("{exact_name}::{}", draw.name),
                    vertices: Vec::new(),
                    indices: Vec::new(),
                    diffuse_color,
                    texture_index,
                    texture_stem: texture_stem.map(str::to_owned),
                    region_index: None,
                };
                append_geometry(
                    &mut scene_batch,
                    &decoded,
                    &xform,
                    &mut dummy_min,
                    &mut dummy_max,
                );
                self.batches.push(scene_batch);

                if use_pc_states {
                    let secondary_index = material
                        .texture_stem("glossTex")
                        .or_else(|| material.texture_stem("reflectionTex"))
                        .and_then(|stem| texture_map.get(&stem.to_ascii_lowercase()).copied());
                    if let Some(pc_state) = PcDrawState::from_draw_and_material(
                        draw,
                        material,
                        model.scene_link_offset() == 0,
                        secondary_index,
                    ) {
                        render_data
                            .materials
                            .batch_overrides
                            .insert(scene_batch_index, pc_state.material_state());
                    }
                    render_data.provenance.batches.push(vec![DrawSource {
                        end_triangle: self.batches[scene_batch_index].indices.len() / 3,
                        model: exact_name.clone(),
                        instance_index: 0,
                        draw: draw.name.to_owned(),
                        draw_index: draw_idx,
                        material_index: batch.material_index,
                        effect: material.shader_name.to_owned(),
                        technique: material.technique_name.map(str::to_owned),
                        draw_flags: draw.flags as u16,
                        draw_queue: draw.render_queue,
                        cull_selector: draw.cull_selector(),
                    }]);
                }

                bindings.push(AnimatedBatchBinding {
                    draw_index: draw_idx,
                    batch_index: batch_idx,
                    scene_batch_index,
                });
            }
        }

        crate::animation::AnimatedModel::from_hunk_bytes(hunk_bytes.to_vec(), exact_name, bindings)
    }

    /// Assemble a level scene from raw in-memory `.hnk` buffers and optional `(original, alias)` pairs.
    pub fn from_level_hunk_bytes(
        hunk_buffers: &[&[u8]],
        aliases: &[(String, String)],
        scene_name: String,
    ) -> Result<(Self, LevelLoadStats), ViewerError> {
        Self::build_level_hunks_with_lighting(hunk_buffers, aliases, scene_name, false, None, false)
            .map(|(scene, stats, _)| (scene, stats))
    }

    fn build_level_hunks_with_lighting(
        hunk_buffers: &[&[u8]],
        aliases: &[(String, String)],
        scene_name: String,
        use_pc_states: bool,
        level_descriptor: Option<LevelDescriptorEntry>,
        hide_gameplay_characters: bool,
    ) -> Result<(Self, LevelLoadStats, SceneRenderData), ViewerError> {
        let mut textures = Vec::new();
        let mut texture_map: HashMap<String, usize> = HashMap::new();
        let mut parsed_hunks = Vec::with_capacity(hunk_buffers.len());
        let mut models: Vec<(String, Model<'_>)> = Vec::new();
        let mut model_map: HashMap<String, usize> = HashMap::new();

        for bytes in hunk_buffers {
            collect_textures(bytes, &mut textures, &mut texture_map)?;
            let hunk = HunkFile::parse(bytes)?;
            for resource in hunk.resources() {
                let resource = resource?;
                if resource.class == b"RenderModelTemplate" {
                    let name = String::from_utf8_lossy(resource.name).into_owned();
                    let key = name.to_ascii_lowercase();
                    let model = Model::parse(&resource)?;
                    if let std::collections::hash_map::Entry::Vacant(slot) = model_map.entry(key) {
                        let idx = models.len();
                        slot.insert(idx);
                        models.push((name, model));
                    }
                }
            }
            parsed_hunks.push(hunk);
        }

        apply_texture_aliases(&mut texture_map, aliases);
        apply_model_aliases(&mut model_map, aliases);

        let region_graph = extract_region_graph_from_hunks(&parsed_hunks)?;
        let region_names: Vec<String> = region_graph
            .as_ref()
            .map(|graph| graph.regions.iter().map(|r| r.filename.clone()).collect())
            .unwrap_or_default();
        let mut region_lookup: HashMap<String, usize> = HashMap::new();
        if let Some(graph) = &region_graph {
            for (idx, spec) in graph.regions.iter().enumerate() {
                region_lookup
                    .entry(spec.filename.to_ascii_lowercase())
                    .or_insert(idx);
                if let Some(placement_set) = &spec.placement_set_filename {
                    region_lookup
                        .entry(placement_set.to_ascii_lowercase())
                        .or_insert(idx);
                }
            }
        }

        let mut instances: Vec<ModelInstance<'_>> = Vec::new();
        let mut instance_regions: Vec<Option<usize>> = Vec::new();
        let mut instance_is_level_geometry: Vec<bool> = Vec::new();
        let mut seen_region_models: HashSet<String> = HashSet::new();
        let mut loaded_regions = HashSet::new();
        let mut used_model_indices: HashSet<usize> = HashSet::new();
        let mut missing_model_set: HashSet<String> = HashSet::new();
        let mut stats = LevelLoadStats {
            hunks_loaded: hunk_buffers.len(),
            ..LevelLoadStats::default()
        };

        let level_defaults = level_descriptor.as_ref().map(|d| d.defaults);
        let skew_params = level_descriptor
            .as_ref()
            .map(|d| d.skew)
            .unwrap_or_default();
        let sky_model_name = level_descriptor
            .as_ref()
            .and_then(|d| d.sky_model_name.as_deref());
        let mut scene_lighting = SceneLighting {
            defaults: level_defaults.unwrap_or_default(),
            directional_zones: Vec::new(),
            point_lights: Vec::new(),
            spot_lights: Vec::new(),
        };
        let mut has_lighting_sources = level_defaults.is_some();

        for hunk in &parsed_hunks {
            for resource in hunk.resources() {
                let resource = resource?;
                if resource.class != b"EntityPlacement" {
                    continue;
                }
                let placement = EntityPlacement::parse(&resource)?;
                if let Ok(parsed_lights) =
                    SceneLighting::from_placements(&placement, scene_lighting.defaults)
                    && (!parsed_lights.directional_zones.is_empty()
                        || !parsed_lights.point_lights.is_empty()
                        || !parsed_lights.spot_lights.is_empty())
                {
                    has_lighting_sources = true;
                    scene_lighting
                        .directional_zones
                        .extend(parsed_lights.directional_zones);
                    scene_lighting
                        .point_lights
                        .extend(parsed_lights.point_lights);
                    scene_lighting.spot_lights.extend(parsed_lights.spot_lights);
                }
                let placement_name = String::from_utf8_lossy(resource.name);
                let region_index = region_lookup
                    .get(&placement_name.to_ascii_lowercase())
                    .copied();

                let mut terrain_stems = vec![placement_name.as_ref()];
                if let (Some(graph), Some(reg_idx)) = (&region_graph, region_index) {
                    let spec = &graph.regions[reg_idx];
                    terrain_stems.push(spec.filename.as_str());
                    if let Some(pset) = spec.placement_set_filename.as_deref() {
                        terrain_stems.push(pset);
                    }
                }
                for base_stem in terrain_stems {
                    for suffix in ["", "_skewing"] {
                        let candidate = format!("{base_stem}{suffix}");
                        let key = candidate.to_ascii_lowercase();
                        if seen_region_models.insert(key.clone())
                            && let Some(&model_idx) = model_map.get(&key)
                            && !models[model_idx].1.draws().is_empty()
                        {
                            instances.push(ModelInstance::identity(&models[model_idx].1));
                            instance_regions.push(region_index);
                            instance_is_level_geometry.push(true);
                            loaded_regions.insert(placement_name.to_ascii_lowercase());
                            used_model_indices.insert(model_idx);
                            stats.static_region_models += 1;
                        }
                    }
                }

                for entity in placement.entities() {
                    let Some(stem) = entity.primary_model_stem() else {
                        continue;
                    };
                    if hide_gameplay_characters && is_gameplay_character_stem(stem) {
                        continue;
                    }
                    let key = stem.to_ascii_lowercase();
                    if let Some(&model_idx) = model_map.get(&key) {
                        let world_transform =
                            entity.d3d9_world_transform().unwrap_or(IDENTITY_TRANSFORM);
                        instances.push(ModelInstance {
                            model: &models[model_idx].1,
                            world_transform,
                        });
                        instance_regions.push(region_index);
                        instance_is_level_geometry.push(false);
                        used_model_indices.insert(model_idx);
                        stats.placed_instances += 1;
                    } else if missing_model_set.insert(key) {
                        stats.missing_models.push(stem.to_owned());
                    }
                }
            }
        }

        if instances.is_empty() {
            return Err(ViewerError::NoRenderableLevel);
        }

        // Load level skybox from EntityStaticLevelDescriptor::m_szSkyGraphicsModelName
        // (Scooby.exe FUN_004c7046 -> FUN_004a6a60 -> FUN_004aa4a0).
        let mut skybox_instance_index = None;
        if let Some(sky_stem) = sky_model_name
            && let Some(&sky_idx) = model_map.get(&sky_stem.to_ascii_lowercase())
            && !models[sky_idx].1.draws().is_empty()
        {
            skybox_instance_index = Some(instances.len());
            instances.push(ModelInstance::identity(&models[sky_idx].1));
            instance_regions.push(None);
            instance_is_level_geometry.push(false);
            used_model_indices.insert(sky_idx);
        }

        stats.unique_models_used = used_model_indices.len();
        stats.regions_loaded = loaded_regions.len();
        let mut missing_textures = HashSet::new();
        let (mut scene, materials) = Self::build_model_instances_with_options(
            scene_name,
            &instances,
            Some(&instance_regions),
            Some(&instance_is_level_geometry),
            skybox_instance_index,
            skew_params,
            textures,
            &texture_map,
            &mut missing_textures,
            use_pc_states,
        )?;
        scene.region_graph = region_graph;
        scene.region_names = region_names;
        scene.scene_lighting = has_lighting_sources.then_some(scene_lighting);
        scene.collision_world = crate::collision::extract_level_collision(&parsed_hunks, aliases)?;
        Ok((scene, stats, materials))
    }

    /// Load a `RenderModelTemplate` and all available textures from raw in-memory `.hnk` buffers.
    pub fn from_hunk_bytes(
        primary_hunk: &[u8],
        extra_hunks: &[&[u8]],
        model_name: Option<&str>,
    ) -> Result<Self, ViewerError> {
        Self::build_from_hunks(primary_hunk, extra_hunks, model_name, false).map(|(scene, _)| scene)
    }

    fn build_from_hunks(
        primary_hunk: &[u8],
        extra_hunks: &[&[u8]],
        model_name: Option<&str>,
        use_pc_states: bool,
    ) -> Result<(Self, SceneRenderData), ViewerError> {
        let mut textures = Vec::new();
        let mut texture_map: HashMap<String, usize> = HashMap::new();

        for bytes in std::iter::once(primary_hunk).chain(extra_hunks.iter().copied()) {
            collect_textures(bytes, &mut textures, &mut texture_map)?;
        }

        let primary = HunkFile::parse(primary_hunk)?;
        let (resolved_name, model) = select_model(&primary, model_name)?;
        let mut parsed_hunks = vec![primary];
        for bytes in extra_hunks {
            parsed_hunks.push(HunkFile::parse(bytes)?);
        }
        let mut missing_set = HashSet::new();

        let (mut scene, render_data) = Self::build_model_instances(
            resolved_name.clone(),
            &[ModelInstance::identity(&model)],
            textures,
            &texture_map,
            &mut missing_set,
            use_pc_states,
        )?;
        scene.collision_world =
            crate::collision::extract_single_model_collision(&parsed_hunks, &resolved_name)?;
        Ok((scene, render_data))
    }

    /// Build a [`SceneData`] from a single parsed [`Model`] and pre-loaded textures.
    pub fn from_model(
        model_name: String,
        model: &Model<'_>,
        textures: Vec<SceneTexture>,
        texture_map: &HashMap<String, usize>,
    ) -> Result<Self, ViewerError> {
        let mut missing_set = HashSet::new();
        Self::from_model_instances(
            model_name,
            &[ModelInstance::identity(model)],
            textures,
            texture_map,
            &mut missing_set,
        )
    }

    /// Build a [`SceneData`] from transformed model instances, merging batches that share
    /// the same `(texture_index, diffuse_color)` state.
    pub fn from_model_instances(
        scene_name: String,
        instances: &[ModelInstance<'_>],
        textures: Vec<SceneTexture>,
        texture_map: &HashMap<String, usize>,
        missing_textures: &mut HashSet<String>,
    ) -> Result<Self, ViewerError> {
        Self::build_model_instances(
            scene_name,
            instances,
            textures,
            texture_map,
            missing_textures,
            false,
        )
        .map(|(scene, _)| scene)
    }

    fn build_model_instances(
        scene_name: String,
        instances: &[ModelInstance<'_>],
        textures: Vec<SceneTexture>,
        texture_map: &HashMap<String, usize>,
        missing_textures: &mut HashSet<String>,
        use_pc_states: bool,
    ) -> Result<(Self, SceneRenderData), ViewerError> {
        Self::build_model_instances_with_regions(
            scene_name,
            instances,
            None,
            textures,
            texture_map,
            missing_textures,
            use_pc_states,
        )
    }

    fn build_model_instances_with_regions(
        scene_name: String,
        instances: &[ModelInstance<'_>],
        instance_regions: Option<&[Option<usize>]>,
        textures: Vec<SceneTexture>,
        texture_map: &HashMap<String, usize>,
        missing_textures: &mut HashSet<String>,
        use_pc_states: bool,
    ) -> Result<(Self, SceneRenderData), ViewerError> {
        Self::build_model_instances_with_options(
            scene_name,
            instances,
            instance_regions,
            None,
            None,
            SkewParams::default(),
            textures,
            texture_map,
            missing_textures,
            use_pc_states,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build_model_instances_with_options(
        scene_name: String,
        instances: &[ModelInstance<'_>],
        instance_regions: Option<&[Option<usize>]>,
        level_geometry_flags: Option<&[bool]>,
        skybox_instance_index: Option<usize>,
        skew_params: SkewParams,
        textures: Vec<SceneTexture>,
        texture_map: &HashMap<String, usize>,
        missing_textures: &mut HashSet<String>,
        use_pc_states: bool,
    ) -> Result<(Self, SceneRenderData), ViewerError> {
        let mut batches: Vec<SceneBatch> = Vec::new();
        let mut batch_lookup = HashMap::new();
        let mut render_data = SceneRenderData::default();
        let mut skewing_animator = SkewingAnimator::default();
        let mut scene_missing_textures = Vec::new();
        let mut bounds_min = [f32::INFINITY; 3];
        let mut bounds_max = [f32::NEG_INFINITY; 3];
        let mut vertex_count = 0usize;

        for (instance_index, instance) in instances.iter().enumerate() {
            let is_skybox = skybox_instance_index == Some(instance_index);
            let is_level_geometry = level_geometry_flags
                .and_then(|flags| flags.get(instance_index).copied())
                .unwrap_or(false);
            let region_index = instance_regions
                .and_then(|regions| regions.get(instance_index).copied())
                .flatten();
            let xform = InstanceTransform::from_row_major(&instance.world_transform);

            let mut skew_state = if !is_skybox {
                detect_skew_nodes(instance.model).map(|(parents, base_locals, skew_nodes)| {
                    let bind_worlds = compute_bind_worlds(&parents, &base_locals);
                    (parents, base_locals, skew_nodes, bind_worlds, Vec::new())
                })
            } else {
                None
            };

            for (draw_idx, draw) in instance.model.draws().iter().enumerate() {
                for (batch_idx, batch) in draw.batches.iter().enumerate() {
                    // `decode_batch_vertices` already transforms vertices into bind-pose model
                    // space using `bind_pose_world_matrices`, so applying `instance.world_transform`
                    // computes `v_local * node_world * instance_world`.
                    let decoded = instance.model.decode_batch_vertices(draw_idx, batch_idx)?;
                    if decoded.is_empty() {
                        continue;
                    }

                    let material = &instance.model.materials()[batch.material_index];
                    let diffuse_color = if use_pc_states {
                        // Scooby.exe overrides per-draw diffuseColour to 0xFFFFFFFF during
                        // model instantiation (0x4a3486 / 0x4a34f9 -> 0x4a5b00).
                        [1.0, 1.0, 1.0, 1.0]
                    } else {
                        material.diffuse_color()
                    };
                    let mut lookup_stem = |stem: &str, ignore_white: bool| -> Option<usize> {
                        let found = lookup_texture(texture_map, stem);
                        if found.is_none()
                            && !(ignore_white && stem.eq_ignore_ascii_case("white"))
                            && missing_textures.insert(stem.to_ascii_lowercase())
                        {
                            scene_missing_textures.push(stem.to_owned());
                        }
                        found
                    };
                    let (texture_stem, secondary_stem, ignore_missing_secondary_white) =
                        if use_pc_states && material.shader_name.eq_ignore_ascii_case("waterwii") {
                            (
                                material.texture_stem("overlayTex"),
                                material.texture_stem("reflectionTex"),
                                false,
                            )
                        } else if use_pc_states
                            && (material
                                .shader_name
                                .eq_ignore_ascii_case("diffuse_specular")
                                || material
                                    .shader_name
                                    .eq_ignore_ascii_case("diffuse_specular_outline"))
                        {
                            (
                                material.diffuse_texture_stem(),
                                material.texture_stem("glossTex"),
                                true,
                            )
                        } else {
                            (material.diffuse_texture_stem(), None, false)
                        };
                    let texture_index = texture_stem.and_then(|stem| lookup_stem(stem, false));
                    let secondary_texture_index = secondary_stem
                        .and_then(|stem| lookup_stem(stem, ignore_missing_secondary_white));
                    let pc_state = if use_pc_states {
                        PcDrawState::from_draw_and_material(
                            draw,
                            material,
                            instance.model.scene_link_offset() == 0,
                            secondary_texture_index,
                        )
                    } else {
                        None
                    };

                    let color_key = [
                        diffuse_color[0].to_bits(),
                        diffuse_color[1].to_bits(),
                        diffuse_color[2].to_bits(),
                        diffuse_color[3].to_bits(),
                    ];
                    // Blended, skybox, and skewing geometry need isolated batches.
                    let can_merge = !is_skybox
                        && skew_state.is_none()
                        && pc_state.is_none_or(|state| state.queue.writes_opaque_color());
                    let missing_stem = if use_pc_states && texture_index.is_none() {
                        texture_stem
                    } else {
                        None
                    };
                    let merge_key = (
                        region_index,
                        is_level_geometry,
                        texture_index,
                        color_key,
                        pc_state,
                        missing_stem,
                    );
                    let existing = if can_merge {
                        batch_lookup.get(&merge_key).copied()
                    } else {
                        None
                    };
                    let target_idx = existing.unwrap_or_else(|| {
                        let idx = batches.len();
                        if can_merge {
                            batch_lookup.insert(merge_key, idx);
                        }
                        if let Some(state) = pc_state {
                            let mut mat_state = state.material_state();
                            if is_level_geometry
                                && !is_skybox
                                && mat_state.lighting == crate::material::MaterialLighting::Preview
                            {
                                mat_state.lighting = crate::material::MaterialLighting::LevelLit;
                            }
                            if is_skybox {
                                mat_state.sky_follow_camera = true;
                                mat_state.shader = ShaderTechnique::Sky;
                                mat_state.render_order = -100;
                                mat_state.depth_test = DepthTest::Always;
                                mat_state.depth_write = Some(false);
                            }
                            render_data.materials.batch_overrides.insert(idx, mat_state);
                        } else if is_skybox {
                            render_data.materials.batch_overrides.insert(
                                idx,
                                crate::material::MaterialState {
                                    sky_follow_camera: true,
                                    shader: ShaderTechnique::Sky,
                                    render_order: -100,
                                    depth_test: DepthTest::Always,
                                    depth_write: Some(false),
                                    ..Default::default()
                                },
                            );
                        }
                        batches.push(SceneBatch {
                            draw_name: draw.name.to_owned(),
                            vertices: Vec::new(),
                            indices: Vec::new(),
                            diffuse_color,
                            texture_index,
                            texture_stem: texture_stem.map(str::to_owned),
                            region_index,
                        });
                        if use_pc_states {
                            render_data.provenance.batches.push(Vec::new());
                        }
                        idx
                    });
                    let vertex_start = batches[target_idx].vertices.len();
                    let mut dummy_min = [f32::INFINITY; 3];
                    let mut dummy_max = [f32::NEG_INFINITY; 3];
                    append_geometry(
                        &mut batches[target_idx],
                        &decoded,
                        &xform,
                        if is_skybox {
                            &mut dummy_min
                        } else {
                            &mut bounds_min
                        },
                        if is_skybox {
                            &mut dummy_max
                        } else {
                            &mut bounds_max
                        },
                    );
                    if let Some((_, _, _, ref bind_worlds, ref mut slices)) = skew_state
                        && let Some(node_index) = instance.model.draw_node_index(draw_idx)
                        && node_index < bind_worlds.len()
                    {
                        slices.push(SkewDrawSlice {
                            scene_batch_index: target_idx,
                            vertex_start,
                            node_index,
                            inv_bind_world: bind_worlds[node_index].inverse(),
                            base_vertices: batches[target_idx].vertices[vertex_start..].to_vec(),
                        });
                    }
                    if instances.len() == 1 {
                        render_data.batch_bindings.push(AnimatedBatchBinding {
                            draw_index: draw_idx,
                            batch_index: batch_idx,
                            scene_batch_index: target_idx,
                        });
                    }
                    if use_pc_states {
                        render_data.provenance.batches[target_idx].push(DrawSource {
                            end_triangle: batches[target_idx].indices.len() / 3,
                            model: String::from_utf8_lossy(instance.model.name()).into_owned(),
                            instance_index,
                            draw: draw.name.to_owned(),
                            draw_index: draw_idx,
                            material_index: batch.material_index,
                            effect: material.shader_name.to_owned(),
                            technique: material.technique_name.map(str::to_owned),
                            draw_flags: draw.flags as u16,
                            draw_queue: draw.render_queue,
                            cull_selector: draw.cull_selector(),
                        });
                    }
                    vertex_count += decoded.len();
                }
            }
            if let Some((parents, base_locals, skew_nodes, _, slices)) = skew_state
                && !slices.is_empty()
            {
                skewing_animator.push_instance(SkewingModelInstance {
                    parents,
                    base_locals,
                    skew_nodes,
                    slices,
                    params: skew_params,
                });
            }
        }

        if !skewing_animator.is_empty() {
            render_data.skewing = Some(skewing_animator);
        }

        if vertex_count == 0 || batches.is_empty() {
            return Err(ViewerError::EmptyModel(scene_name));
        }

        let center = [
            0.5 * (bounds_min[0] + bounds_max[0]),
            0.5 * (bounds_min[1] + bounds_max[1]),
            0.5 * (bounds_min[2] + bounds_max[2]),
        ];
        let dx = bounds_max[0] - bounds_min[0];
        let dy = bounds_max[1] - bounds_min[1];
        let dz = bounds_max[2] - bounds_min[2];
        let radius = (0.5 * (dx * dx + dy * dy + dz * dz).sqrt()).max(1e-3);

        let scene = Self {
            model_name: scene_name,
            batches,
            textures,
            bounds_min,
            bounds_max,
            center,
            radius,
            missing_textures: scene_missing_textures,
            region_graph: None,
            region_names: Vec::new(),
            scene_lighting: None,
            collision_world: None,
        };
        Ok((scene, render_data))
    }
}

fn append_geometry(
    batch: &mut SceneBatch,
    vertices: &[back2frights_packfile::assets::DecodedVertex],
    transform: &InstanceTransform,
    bounds_min: &mut [f32; 3],
    bounds_max: &mut [f32; 3],
) {
    let base_vertex = batch.vertices.len() as u32;
    batch.vertices.reserve(vertices.len());
    batch.indices.reserve(vertices.len());
    for vertex in vertices {
        let position = transform.transform_position(vertex.position);
        for axis in 0..3 {
            bounds_min[axis] = bounds_min[axis].min(position[axis]);
            bounds_max[axis] = bounds_max[axis].max(position[axis]);
        }
        batch.vertices.push(GpuVertex {
            position,
            normal: transform.transform_normal(vertex.normal),
            uv: vertex.uv,
            color: vertex.color,
        });
    }
    let offsets = if transform.flip_winding {
        [0, 2, 1]
    } else {
        [0, 1, 2]
    };
    for triangle in 0..(vertices.len() as u32 / 3) {
        let start = base_vertex + triangle * 3;
        batch.indices.extend(offsets.map(|offset| start + offset));
    }
}

struct InstanceTransform {
    matrix: Mat4,
    normal_matrix: Option<Mat3>,
    flip_winding: bool,
}

impl InstanceTransform {
    /// Precompute position, inverse-transpose normal, and winding-flip transforms from a
    /// row-major D3D9 4x4 matrix.
    fn from_row_major(m: &[f32; 16]) -> Self {
        // Row-vector `v_row * M_row` equals `M_col * v_col` when `M_col` stores `M_row`'s rows
        // as its columns.
        let matrix = Mat4::from_cols_array(m);
        let upper = Mat3::from_cols_array(&[
            m[0], m[1], m[2], //
            m[4], m[5], m[6], //
            m[8], m[9], m[10], //
        ]);
        let det = upper.determinant();
        let flip_winding = det < 0.0;
        let normal_matrix =
            (det.is_finite() && det.abs() > 1e-8).then(|| upper.inverse().transpose());
        Self {
            matrix,
            normal_matrix,
            flip_winding,
        }
    }

    fn transform_position(&self, p: [f32; 3]) -> [f32; 3] {
        let v = self.matrix * Vec4::new(p[0], p[1], p[2], 1.0);
        [v.x, v.y, v.z]
    }

    fn transform_normal(&self, n: [f32; 3]) -> [f32; 3] {
        let Some(nm) = self.normal_matrix else {
            return [0.0, 1.0, 0.0];
        };
        let transformed = nm * Vec3::from_array(n);
        let len_sq = transformed.length_squared();
        if len_sq.is_finite() && len_sq > 1e-12 {
            (transformed / len_sq.sqrt()).to_array()
        } else {
            [0.0, 1.0, 0.0]
        }
    }
}

struct ResolvedSources {
    entries: Vec<usize>,
    aliases: Vec<(String, String)>,
    scene_name: String,
}

fn resolve_sources<R: std::io::Read + std::io::Seek>(
    archive: &mut Packfile<R>,
    primary: &SceneSource,
    extra: &[SceneSource],
    locale: Option<&str>,
) -> Result<ResolvedSources, ViewerError> {
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    let mut aliases = Vec::new();

    for source in std::iter::once(primary).chain(extra.iter()) {
        match source {
            SceneSource::Hunk(selector) => {
                let idx = selector.resolve_index(archive)?;
                if seen.insert(idx) {
                    entries.push(idx);
                }
            }
            SceneSource::Manifest(stem) => {
                let chain = ManifestChain::resolve(archive, stem, locale)?;
                aliases.extend(chain.aliases().iter().cloned());
                for hunk in chain.hunkfiles() {
                    if seen.insert(hunk.entry_index) {
                        entries.push(hunk.entry_index);
                    }
                }
            }
        }
    }

    let scene_name = match primary {
        SceneSource::Hunk(HunkSelector::Hunk(stem)) => stem.clone(),
        SceneSource::Hunk(HunkSelector::Entry(idx)) => format!("entry_{idx}"),
        SceneSource::Manifest(stem) => stem.clone(),
    };

    Ok(ResolvedSources {
        entries,
        aliases,
        scene_name,
    })
}

fn read_entries<R: std::io::Read + std::io::Seek>(
    archive: &mut Packfile<R>,
    entries: &[usize],
) -> Result<Vec<Vec<u8>>, ViewerError> {
    let mut buffers = Vec::with_capacity(entries.len());
    for &idx in entries {
        buffers.push(archive.read_entry(idx, MAX_HUNK_BYTES)?);
    }
    Ok(buffers)
}

fn extract_region_graph_from_buffers(
    hunk_buffers: &[Vec<u8>],
) -> Result<Option<RegionGraph>, ViewerError> {
    let mut parsed_hunks = Vec::with_capacity(hunk_buffers.len());
    for bytes in hunk_buffers {
        parsed_hunks.push(HunkFile::parse(bytes)?);
    }
    extract_region_graph_from_hunks(&parsed_hunks)
}

fn extract_region_graph_from_hunks(
    parsed_hunks: &[HunkFile<'_>],
) -> Result<Option<RegionGraph>, ViewerError> {
    for hunk in parsed_hunks {
        for resource in hunk.resources() {
            let resource = resource?;
            if resource.class != b"EntityPlacement" {
                continue;
            }
            let placement = EntityPlacement::parse(&resource)?;
            let is_root_level = placement
                .entities()
                .iter()
                .any(|e| matches!(e.class_index, 111 | 125));
            if is_root_level {
                return Ok(Some(RegionGraph::from_placement(&placement)?));
            }
        }
    }
    for hunk in parsed_hunks {
        for resource in hunk.resources() {
            let resource = resource?;
            if resource.class != b"EntityPlacement" {
                continue;
            }
            let placement = EntityPlacement::parse(&resource)?;
            if let Ok(graph) = RegionGraph::from_placement(&placement)
                && !graph.regions.is_empty()
            {
                return Ok(Some(graph));
            }
        }
    }
    Ok(None)
}

fn load_region_spec<R: std::io::Read + std::io::Seek>(
    archive: &mut Packfile<R>,
    spec: &back2frights_packfile::assets::LevelRegionSpec,
    locale: Option<&str>,
    seen_entries: &mut HashSet<usize>,
    entries: &mut Vec<usize>,
    aliases: &mut Vec<(String, String)>,
    buffers: &mut Vec<Vec<u8>>,
) -> Result<(), ViewerError> {
    let loaded = load_region_stem(
        archive,
        &spec.filename,
        locale,
        seen_entries,
        entries,
        aliases,
        buffers,
    )?;
    if !loaded && let Some(pset) = spec.placement_set_filename.as_deref() {
        load_region_stem(
            archive,
            pset,
            locale,
            seen_entries,
            entries,
            aliases,
            buffers,
        )?;
    }
    Ok(())
}

fn load_region_stem<R: std::io::Read + std::io::Seek>(
    archive: &mut Packfile<R>,
    stem: &str,
    locale: Option<&str>,
    seen_entries: &mut HashSet<usize>,
    entries: &mut Vec<usize>,
    aliases: &mut Vec<(String, String)>,
    buffers: &mut Vec<Vec<u8>>,
) -> Result<bool, ViewerError> {
    if let Ok(chain) = ManifestChain::resolve(archive, stem, locale) {
        aliases.extend(chain.aliases().iter().cloned());
        for hunk in chain.hunkfiles() {
            if seen_entries.insert(hunk.entry_index) {
                entries.push(hunk.entry_index);
                buffers.push(archive.read_entry(hunk.entry_index, MAX_HUNK_BYTES)?);
            }
        }
        return Ok(true);
    }
    if let Ok(idx) = HunkSelector::Hunk(stem.to_owned()).resolve_index(archive) {
        if seen_entries.insert(idx) {
            entries.push(idx);
            buffers.push(archive.read_entry(idx, MAX_HUNK_BYTES)?);
        }
        return Ok(true);
    }
    Ok(false)
}

fn collect_level_region_stems(hunk_buffers: &[Vec<u8>]) -> Result<Vec<String>, ViewerError> {
    let mut stems = Vec::new();
    let mut seen = HashSet::new();
    for bytes in hunk_buffers {
        let hunk = HunkFile::parse(bytes)?;
        for resource in hunk.resources() {
            let resource = resource?;
            if resource.class != b"EntityPlacement" {
                continue;
            }
            let placement = EntityPlacement::parse(&resource)?;
            for entity in placement.entities() {
                let is_region = entity
                    .name
                    .is_some_and(|name| name.to_ascii_lowercase().contains("levelregion"));
                if !is_region {
                    continue;
                }
                for val in entity.string_values() {
                    let key = val.to_ascii_lowercase();
                    if !key.is_empty() && seen.insert(key) {
                        stems.push(val.to_owned());
                    }
                }
            }
        }
    }
    Ok(stems)
}

fn apply_texture_aliases(texture_map: &mut HashMap<String, usize>, aliases: &[(String, String)]) {
    for (original, alias) in aliases {
        let orig_idx = lookup_texture(texture_map, original);
        let alias_idx = lookup_texture(texture_map, alias);
        match (orig_idx, alias_idx) {
            (Some(idx), None) => insert_texture_keys(texture_map, alias, idx),
            (None, Some(idx)) => insert_texture_keys(texture_map, original, idx),
            _ => {}
        }
    }
}

fn apply_model_aliases(model_map: &mut HashMap<String, usize>, aliases: &[(String, String)]) {
    for (original, alias) in aliases {
        let orig_key = original.to_ascii_lowercase();
        let alias_key = alias.to_ascii_lowercase();
        let orig_idx = model_map.get(&orig_key).copied();
        let alias_idx = model_map.get(&alias_key).copied();
        match (orig_idx, alias_idx) {
            (Some(idx), None) => {
                model_map.insert(alias_key, idx);
            }
            (None, Some(idx)) => {
                model_map.insert(orig_key, idx);
            }
            _ => {}
        }
    }
}

/// Decode all `RenderTextureSet` resources in `hunk_bytes` and register lookup keys in `texture_map`.
pub fn collect_textures(
    hunk_bytes: &[u8],
    textures: &mut Vec<SceneTexture>,
    texture_map: &mut HashMap<String, usize>,
) -> Result<(), ViewerError> {
    let hunk = HunkFile::parse(hunk_bytes)?;
    for resource in hunk.resources() {
        let resource = resource?;
        if resource.class != b"RenderTextureSet" {
            continue;
        }
        let tex = Texture2d::parse(&resource)?;
        let format = tex.format();
        let mips: Vec<Vec<u8>> = tex.mips().map(|mip| mip.decode_rgba8(format)).collect();
        let res_name = String::from_utf8_lossy(resource.name).into_owned();
        let tex_name = String::from_utf8_lossy(tex.name()).into_owned();
        let display_name = if !tex_name.is_empty() {
            tex_name.clone()
        } else {
            res_name.clone()
        };

        let idx = textures.len();
        textures.push(SceneTexture {
            name: display_name,
            width: u32::from(tex.width()),
            height: u32::from(tex.height()),
            mips,
        });

        insert_texture_keys(texture_map, &res_name, idx);
        if !tex_name.is_empty() {
            insert_texture_keys(texture_map, &tex_name, idx);
        }
    }
    Ok(())
}

fn insert_texture_keys(map: &mut HashMap<String, usize>, raw_name: &str, idx: usize) {
    let lower = raw_name.to_ascii_lowercase();
    if lower.is_empty() {
        return;
    }
    map.entry(lower.clone()).or_insert(idx);
    if let Some((stem, _)) = lower.rsplit_once('.') {
        map.entry(stem.to_owned()).or_insert(idx);
    }
    if let Some(base) = lower.rsplit(['/', '\\']).next()
        && base != lower
    {
        map.entry(base.to_owned()).or_insert(idx);
        if let Some((stem, _)) = base.rsplit_once('.') {
            map.entry(stem.to_owned()).or_insert(idx);
        }
    }
}

fn lookup_texture(map: &HashMap<String, usize>, stem: &str) -> Option<usize> {
    let lower = stem.to_ascii_lowercase();
    map.get(&lower).copied().or_else(|| {
        lower
            .rsplit(['/', '\\'])
            .next()
            .and_then(|base| map.get(base).copied())
    })
}

fn select_model<'a>(
    hunk: &'a HunkFile<'a>,
    requested_name: Option<&str>,
) -> Result<(String, Model<'a>), ViewerError> {
    let mut case_insensitive_match: Option<(String, Model<'a>)> = None;

    for resource in hunk.resources() {
        let resource = resource?;
        if resource.class != b"RenderModelTemplate" {
            continue;
        }
        let name = String::from_utf8_lossy(resource.name).into_owned();
        if let Some(target) = requested_name {
            if name == target {
                return Ok((name, Model::parse(&resource)?));
            }
            if case_insensitive_match.is_none() && name.eq_ignore_ascii_case(target) {
                case_insensitive_match = Some((name, Model::parse(&resource)?));
            }
        } else {
            let model = Model::parse(&resource)?;
            if model.draws().iter().any(|draw| !draw.batches.is_empty()) {
                return Ok((name, model));
            }
        }
    }

    if let Some(target) = requested_name {
        case_insensitive_match.ok_or_else(|| ViewerError::ModelNotFound(target.to_owned()))
    } else {
        Err(ViewerError::NoRenderableModel)
    }
}

fn load_level_descriptor(
    pack: &mut Packfile<std::fs::File>,
    level_name: &str,
) -> Option<LevelDescriptorEntry> {
    let hash = packfile_name_hash(b"pc/hunkfiles/entitytemplate.hnk");
    let entry = pack.entry_by_hash(hash).ok()?;
    let bytes = pack.read_entry(entry.index, MAX_HUNK_BYTES).ok()?;
    let hunk = HunkFile::parse(&bytes).ok()?;
    for resource in hunk.resources() {
        let Ok(resource) = resource else {
            continue;
        };
        if resource.class == b"EntityTemplate"
            && let Ok(entries) = LevelLightingDefaults::parse_entity_template_entries(&resource)
            && let Some(found) = entries.into_iter().find(|e| e.matches_level(level_name))
        {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_transform_handles_non_uniform_mirror_and_singular() {
        let non_uniform = [
            2.0, 0.0, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            1.0, 2.0, 3.0, 1.0, //
        ];
        let xform = InstanceTransform::from_row_major(&non_uniform);
        assert!(!xform.flip_winding);
        assert_eq!(xform.transform_position([1.0, 2.0, 3.0]), [3.0, 4.0, 6.0]);
        let diag = std::f32::consts::FRAC_1_SQRT_2;
        let n = xform.transform_normal([diag, diag, 0.0]);
        let expected = Vec3::new(0.5 * diag, diag, 0.0).normalize();
        assert!((Vec3::from_array(n) - expected).length() < 1e-5);

        let mirrored = [
            -1.0, 0.0, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.0, 0.0, 0.0, 1.0, //
        ];
        let mx = InstanceTransform::from_row_major(&mirrored);
        assert!(mx.flip_winding);
        assert_eq!(mx.transform_normal([1.0, 0.0, 0.0]), [-1.0, 0.0, 0.0]);

        let singular = [0.0; 16];
        let sx = InstanceTransform::from_row_major(&singular);
        assert!(!sx.flip_winding);
        assert_eq!(sx.transform_normal([1.0, 0.0, 0.0]), [0.0, 1.0, 0.0]);
    }

    #[test]
    fn gameplay_character_stem_filter_excludes_actors_and_keeps_props() {
        assert!(is_gameplay_character_stem("BossPhantom"));
        assert!(is_gameplay_character_stem("EnemyBlackSkeleton"));
        assert!(is_gameplay_character_stem("CharacterScooby"));
        assert!(is_gameplay_character_stem("NPCAnna"));
        assert!(is_gameplay_character_stem("PlayerStart"));
        assert!(is_gameplay_character_stem("E1HSParCan"));
        assert!(!is_gameplay_character_stem("E1HSDESTPropTree1"));
        assert!(!is_gameplay_character_stem("VelmaTerminal"));
    }
}
