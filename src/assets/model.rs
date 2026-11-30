use super::{
    Resource,
    graphics::{GraphicsError, MeshBuffers, VertexElement},
    u16_le, u32_le,
};

pub(crate) const IDENTITY_MATRIX: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 1.0, 0.0, //
    0.0, 0.0, 0.0, 1.0,
];

/// Mapping from a case-sensitive FNV-1a node name hash to a skeleton node index.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NodeHashEntry {
    pub node_hash: u32,
    pub node_index: usize,
}

/// Attachment binding a draw record to a skeleton node.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Attachment {
    pub node_index: usize,
    pub draw_index: usize,
}

/// Decoded value of a material shader parameter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MaterialParamValue<'a> {
    Texture(Option<&'a str>),
    Float(Option<f32>),
    Float4([f32; 4]),
    Raw(u32),
}

/// A single shader parameter entry inside a [`Material`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaterialParam<'a> {
    pub name: &'a str,
    pub kind: u16,
    pub register: u16,
    pub value: MaterialParamValue<'a>,
}

/// A parsed material descriptor from a `RenderModelTemplate`.
#[derive(Clone, Debug, PartialEq)]
pub struct Material<'a> {
    pub shader_name: &'a str,
    pub technique_name: Option<&'a str>,
    pub params: Vec<MaterialParam<'a>>,
}

impl<'a> Material<'a> {
    /// Return a named texture parameter without its extension, matching `0x46aad0`.
    pub fn texture_stem(&self, param_name: &str) -> Option<&'a str> {
        let tex = self
            .params
            .iter()
            .find_map(|param| match (param.name, param.value) {
                (name, MaterialParamValue::Texture(Some(tex))) if name == param_name => Some(tex),
                _ => None,
            })?;
        Some(tex.rsplit_once('.').map_or(tex, |(stem, _)| stem))
    }

    /// Return the diffuse texture name without its extension, matching `0x46aad0`.
    ///
    /// Prefers the `"diffuseTex"` parameter and falls back to the first
    /// non-empty texture parameter.
    pub fn diffuse_texture_stem(&self) -> Option<&'a str> {
        if let Some(stem) = self.texture_stem("diffuseTex") {
            return Some(stem);
        }
        let tex = self.params.iter().find_map(|param| match param.value {
            MaterialParamValue::Texture(Some(name)) => Some(name),
            _ => None,
        })?;
        Some(tex.rsplit_once('.').map_or(tex, |(stem, _)| stem))
    }

    /// Return a named scalar float (`kind == 1`) parameter if present and non-null.
    pub fn float_param(&self, param_name: &str) -> Option<f32> {
        self.params
            .iter()
            .find_map(|param| match (param.name, param.value) {
                (name, MaterialParamValue::Float(Some(val))) if name == param_name => Some(val),
                _ => None,
            })
    }

    /// Return a named `[f32; 4]` (`kind == 2`) parameter if present.
    pub fn float4_param(&self, param_name: &str) -> Option<[f32; 4]> {
        self.params
            .iter()
            .find_map(|param| match (param.name, param.value) {
                (name, MaterialParamValue::Float4(val)) if name == param_name => Some(val),
                _ => None,
            })
    }

    /// Return the `"diffuseColour"` parameter, defaulting to opaque white.
    pub fn diffuse_color(&self) -> [f32; 4] {
        self.float4_param("diffuseColour")
            .unwrap_or([1.0, 1.0, 1.0, 1.0])
    }
}

/// D3D9 primitive topology used by a [`DrawBatch`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PrimitiveType {
    TriangleList = 4,
}

/// A single indexed draw batch within a [`DrawRecord`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DrawBatch {
    pub material_slot: u32,
    pub material_index: usize,
    pub primitive_type: PrimitiveType,
    pub primitive_count: u32,
    pub start_index: u32,
    pub min_vertex_index: u32,
    pub base_vertex_index: i32,
    pub num_vertices: u32,
}

/// Skinning metadata for a [`DrawRecord`] with `flags & 1 != 0`.
#[derive(Clone, Debug, PartialEq)]
pub struct SkinData {
    pub bone_count: u16,
    pub max_weights: u16,
    pub batch_palettes: Vec<Vec<u8>>,
    pub bone_to_node: Vec<u16>,
    pub inverse_bind_matrices: Vec<[f32; 16]>,
}

/// A draw record inside a [`Model`].
#[derive(Clone, Debug, PartialEq)]
pub struct DrawRecord<'a> {
    pub bounds: [f32; 8],
    /// Packed low 16-bit draw flags and high 16-bit cull selector.
    pub flags: u32,
    /// Serialized queue override. Zero selects the model instance's default queue.
    pub render_queue: u16,
    pub declaration_index: usize,
    pub buffer_index: usize,
    pub name: &'a str,
    pub batches: Vec<DrawBatch>,
    pub skin: Option<SkinData>,
}

