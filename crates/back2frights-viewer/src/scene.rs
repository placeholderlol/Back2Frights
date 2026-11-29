use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use back2frights_packfile::{
    Packfile,
    assets::{HunkFile, Model, Texture2d, TextureFormat},
    packfile_name_hash,
};
use bytemuck::{Pod, Zeroable};

use crate::ViewerError;

const MAX_HUNK_BYTES: usize = 128 * 1024 * 1024;

/// Selector identifying a `.hnk` archive entry inside `Packfile.dat`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HunkSelector {
    /// Zero-based entry index in `Packfile.dat`.
    Entry(usize),
    /// Hunk stem resolved as `pc/hunkfiles/{stem}.hnk` via `packfile_name_hash`.
    Hunk(String),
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

/// Options for loading a renderable scene from `Packfile.dat`.
#[derive(Clone, Debug)]
pub struct SceneLoadOptions {
    pub primary: HunkSelector,
    pub extra: Vec<HunkSelector>,
    pub model_name: Option<String>,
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
}

/// List all models and textures in the selected primary and extra hunks from `Packfile.dat`.
pub fn list_hunks_from_packfile(
    packfile_path: impl AsRef<Path>,
    primary: &HunkSelector,
    extra: &[HunkSelector],
) -> Result<HunkListing, ViewerError> {
    let mut archive = Packfile::open(packfile_path)?;
    let primary_bytes = read_selector_bytes(&mut archive, primary)?;
    let mut extra_bytes = Vec::with_capacity(extra.len());
    for sel in extra {
        extra_bytes.push(read_selector_bytes(&mut archive, sel)?);
    }
    let extra_refs: Vec<&[u8]> = extra_bytes.iter().map(Vec::as_slice).collect();
    list_hunks_from_bytes(&primary_bytes, &extra_refs)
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

impl SceneData {
    /// Load a `RenderModelTemplate` and all available textures from `Packfile.dat`.
    pub fn from_packfile(
        packfile_path: impl AsRef<Path>,
        options: &SceneLoadOptions,
    ) -> Result<Self, ViewerError> {
        let mut archive = Packfile::open(packfile_path)?;
        let primary_bytes = read_selector_bytes(&mut archive, &options.primary)?;
        let mut extra_bytes = Vec::with_capacity(options.extra.len());
        for sel in &options.extra {
            extra_bytes.push(read_selector_bytes(&mut archive, sel)?);
        }
        let extra_refs: Vec<&[u8]> = extra_bytes.iter().map(Vec::as_slice).collect();
        Self::from_hunk_bytes(&primary_bytes, &extra_refs, options.model_name.as_deref())
    }

    /// Load a `RenderModelTemplate` and all available textures from raw in-memory `.hnk` buffers.
    pub fn from_hunk_bytes(
        primary_hunk: &[u8],
        extra_hunks: &[&[u8]],
        model_name: Option<&str>,
    ) -> Result<Self, ViewerError> {
        let mut textures = Vec::new();
        let mut texture_map: HashMap<String, usize> = HashMap::new();

        for bytes in std::iter::once(primary_hunk).chain(extra_hunks.iter().copied()) {
            collect_textures(bytes, &mut textures, &mut texture_map)?;
        }

        let primary = HunkFile::parse(primary_hunk)?;
        let (resolved_name, model) = select_model(&primary, model_name)?;

        let mut batches = Vec::new();
        let mut missing_set = HashSet::new();
        let mut missing_textures = Vec::new();
        let mut bounds_min = [f32::INFINITY; 3];
        let mut bounds_max = [f32::NEG_INFINITY; 3];
        let mut vertex_count = 0usize;

        for (draw_idx, draw) in model.draws().iter().enumerate() {
            for (batch_idx, batch) in draw.batches.iter().enumerate() {
                let decoded = model.decode_batch_vertices(draw_idx, batch_idx)?;
                if decoded.is_empty() {
                    continue;
                }

                let mut vertices = Vec::with_capacity(decoded.len());
                for v in decoded {
                    for axis in 0..3 {
                        bounds_min[axis] = bounds_min[axis].min(v.position[axis]);
                        bounds_max[axis] = bounds_max[axis].max(v.position[axis]);
                    }
                    vertices.push(GpuVertex {
                        position: v.position,
                        normal: v.normal,
                        uv: v.uv,
                        color: v.color,
                    });
                }
                vertex_count += vertices.len();
                let indices: Vec<u32> = (0..vertices.len() as u32).collect();

                let material = &model.materials()[batch.material_index];
                let diffuse_color = material.diffuse_color();
                let texture_stem = material.diffuse_texture_stem().map(str::to_owned);
                let texture_index = texture_stem.as_deref().and_then(|stem| {
                    let found = lookup_texture(&texture_map, stem);
                    if found.is_none() && missing_set.insert(stem.to_ascii_lowercase()) {
                        missing_textures.push(stem.to_owned());
                    }
                    found
                });

                batches.push(SceneBatch {
                    draw_name: draw.name.to_owned(),
                    vertices,
                    indices,
                    diffuse_color,
                    texture_index,
                    texture_stem,
                });
            }
        }

        if vertex_count == 0 || batches.is_empty() {
            return Err(ViewerError::EmptyModel(resolved_name));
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

        Ok(Self {
            model_name: resolved_name,
            batches,
            textures,
            bounds_min,
            bounds_max,
            center,
            radius,
            missing_textures,
        })
    }
}

fn read_selector_bytes<R: std::io::Read + std::io::Seek>(
    archive: &mut Packfile<R>,
    selector: &HunkSelector,
) -> Result<Vec<u8>, ViewerError> {
    let index = selector.resolve_index(archive)?;
    Ok(archive.read_entry(index, MAX_HUNK_BYTES)?)
}

fn collect_textures(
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
