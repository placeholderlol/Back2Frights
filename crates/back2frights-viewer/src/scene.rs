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
use glam::{Mat3, Mat4, Vec3, Vec4};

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
        let mut missing_set = HashSet::new();

        Self::from_model_instances(
            resolved_name,
            &[ModelInstance::identity(&model)],
            textures,
            &texture_map,
            &mut missing_set,
        )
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
        let mut batches: Vec<SceneBatch> = Vec::new();
        let mut batch_lookup: HashMap<(Option<usize>, [u32; 4]), usize> = HashMap::new();
        let mut scene_missing_textures = Vec::new();
        let mut bounds_min = [f32::INFINITY; 3];
        let mut bounds_max = [f32::NEG_INFINITY; 3];
        let mut vertex_count = 0usize;

        for instance in instances {
            let xform = InstanceTransform::from_row_major(&instance.world_transform);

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
                    let diffuse_color = material.diffuse_color();
                    let texture_stem = material.diffuse_texture_stem().map(str::to_owned);
                    let texture_index = texture_stem.as_deref().and_then(|stem| {
                        let found = lookup_texture(texture_map, stem);
                        if found.is_none() && missing_textures.insert(stem.to_ascii_lowercase()) {
                            scene_missing_textures.push(stem.to_owned());
                        }
                        found
                    });

                    let color_key = [
                        diffuse_color[0].to_bits(),
                        diffuse_color[1].to_bits(),
                        diffuse_color[2].to_bits(),
                        diffuse_color[3].to_bits(),
                    ];
                    let merge_key = (texture_index, color_key);
                    let target_idx = if let Some(&idx) = batch_lookup.get(&merge_key) {
                        idx
                    } else {
                        let idx = batches.len();
                        batch_lookup.insert(merge_key, idx);
                        batches.push(SceneBatch {
                            draw_name: draw.name.to_owned(),
                            vertices: Vec::new(),
                            indices: Vec::new(),
                            diffuse_color,
                            texture_index,
                            texture_stem,
                        });
                        idx
                    };

                    let target_batch = &mut batches[target_idx];
                    let base_vertex = target_batch.vertices.len() as u32;
                    target_batch.vertices.reserve(decoded.len());
                    target_batch.indices.reserve(decoded.len());

                    for v in &decoded {
                        let pos = xform.transform_position(v.position);
                        let normal = xform.transform_normal(v.normal);
                        for axis in 0..3 {
                            bounds_min[axis] = bounds_min[axis].min(pos[axis]);
                            bounds_max[axis] = bounds_max[axis].max(pos[axis]);
                        }
                        target_batch.vertices.push(GpuVertex {
                            position: pos,
                            normal,
                            uv: v.uv,
                            color: v.color,
                        });
                    }

                    let count = decoded.len() as u32;
                    let mut i = 0;
                    while i + 2 < count {
                        if xform.flip_winding {
                            target_batch.indices.push(base_vertex + i);
                            target_batch.indices.push(base_vertex + i + 2);
                            target_batch.indices.push(base_vertex + i + 1);
                        } else {
                            target_batch.indices.push(base_vertex + i);
                            target_batch.indices.push(base_vertex + i + 1);
                            target_batch.indices.push(base_vertex + i + 2);
                        }
                        i += 3;
                    }

                    vertex_count += decoded.len();
                }
            }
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

        Ok(Self {
            model_name: scene_name,
            batches,
            textures,
            bounds_min,
            bounds_max,
            center,
            radius,
            missing_textures: scene_missing_textures,
        })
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

fn read_selector_bytes<R: std::io::Read + std::io::Seek>(
    archive: &mut Packfile<R>,
    selector: &HunkSelector,
) -> Result<Vec<u8>, ViewerError> {
    let index = selector.resolve_index(archive)?;
    Ok(archive.read_entry(index, MAX_HUNK_BYTES)?)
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
}