impl DrawRecord<'_> {
    /// Serialized selector used by the PC renderer to choose the cull state.
    pub fn cull_selector(&self) -> u16 {
        (self.flags >> 16) as u16
    }

    /// Whether this draw record uses hardware/software skinning (`flags & 1 != 0`).
    pub fn is_skinned(&self) -> bool {
        self.flags & 1 != 0
    }

    /// Whether this draw record requests the dynamically lit shader technique (`flags & 0x0400 != 0`).
    pub fn is_dynamically_lit(&self) -> bool {
        self.flags & 0x0400 != 0
    }
}

/// A decoded vertex transformed into bind-pose model space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecodedVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

/// Full parsed `RenderModelTemplate` resource.
#[derive(Clone, Debug)]
pub struct Model<'a> {
    name: &'a [u8],
    mesh: MeshBuffers<'a>,
    scene_link_offset: u32,
    draws: Vec<DrawRecord<'a>>,
    node_hashes: Vec<NodeHashEntry>,
    node_parents: Vec<i16>,
    node_local_matrices: Vec<[f32; 16]>,
    attachments: Vec<Attachment>,
    materials: Vec<Material<'a>>,
}

impl<'a> Model<'a> {
    /// Parse a `RenderModelTemplate` resource, validating geometry, skeleton,
    /// skinning palettes, draw batches, and materials.
    pub fn parse(resource: &Resource<'a>) -> Result<Self, GraphicsError> {
        let mesh = MeshBuffers::parse(resource)?;
        let descriptor = resource
            .chunks()
            .next()
            .ok_or(GraphicsError::MeshDescriptor)?
            .payload;
        if descriptor.len() < 0x4c {
            return Err(GraphicsError::MeshDescriptor);
        }

        let draw_count = usize::from(u16_le(&descriptor[0x04..]));
        let node_count = usize::from(u16_le(&descriptor[0x06..]));
        let attachment_count = usize::from(u16_le(&descriptor[0x08..]));
        let node_hash_count = usize::from(u16_le(&descriptor[0x0c..]));
        let material_count = usize::from(u16_le(&descriptor[0x1a..]));

        let draw_off = u32_le(&descriptor[0x24..]) as usize;
        let attachment_off = u32_le(&descriptor[0x28..]) as usize;
        let node_hash_off = u32_le(&descriptor[0x2c..]) as usize;
        let node_parents_off = u32_le(&descriptor[0x34..]) as usize;
        let node_local_matrices_off = u32_le(&descriptor[0x38..]) as usize;
        let scene_link_offset = u32_le(&descriptor[0x40..]);
        let material_off = u32_le(&descriptor[0x44..]) as usize;

        let node_hashes =
            parse_node_hashes(descriptor, node_hash_off, node_hash_count, node_count)?;
        let node_parents = parse_node_parents(descriptor, node_parents_off, node_count)?;
        let node_local_matrices = parse_matrices(descriptor, node_local_matrices_off, node_count)?;
        let attachments = parse_attachments(
            descriptor,
            attachment_off,
            attachment_count,
            node_count,
            draw_count,
        )?;
        let materials = parse_materials(descriptor, material_off, material_count)?;

        let decl_count = mesh.declarations().count();
        let buffer_index_counts: Vec<usize> =
            mesh.buffers().map(|buf| buf.indices().len()).collect();

        let draws = parse_draws(
            descriptor,
            draw_off,
            draw_count,
            decl_count,
            &buffer_index_counts,
            node_count,
            material_off,
            material_count,
        )?;

        Ok(Self {
            name: resource.name,
            mesh,
            scene_link_offset,
            draws,
            node_hashes,
            node_parents,
            node_local_matrices,
            attachments,
            materials,
        })
    }

    pub fn mesh(&self) -> &MeshBuffers<'a> {
        &self.mesh
    }

    /// Original resource identifier in the hunk.
    pub fn name(&self) -> &'a [u8] {
        self.name
    }

    /// Raw descriptor field at `+0x40`. A zero value makes normal world registration use
    /// the spatial scene, where the default cutout queue is remapped.
    pub fn scene_link_offset(&self) -> u32 {
        self.scene_link_offset
    }

    pub fn draws(&self) -> &[DrawRecord<'a>] {
        &self.draws
    }

    /// Node name hash to skeleton node index pairs (`+0x2c`, count `+0x0c`).
    pub fn node_hashes(&self) -> &[NodeHashEntry] {
        &self.node_hashes
    }

    /// Resolve a case-sensitive FNV-1a node hash to its skeleton node index.
    pub fn find_node_by_hash(&self, node_hash: u32) -> Option<usize> {
        self.node_hashes
            .iter()
            .find(|entry| entry.node_hash == node_hash)
            .map(|entry| entry.node_index)
    }

    pub fn node_parents(&self) -> &[i16] {
        &self.node_parents
    }

    pub fn node_local_matrices(&self) -> &[[f32; 16]] {
        &self.node_local_matrices
    }

    pub fn attachments(&self) -> &[Attachment] {
        &self.attachments
    }

    pub fn materials(&self) -> &[Material<'a>] {
        &self.materials
    }

    /// Compute row-major world matrices from `node_local` transforms.
    ///
    /// Matches `0x45c1d0` (`world[i] = mul_row_major(local[i], world[parent])`).
    pub fn resolve_world_matrices(
        &self,
        node_local: &[[f32; 16]],
    ) -> Result<Vec<[f32; 16]>, GraphicsError> {
        if node_local.len() != self.node_parents.len() {
            return Err(GraphicsError::MeshDescriptor);
        }
        let mut world = vec![None; node_local.len()];
        for i in 0..node_local.len() {
            resolve_world_matrix(i, &self.node_parents, node_local, &mut world);
        }
        Ok(world
            .into_iter()
            .map(|mat| mat.expect("resolved world matrix"))
            .collect())
    }

    /// Compute row-major bind-pose world matrices for all skeleton nodes.
    ///
    /// Matches `0x45c1d0` (`world[i] = mul_row_major(local[i], world[parent])`).
    pub fn bind_pose_world_matrices(&self) -> Vec<[f32; 16]> {
        self.resolve_world_matrices(&self.node_local_matrices)
            .expect("bind pose matches node_parents length")
    }

    /// Return the skeleton node index attached to `draw_index`, if any.
    pub fn draw_node_index(&self, draw_index: usize) -> Option<usize> {
        self.attachments
            .iter()
            .find(|att| att.draw_index == draw_index)
            .map(|att| att.node_index)
    }

    /// Decode all triangle-list vertices (`primitive_count * 3`) for a single batch
    /// into bind-pose model space.
    pub fn decode_batch_vertices(
        &self,
        draw_index: usize,
        batch_index: usize,
    ) -> Result<Vec<DecodedVertex>, GraphicsError> {
        let world = self.bind_pose_world_matrices();
        self.decode_batch_vertices_inner(draw_index, batch_index, &world)
    }

    /// Decode all triangle-list vertices (`primitive_count * 3`) for a single batch
    /// using an externally evaluated `node_world` pose.
    pub fn decode_batch_vertices_with_world(
        &self,
        draw_index: usize,
        batch_index: usize,
        node_world: &[[f32; 16]],
    ) -> Result<Vec<DecodedVertex>, GraphicsError> {
        if node_world.len() != self.node_local_matrices.len() {
            return Err(GraphicsError::MeshDescriptor);
        }
        self.decode_batch_vertices_inner(draw_index, batch_index, node_world)
    }

    fn decode_batch_vertices_inner(
        &self,
        draw_index: usize,
        batch_index: usize,
        world: &[[f32; 16]],
    ) -> Result<Vec<DecodedVertex>, GraphicsError> {
        let draw = self
            .draws
            .get(draw_index)
            .ok_or(GraphicsError::MeshDescriptor)?;
        let batch = draw
            .batches
            .get(batch_index)
            .ok_or(GraphicsError::MeshDescriptor)?;
        let buffer = self
            .mesh
            .buffers()
            .nth(draw.buffer_index)
            .ok_or(GraphicsError::MeshData(draw.buffer_index))?;
        let decl_elements = self
            .mesh
            .declarations()
            .nth(draw.declaration_index)
            .ok_or(GraphicsError::MeshDescriptor)?;
        let layout = VertexLayout::from_elements(decl_elements, buffer.vertex_stride)?;

        let skin_context = if draw.is_skinned() {
            let skin = draw.skin.as_ref().ok_or(GraphicsError::MeshDescriptor)?;
            let palette = skin
                .batch_palettes
                .get(batch_index)
                .ok_or(GraphicsError::MeshDescriptor)?;
            if layout.blend_indices.is_none() {
                return Err(GraphicsError::MeshDescriptor);
            }
            let bone_mats: Vec<[f32; 16]> = skin
                .inverse_bind_matrices
                .iter()
                .zip(skin.bone_to_node.iter())
                .map(|(inv_bind, &node)| mul_row_major(inv_bind, &world[usize::from(node)]))
                .collect();
            Some((palette.as_slice(), bone_mats))
        } else {
            None
        };
        let rigid_world = if draw.is_skinned() {
            None
        } else {
            self.draw_node_index(draw_index).map(|node| world[node])
        };

        let index_count = (batch.primitive_count as usize)
            .checked_mul(3)
            .ok_or(GraphicsError::MeshData(draw.buffer_index))?;
        let start_index = batch.start_index as usize;
        let mut out = Vec::with_capacity(index_count);

        for raw_idx in buffer.indices().skip(start_index).take(index_count) {
            let vert_idx = i64::from(batch.base_vertex_index) + i64::from(raw_idx);
            let vert_idx = usize::try_from(vert_idx)
                .map_err(|_| GraphicsError::MeshData(draw.buffer_index))?;
            let vert_off = vert_idx
                .checked_mul(buffer.vertex_stride)
                .ok_or(GraphicsError::MeshData(draw.buffer_index))?;
            let v = buffer
                .vertices
                .get(vert_off..vert_off + buffer.vertex_stride)
                .ok_or(GraphicsError::MeshData(draw.buffer_index))?;

            let mut position = read_f32_3(v, layout.position_off);
            let mut normal = layout
                .normal_off
                .map_or([0.0, 1.0, 0.0], |off| read_f32_3(v, off));
            let uv = layout.uv_off.map_or([0.0, 0.0], |off| read_f32_2(v, off));
            let color = layout.color_off.map_or([1.0; 4], |off| {
                [
                    f32::from(v[off + 2]) / 255.0,
                    f32::from(v[off + 1]) / 255.0,
                    f32::from(v[off]) / 255.0,
                    f32::from(v[off + 3]) / 255.0,
                ]
            });

            if let Some((palette, ref bone_mats)) = skin_context {
                let bi_off = layout.blend_indices.expect("validated blend indices");
                let (weight_count, weights) = read_blend_weights(v, layout.blend_weight);
                let mut blended = [0.0_f32; 16];
                let mut any_active = false;
                for (k, &weight) in weights.iter().enumerate().take(weight_count) {
                    if weight == 0.0 {
                        continue;
                    }
                    let pal_idx = usize::from(v[bi_off + k]);
                    let bone_idx = usize::from(
                        *palette
                            .get(pal_idx)
                            .ok_or(GraphicsError::MeshData(draw.buffer_index))?,
                    );
                    let mat = bone_mats
                        .get(bone_idx)
                        .ok_or(GraphicsError::MeshData(draw.buffer_index))?;
                    for (dst, &src) in blended.iter_mut().zip(mat.iter()) {
                        *dst += weight * src;
                    }
                    any_active = true;
                }
                if !any_active {
                    blended = IDENTITY_MATRIX;
                }
                position = transform_point(&blended, position);
                normal = transform_normal(&blended, normal);
            } else if let Some(ref world_mat) = rigid_world {
                position = transform_point(world_mat, position);
                normal = transform_normal(world_mat, normal);
            }

            out.push(DecodedVertex {
                position,
                normal,
                uv,
                color,
            });
        }

        if out.len() != index_count {
            return Err(GraphicsError::MeshData(draw.buffer_index));
        }
        Ok(out)
    }

    /// Decode all triangle-list vertices across every batch of `draw_index`
    /// into bind-pose model space.
    pub fn decode_draw_vertices(
        &self,
        draw_index: usize,
    ) -> Result<Vec<DecodedVertex>, GraphicsError> {
        let draw = self
            .draws
            .get(draw_index)
            .ok_or(GraphicsError::MeshDescriptor)?;
        let mut out = Vec::new();
        for batch_index in 0..draw.batches.len() {
            out.extend(self.decode_batch_vertices(draw_index, batch_index)?);
        }
        Ok(out)
    }
}

#[derive(Clone, Copy)]
enum BlendWeightLayout {
    None,
    Float1(usize),
    Float2(usize),
    Float3(usize),
    Float4(usize),
}

struct VertexLayout {
    position_off: usize,
    normal_off: Option<usize>,
    uv_off: Option<usize>,
    color_off: Option<usize>,
    blend_weight: BlendWeightLayout,
    blend_indices: Option<usize>,
}

impl VertexLayout {
    fn from_elements(
        elements: impl Iterator<Item = VertexElement>,
        vertex_stride: usize,
    ) -> Result<Self, GraphicsError> {
        let mut position_off = None;
        let mut normal_off = None;
        let mut uv_off = None;
        let mut color_off = None;
        let mut blend_weight = BlendWeightLayout::None;
        let mut blend_indices = None;

        for elem in elements {
            if elem.stream != 0 {
                continue;
            }
            let off = usize::from(elem.offset);
            let check_fit = |size: usize| -> Result<usize, GraphicsError> {
                off.checked_add(size)
                    .filter(|&end| end <= vertex_stride)
                    .map(|_| off)
                    .ok_or(GraphicsError::MeshDescriptor)
            };
            match (elem.usage, elem.storage_type, elem.usage_index) {
                (0, 2, _) => position_off = Some(check_fit(12)?),
                (3, 2, _) => normal_off = Some(check_fit(12)?),
                (5, 1, 0) => uv_off = Some(check_fit(8)?),
                (10, 4, _) => color_off = Some(check_fit(4)?),
                (1, 0, _) => blend_weight = BlendWeightLayout::Float1(check_fit(4)?),
                (1, 1, _) => blend_weight = BlendWeightLayout::Float2(check_fit(8)?),
                (1, 2, _) => blend_weight = BlendWeightLayout::Float3(check_fit(12)?),
                (1, 3, _) => blend_weight = BlendWeightLayout::Float4(check_fit(16)?),
                (2, 5, _) => blend_indices = Some(check_fit(4)?),
                _ => {}
            }
        }

        let position_off = position_off.ok_or(GraphicsError::MeshDescriptor)?;
        Ok(Self {
            position_off,
            normal_off,
            uv_off,
            color_off,
            blend_weight,
            blend_indices,
        })
    }
}

fn read_blend_weights(v: &[u8], layout: BlendWeightLayout) -> (usize, [f32; 4]) {
    match layout {
        BlendWeightLayout::None => (1, [1.0, 0.0, 0.0, 0.0]),
        BlendWeightLayout::Float1(off) => {
            let w0 = f32_le(&v[off..]);
            (2, [w0, 1.0 - w0, 0.0, 0.0])
        }
        BlendWeightLayout::Float2(off) => {
            let w0 = f32_le(&v[off..]);
            let w1 = f32_le(&v[off + 4..]);
            (3, [w0, w1, 1.0 - w0 - w1, 0.0])
        }
        BlendWeightLayout::Float3(off) => {
            let w0 = f32_le(&v[off..]);
            let w1 = f32_le(&v[off + 4..]);
            let w2 = f32_le(&v[off + 8..]);
            (4, [w0, w1, w2, 1.0 - w0 - w1 - w2])
        }
        BlendWeightLayout::Float4(off) => {
            let w0 = f32_le(&v[off..]);
            let w1 = f32_le(&v[off + 4..]);
            let w2 = f32_le(&v[off + 8..]);
            let w3 = f32_le(&v[off + 12..]);
            (4, [w0, w1, w2, w3])
        }
    }
}

fn parse_node_hashes(
    descriptor: &[u8],
    offset: usize,
    count: usize,
    node_count: usize,
) -> Result<Vec<NodeHashEntry>, GraphicsError> {
    let rows = slice_records::<8>(descriptor, offset, count)?;
    let mut entries = Vec::with_capacity(count);
    for row in rows {
        let node_hash = u32_le(row);
        let node_index = u32_le(&row[4..]) as usize;
        if node_index >= node_count {
            return Err(GraphicsError::MeshDescriptor);
        }
        entries.push(NodeHashEntry {
            node_hash,
            node_index,
        });
    }
    Ok(entries)
}

fn parse_node_parents(
    descriptor: &[u8],
    offset: usize,
    node_count: usize,
) -> Result<Vec<i16>, GraphicsError> {
    let rows = slice_records::<2>(descriptor, offset, node_count)?;
    let mut parents = Vec::with_capacity(node_count);
    for row in rows {
        let parent = i16_le(row);
        if parent < -1 || (parent >= 0 && usize::from(parent as u16) >= node_count) {
            return Err(GraphicsError::MeshDescriptor);
        }
        parents.push(parent);
    }

    // Validate acyclicity with 3-state traversal (0 = unvisited, 1 = active, 2 = done).
    let mut state = vec![0_u8; node_count];
    let mut stack = Vec::new();
    for start in 0..node_count {
        if state[start] != 0 {
            continue;
        }
        let mut cur = start;
        loop {
            match state[cur] {
                1 => return Err(GraphicsError::MeshDescriptor),
                2 => break,
                _ => {
                    state[cur] = 1;
                    stack.push(cur);
                    let parent = parents[cur];
                    if parent < 0 {
                        break;
                    }
                    cur = usize::from(parent as u16);
                }
            }
        }
        while let Some(node) = stack.pop() {
            state[node] = 2;
        }
    }

    Ok(parents)
}

fn parse_matrices(
    descriptor: &[u8],
    offset: usize,
    count: usize,
) -> Result<Vec<[f32; 16]>, GraphicsError> {
    let rows = slice_records::<64>(descriptor, offset, count)?;
    let mut matrices = Vec::with_capacity(count);
    for row in rows {
        let mut mat = [0.0_f32; 16];
        for (i, dst) in mat.iter_mut().enumerate() {
            *dst = f32_le(&row[i * 4..]);
        }
        matrices.push(mat);
    }
    Ok(matrices)
}

fn parse_attachments(
    descriptor: &[u8],
    offset: usize,
    attachment_count: usize,
    node_count: usize,
    draw_count: usize,
) -> Result<Vec<Attachment>, GraphicsError> {
    let rows = slice_records::<8>(descriptor, offset, attachment_count)?;
    let mut attachments = Vec::with_capacity(attachment_count);
    for row in rows {
        let node_index = usize::from(u16_le(row));
        let draw_index = usize::from(u16_le(&row[2..]));
        if node_index >= node_count || draw_index >= draw_count {
            return Err(GraphicsError::MeshDescriptor);
        }
        attachments.push(Attachment {
            node_index,
            draw_index,
        });
    }
    Ok(attachments)
}

fn parse_materials<'a>(
    descriptor: &'a [u8],
    material_off: usize,
    material_count: usize,
) -> Result<Vec<Material<'a>>, GraphicsError> {
    let rows = slice_records::<28>(descriptor, material_off, material_count)?;
    let mut materials = Vec::with_capacity(material_count);
    for row in rows {
        let shader_off = u32_le(row);
        if shader_off == 0 {
            return Err(GraphicsError::MeshDescriptor);
        }
        let shader_name = read_c_str(descriptor, shader_off)?;
        let technique_off = u32_le(&row[0x04..]);
        let technique_name = if technique_off == 0 {
            None
        } else {
            Some(read_c_str(descriptor, technique_off)?)
        };
        let param_count = u32_le(&row[0x14..]) as usize;
        let param_off = u32_le(&row[0x18..]) as usize;
        let param_rows = slice_records::<16>(descriptor, param_off, param_count)?;

        let mut params = Vec::with_capacity(param_count);
        for prow in param_rows {
            let name_off = u32_le(prow);
            if name_off == 0 {
                return Err(GraphicsError::MeshDescriptor);
            }
            let name = read_c_str(descriptor, name_off)?;
            let val_or_off = u32_le(&prow[0x08..]);
            let kind = u16_le(&prow[0x0c..]);
            let register = u16_le(&prow[0x0e..]);
            let value = match kind {
                0 => {
                    let tex = if val_or_off == 0 {
                        None
                    } else {
                        Some(read_c_str(descriptor, val_or_off)?)
                    };
                    MaterialParamValue::Texture(tex)
                }
                1 => {
                    if val_or_off == 0 {
                        MaterialParamValue::Float(None)
                    } else {
                        let off = val_or_off as usize;
                        let float_bytes = descriptor
                            .get(off..)
                            .and_then(|s| s.get(..4))
                            .ok_or(GraphicsError::MeshDescriptor)?;
                        MaterialParamValue::Float(Some(f32_le(float_bytes)))
                    }
                }
                2 => {
                    let off = val_or_off as usize;
                    let float_bytes = descriptor
                        .get(off..)
                        .and_then(|s| s.get(..16))
                        .filter(|_| val_or_off != 0)
                        .ok_or(GraphicsError::MeshDescriptor)?;
                    MaterialParamValue::Float4([
                        f32_le(float_bytes),
                        f32_le(&float_bytes[4..]),
                        f32_le(&float_bytes[8..]),
                        f32_le(&float_bytes[12..]),
                    ])
                }
                _ => MaterialParamValue::Raw(val_or_off),
            };
            params.push(MaterialParam {
                name,
                kind,
                register,
                value,
            });
        }
        materials.push(Material {
            shader_name,
            technique_name,
            params,
        });
    }
    Ok(materials)
}

#[allow(clippy::too_many_arguments)]
fn parse_draws<'a>(
    descriptor: &'a [u8],
    draw_off: usize,
    draw_count: usize,
    decl_count: usize,
    buffer_index_counts: &[usize],
    node_count: usize,
    material_off: usize,
    material_count: usize,
) -> Result<Vec<DrawRecord<'a>>, GraphicsError> {
    let rows = slice_records::<0x50>(descriptor, draw_off, draw_count)?;
    let mut draws = Vec::with_capacity(draw_count);
    for row in rows {
        let mut bounds = [0.0_f32; 8];
        for (i, dst) in bounds.iter_mut().enumerate() {
            *dst = f32_le(&row[i * 4..]);
        }
        let flags = u32_le(&row[0x20..]);
        let render_queue = u16_le(&row[0x24..]);
        let batch_count = usize::from(u16_le(&row[0x26..]));
        let declaration_index = u32_le(&row[0x3c..]) as usize;
        let buffer_index = u32_le(&row[0x40..]) as usize;
        let data_off = u32_le(&row[0x44..]) as usize;
        let name_off = u32_le(&row[0x48..]);
        let material_ptrs_off = u32_le(&row[0x4c..]) as usize;

        if declaration_index >= decl_count {
            return Err(GraphicsError::MeshDescriptor);
        }
        let &buffer_index_count = buffer_index_counts
            .get(buffer_index)
            .ok_or(GraphicsError::MeshDescriptor)?;
        let name = if name_off == 0 {
            ""
        } else {
            read_c_str(descriptor, name_off)?
        };

        let (skin, batches_off) = if flags & 1 != 0 {
            let hdr = descriptor
                .get(data_off..)
                .and_then(|s| s.get(..24))
                .ok_or(GraphicsError::MeshDescriptor)?;
            let bone_count = u16_le(hdr);
            let max_weights = u16_le(&hdr[0x02..]);
            let palette_off = u32_le(&hdr[0x04..]) as usize;
            let bone_to_node_off = u32_le(&hdr[0x08..]) as usize;
            let inverse_bind_off = u32_le(&hdr[0x10..]) as usize;
            let batches_off = u32_le(&hdr[0x14..]) as usize;

            let batch_palettes = parse_palettes(descriptor, palette_off, batch_count, bone_count)?;
            let bone_to_node = parse_bone_to_node(
                descriptor,
                bone_to_node_off,
                usize::from(bone_count),
                node_count,
            )?;
            let inverse_bind_matrices =
                parse_matrices(descriptor, inverse_bind_off, usize::from(bone_count))?;

            (
                Some(SkinData {
                    bone_count,
                    max_weights,
                    batch_palettes,
                    bone_to_node,
                    inverse_bind_matrices,
                }),
                batches_off,
            )
        } else {
            (None, data_off)
        };

        let batches = parse_batches(
            descriptor,
            batches_off,
            batch_count,
            material_ptrs_off,
            material_off,
            material_count,
            buffer_index,
            buffer_index_count,
        )?;

        draws.push(DrawRecord {
            bounds,
            flags,
            render_queue,
            declaration_index,
            buffer_index,
            name,
            batches,
            skin,
        });
    }
    Ok(draws)
}

fn parse_palettes(
    descriptor: &[u8],
    palette_off: usize,
    batch_count: usize,
    bone_count: u16,
) -> Result<Vec<Vec<u8>>, GraphicsError> {
    if batch_count == 0 {
        return Ok(Vec::new());
    }
    let mut cursor = palette_off;
    let mut palettes = Vec::with_capacity(batch_count);
    for _ in 0..batch_count {
        let len = usize::from(
            *descriptor
                .get(cursor)
                .ok_or(GraphicsError::MeshDescriptor)?,
        );
        cursor += 1;
        let pal = descriptor
            .get(cursor..)
            .and_then(|s| s.get(..len))
            .ok_or(GraphicsError::MeshDescriptor)?;
        for &bone in pal {
            if u16::from(bone) >= bone_count {
                return Err(GraphicsError::MeshDescriptor);
            }
        }
        palettes.push(pal.to_vec());
        cursor += len;
    }
    Ok(palettes)
}

fn parse_bone_to_node(
    descriptor: &[u8],
    offset: usize,
    bone_count: usize,
    node_count: usize,
) -> Result<Vec<u16>, GraphicsError> {
    let rows = slice_records::<2>(descriptor, offset, bone_count)?;
    let mut out = Vec::with_capacity(bone_count);
    for row in rows {
        let node = u16_le(row);
        if usize::from(node) >= node_count {
            return Err(GraphicsError::MeshDescriptor);
        }
        out.push(node);
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn parse_batches(
    descriptor: &[u8],
    batches_off: usize,
    batch_count: usize,
    material_ptrs_off: usize,
    material_off: usize,
    material_count: usize,
    buffer_index: usize,
    buffer_index_count: usize,
) -> Result<Vec<DrawBatch>, GraphicsError> {
    let rows = slice_records::<28>(descriptor, batches_off, batch_count)?;
    let mut batches = Vec::with_capacity(batch_count);
    for row in rows {
        let material_slot = u32_le(row);
        let slot_off = (material_slot as usize)
            .checked_mul(4)
            .and_then(|rel| material_ptrs_off.checked_add(rel))
            .ok_or(GraphicsError::MeshDescriptor)?;
        let ptr_bytes = descriptor
            .get(slot_off..)
            .and_then(|s| s.get(..4))
            .ok_or(GraphicsError::MeshDescriptor)?;
        let mat_ptr = u32_le(ptr_bytes) as usize;
        if material_count == 0 || mat_ptr < material_off {
            return Err(GraphicsError::MeshDescriptor);
        }
        let rel = mat_ptr - material_off;
        if !rel.is_multiple_of(28) {
            return Err(GraphicsError::MeshDescriptor);
        }
        let material_index = rel / 28;
        if material_index >= material_count {
            return Err(GraphicsError::MeshDescriptor);
        }

        let primitive_type = match u32_le(&row[0x04..]) {
            4 => PrimitiveType::TriangleList,
            _ => return Err(GraphicsError::MeshDescriptor),
        };
        let primitive_count = u32_le(&row[0x08..]);
        let start_index = u32_le(&row[0x0c..]);
        let min_vertex_index = u32_le(&row[0x10..]);
        let base_vertex_index = i32_le(&row[0x14..]);
        let num_vertices = u32_le(&row[0x18..]);

        let index_end = (primitive_count as usize)
            .checked_mul(3)
            .and_then(|count| (start_index as usize).checked_add(count))
            .ok_or(GraphicsError::MeshData(buffer_index))?;
        if index_end > buffer_index_count {
            return Err(GraphicsError::MeshData(buffer_index));
        }

        batches.push(DrawBatch {
            material_slot,
            material_index,
            primitive_type,
            primitive_count,
            start_index,
            min_vertex_index,
            base_vertex_index,
            num_vertices,
        });
    }
    Ok(batches)
}

fn slice_records<const N: usize>(
    descriptor: &[u8],
    offset: usize,
    count: usize,
) -> Result<&[[u8; N]], GraphicsError> {
    if count == 0 {
        return Ok(&[]);
    }
    let byte_len = count.checked_mul(N).ok_or(GraphicsError::MeshDescriptor)?;
    let slice = descriptor
        .get(offset..)
        .and_then(|s| s.get(..byte_len))
        .ok_or(GraphicsError::MeshDescriptor)?;
    Ok(slice.as_chunks::<N>().0)
}

fn read_c_str(descriptor: &[u8], offset: u32) -> Result<&str, GraphicsError> {
    let start = offset as usize;
    let tail = descriptor
        .get(start..)
        .ok_or(GraphicsError::MeshDescriptor)?;
    let len = tail
        .iter()
        .position(|&b| b == 0)
        .ok_or(GraphicsError::MeshDescriptor)?;
    std::str::from_utf8(&tail[..len]).map_err(|_| GraphicsError::MeshDescriptor)
}

fn resolve_world_matrix(
    index: usize,
    parents: &[i16],
    locals: &[[f32; 16]],
    cache: &mut [Option<[f32; 16]>],
) -> [f32; 16] {
    if let Some(mat) = cache[index] {
        return mat;
    }
    let parent = parents[index];
    let world = if parent < 0 {
        locals[index]
    } else {
        let parent_world = resolve_world_matrix(usize::from(parent as u16), parents, locals, cache);
        mul_row_major(&locals[index], &parent_world)
    };
    cache[index] = Some(world);
    world
}

pub(crate) fn mul_row_major(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut out = [0.0_f32; 16];
    for r in 0..4 {
        for c in 0..4 {
            out[r * 4 + c] = a[r * 4] * b[c]
                + a[r * 4 + 1] * b[4 + c]
                + a[r * 4 + 2] * b[8 + c]
                + a[r * 4 + 3] * b[12 + c];
        }
    }
    out
}

fn transform_point(m: &[f32; 16], p: [f32; 3]) -> [f32; 3] {
    [
        p[0] * m[0] + p[1] * m[4] + p[2] * m[8] + m[12],
        p[0] * m[1] + p[1] * m[5] + p[2] * m[9] + m[13],
        p[0] * m[2] + p[1] * m[6] + p[2] * m[10] + m[14],
    ]
}

fn transform_normal(m: &[f32; 16], n: [f32; 3]) -> [f32; 3] {
    let x = n[0] * m[0] + n[1] * m[4] + n[2] * m[8];
    let y = n[0] * m[1] + n[1] * m[5] + n[2] * m[9];
    let z = n[0] * m[2] + n[1] * m[6] + n[2] * m[10];
    let len_sq = x * x + y * y + z * z;
    if len_sq > 0.0 {
        let inv_len = len_sq.sqrt().recip();
        [x * inv_len, y * inv_len, z * inv_len]
    } else {
        [x, y, z]
    }
}

fn i16_le(bytes: &[u8]) -> i16 {
    i16::from_le_bytes(bytes[..2].try_into().expect("two-byte field"))
}

fn i32_le(bytes: &[u8]) -> i32 {
    i32::from_le_bytes(bytes[..4].try_into().expect("four-byte field"))
}

fn f32_le(bytes: &[u8]) -> f32 {
    f32::from_le_bytes(bytes[..4].try_into().expect("four-byte field"))
}

fn read_f32_2(bytes: &[u8], off: usize) -> [f32; 2] {
    [f32_le(&bytes[off..]), f32_le(&bytes[off + 4..])]
}

fn read_f32_3(bytes: &[u8], off: usize) -> [f32; 3] {
    [
        f32_le(&bytes[off..]),
        f32_le(&bytes[off + 4..]),
        f32_le(&bytes[off + 8..]),
    ]
}
