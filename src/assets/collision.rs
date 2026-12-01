//! Viewer-independent `ClankBodyTemplate` collision parsing and spatial queries.

use thiserror::Error;

use super::{Resource, u16_le, u32_le};

const CHUNK_TAG_V043100: u32 = 0x04_3100;
const CHUNK_TAG_V044100: u32 = 0x04_4100;
const CHUNK_TAG_RELOCATION: u32 = 0x04_0002;

const HEADER_SIZE: usize = 16;
const SHAPE_RECORD_SIZE: usize = 48;
const CHUNK_PTR_MASK: u32 = 0x3FFF_FFFF;
const CHUNK_PTR_SHIFT: u32 = 30;

const WALKABLE_MIN_NORMAL_Y: f32 = 0.707_106_77; // cos(45 deg)
const DEFAULT_SNAP_DISTANCE: f32 = 0.15;
const SOLVER_ITERATIONS: usize = 4;
const MAX_SWEEP_SUBSTEPS: usize = 16;

/// Errors returned while parsing a `ClankBodyTemplate` resource.
#[derive(Debug, Eq, Error, PartialEq)]
pub enum CollisionError {
    #[error("resource has wrong class (expected ClankBodyTemplate)")]
    WrongClass,
    #[error("invalid or unsupported ClankBodyTemplate chunk layout")]
    InvalidChunks,
    #[error("shape {shape_index} has invalid byte or index range")]
    InvalidShapeRange { shape_index: usize },
    #[error("shape {shape_index} references out-of-bounds vertex {vertex_index}")]
    VertexIndexOutOfBounds {
        shape_index: usize,
        vertex_index: u16,
    },
    #[error("invalid UTF-8 string in shape name table")]
    InvalidString,
}

/// Leading child chunk tag family of a `ClankBodyTemplate` resource.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClankChunkVersion {
    V043100,
    V044100,
}

/// Single collision shape record decoded from a `ClankBodyTemplate`.
#[derive(Clone, Debug, PartialEq)]
pub struct ClankShape<'a> {
    pub name: &'a str,
    pub shape_type: u16,
    pub surface_id: u16,
    pub property_scalar: f32,
    pub aabb_center: [f32; 3],
    pub aabb_half_extents: [f32; 3],
    pub vertices: Vec<[f32; 3]>,
    pub indices: Vec<[u16; 3]>,
}

/// Parsed `ClankBodyTemplate` resource containing one or more collision shapes.
#[derive(Clone, Debug, PartialEq)]
pub struct ClankBody<'a> {
    pub version: ClankChunkVersion,
    pub name: &'a str,
    pub shapes: Vec<ClankShape<'a>>,
    pub trailing_floats: Vec<f32>,
}

impl<'a> ClankBody<'a> {
    /// Parse a `ClankBodyTemplate` hunk resource (`0x043100` or `0x044100`).
    pub fn parse(resource: &Resource<'a>) -> Result<Self, CollisionError> {
        if resource.class != b"ClankBodyTemplate" {
            return Err(CollisionError::WrongClass);
        }
        let name = std::str::from_utf8(resource.name).map_err(|_| CollisionError::InvalidString)?;

        let mut chunks = resource.chunks();
        let c0 = chunks.next().ok_or(CollisionError::InvalidChunks)?;
        let c1 = chunks.next().ok_or(CollisionError::InvalidChunks)?;
        let c2 = chunks.next().ok_or(CollisionError::InvalidChunks)?;
        let c3 = chunks.next().ok_or(CollisionError::InvalidChunks)?;
        let c4 = chunks.next().ok_or(CollisionError::InvalidChunks)?;
        if chunks.next().is_some() {
            return Err(CollisionError::InvalidChunks);
        }

        let version = match c0.tag {
            CHUNK_TAG_V043100 => ClankChunkVersion::V043100,
            CHUNK_TAG_V044100 => ClankChunkVersion::V044100,
            _ => return Err(CollisionError::InvalidChunks),
        };
        if c1.tag != c0.tag
            || c2.tag != c0.tag
            || c3.tag != c0.tag
            || c4.tag != CHUNK_TAG_RELOCATION
        {
            return Err(CollisionError::InvalidChunks);
        }

        let d0 = c0.payload;
        let d1 = c1.payload;
        let d2 = c2.payload;
        let d3 = c3.payload;
        let d4 = c4.payload;

        if d0.len() < HEADER_SIZE {
            return Err(CollisionError::InvalidChunks);
        }
        let body_name_ptr = u32_le(&d0[0..4]);
        let shape_ptrs_ptr = u32_le(&d0[4..8]);
        let shape_names_ptr = u32_le(&d0[8..12]);
        let shape_count = u32_le(&d0[12..16]) as usize;

        let expected_c0_len = shape_count
            .checked_mul(SHAPE_RECORD_SIZE)
            .and_then(|n| n.checked_add(HEADER_SIZE))
            .ok_or(CollisionError::InvalidChunks)?;
        if d0.len() != expected_c0_len {
            return Err(CollisionError::InvalidChunks);
        }

        validate_relocation_chunk(d4, &[d0, d1, d2, d3])?;

        // Validate body name pointer into chunk 1.
        let (body_name_chunk, body_name_off) = decode_chunk_ptr(body_name_ptr);
        if body_name_chunk != 1 {
            return Err(CollisionError::InvalidChunks);
        }
        let _body_name = read_c_str(d1, body_name_off)?;

        let (ptrs_chunk, ptrs_off) = decode_chunk_ptr(shape_ptrs_ptr);
        let (names_chunk, names_off) = decode_chunk_ptr(shape_names_ptr);
        if ptrs_chunk != 3 || names_chunk != 3 {
            return Err(CollisionError::InvalidChunks);
        }
        let table_bytes = shape_count
            .checked_mul(4)
            .ok_or(CollisionError::InvalidChunks)?;
        if ptrs_off
            .checked_add(table_bytes)
            .is_none_or(|end| end > d3.len())
            || names_off
                .checked_add(table_bytes)
                .is_none_or(|end| end > d3.len())
        {
            return Err(CollisionError::InvalidChunks);
        }

        let mut shapes = Vec::with_capacity(shape_count);
        let mut max_vertex_end = 0usize;

        for shape_index in 0..shape_count {
            let rec_offset = HEADER_SIZE + shape_index * SHAPE_RECORD_SIZE;
            let rec = &d0[rec_offset..rec_offset + SHAPE_RECORD_SIZE];

            let expected_rec_ptr = u32_le(&d3[ptrs_off + shape_index * 4..]);
            let (rec_chunk, rec_ptr_off) = decode_chunk_ptr(expected_rec_ptr);
            if rec_chunk != 0 || rec_ptr_off != rec_offset {
                return Err(CollisionError::InvalidShapeRange { shape_index });
            }

            let shape_name_ptr = u32_le(&d3[names_off + shape_index * 4..]);
            let (name_chunk, name_off) = decode_chunk_ptr(shape_name_ptr);
            if name_chunk != 1 {
                return Err(CollisionError::InvalidShapeRange { shape_index });
            }
            let shape_name = read_c_str(d1, name_off)?;

            let type_and_surface = u32_le(&rec[4..8]);
            let shape_type = (type_and_surface & 0xFFFF) as u16;
            let surface_id = (type_and_surface >> 16) as u16;
            let property_scalar = f32_le(&rec[8..12]);
            let aabb_center = [
                f32_le(&rec[12..16]),
                f32_le(&rec[16..20]),
                f32_le(&rec[20..24]),
            ];
            let aabb_half_extents = [
                f32_le(&rec[24..28]),
                f32_le(&rec[28..32]),
                f32_le(&rec[32..36]),
            ];

            if !property_scalar.is_finite()
                || !vec3_finite(aabb_center)
                || !vec3_finite(aabb_half_extents)
                || aabb_half_extents.iter().any(|&v| v < 0.0)
            {
                return Err(CollisionError::InvalidShapeRange { shape_index });
            }

            let vptr = u32_le(&rec[36..40]);
            let (v_chunk, v_off) = decode_chunk_ptr(vptr);
            let vertex_count = usize::from(u16_le(&rec[40..42]));
            let index_count = usize::from(u16_le(&rec[42..44]));
            let iptr = u32_le(&rec[44..48]);
            let (i_chunk, i_off) = decode_chunk_ptr(iptr);

            if v_chunk != 3 || i_chunk != 2 || !index_count.is_multiple_of(3) {
                return Err(CollisionError::InvalidShapeRange { shape_index });
            }

            let v_bytes = vertex_count
                .checked_mul(12)
                .ok_or(CollisionError::InvalidShapeRange { shape_index })?;
            let v_end = v_off
                .checked_add(v_bytes)
                .filter(|&end| end <= d3.len() && (vertex_count == 0 || end <= ptrs_off))
                .ok_or(CollisionError::InvalidShapeRange { shape_index })?;

            let i_bytes = index_count
                .checked_mul(2)
                .ok_or(CollisionError::InvalidShapeRange { shape_index })?;
            let i_end = i_off
                .checked_add(i_bytes)
                .filter(|&end| end <= d2.len())
                .ok_or(CollisionError::InvalidShapeRange { shape_index })?;

            if vertex_count > 0 {
                max_vertex_end = max_vertex_end.max(v_end);
            }

            let mut vertices = Vec::with_capacity(vertex_count);
            for chunk in d3[v_off..v_end].as_chunks::<12>().0 {
                let v = [
                    f32_le(&chunk[0..4]),
                    f32_le(&chunk[4..8]),
                    f32_le(&chunk[8..12]),
                ];
                if !vec3_finite(v) {
                    return Err(CollisionError::InvalidShapeRange { shape_index });
                }
                vertices.push(v);
            }

            let tri_count = index_count / 3;
            let mut indices = Vec::with_capacity(tri_count);
            for tri in d2[i_off..i_end].as_chunks::<6>().0 {
                let i0 = u16_le(&tri[0..2]);
                let i1 = u16_le(&tri[2..4]);
                let i2 = u16_le(&tri[4..6]);
                for idx in [i0, i1, i2] {
                    if usize::from(idx) >= vertex_count {
                        return Err(CollisionError::VertexIndexOutOfBounds {
                            shape_index,
                            vertex_index: idx,
                        });
                    }
                }
                indices.push([i0, i1, i2]);
            }

            shapes.push(ClankShape {
                name: shape_name,
                shape_type,
                surface_id,
                property_scalar,
                aabb_center,
                aabb_half_extents,
                vertices,
                indices,
            });
        }

        let tail_start = max_vertex_end.min(d3.len());
        let trailing_floats = d3[tail_start..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| f32_le(chunk))
            .collect::<Vec<_>>();

        Ok(Self {
            version,
            name,
            shapes,
            trailing_floats,
        })
    }
}

fn decode_chunk_ptr(raw: u32) -> (u32, usize) {
    (raw >> CHUNK_PTR_SHIFT, (raw & CHUNK_PTR_MASK) as usize)
}

fn f32_le(bytes: &[u8]) -> f32 {
    f32::from_le_bytes(bytes[..4].try_into().expect("four-byte float"))
}

fn vec3_finite(v: [f32; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

fn read_c_str(bytes: &[u8], offset: usize) -> Result<&str, CollisionError> {
    let tail = bytes.get(offset..).ok_or(CollisionError::InvalidString)?;
    let nul = tail
        .iter()
        .position(|&b| b == 0)
        .ok_or(CollisionError::InvalidString)?;
    std::str::from_utf8(&tail[..nul]).map_err(|_| CollisionError::InvalidString)
}

fn validate_relocation_chunk(d4: &[u8], chunks: &[&[u8]; 4]) -> Result<(), CollisionError> {
    if d4.len() < 4 {
        return Err(CollisionError::InvalidChunks);
    }
    let header = u32_le(&d4[0..4]);
    let reloc_count = (header & 0x00FF_FFFF) as usize;
    let expected_len = reloc_count
        .checked_mul(4)
        .and_then(|n| n.checked_add(4))
        .ok_or(CollisionError::InvalidChunks)?;
    if d4.len() != expected_len {
        return Err(CollisionError::InvalidChunks);
    }
    for slot in d4[4..].as_chunks::<4>().0 {
        let entry = u32_le(slot);
        let (chunk_idx, offset) = decode_chunk_ptr(entry);
        let target = chunks
            .get(chunk_idx as usize)
            .ok_or(CollisionError::InvalidChunks)?;
        if offset.checked_add(4).is_none_or(|end| end > target.len()) {
            return Err(CollisionError::InvalidChunks);
        }
    }
    Ok(())
}

/// Result of a ray-triangle query against [`CollisionWorld`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit {
    pub t: f32,
    pub point: [f32; 3],
    pub normal: [f32; 3],
    pub surface_id: u16,
    pub body_index: usize,
    pub shape_index: usize,
}

/// Result of a downward floor/ground query.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundHit {
    pub height: f32,
    pub normal: [f32; 3],
    pub surface_id: u16,
    pub distance: f32,
}

/// Result of a grounded movement / wall-slide sweep.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoveSweepResult {
    pub position: [f32; 3],
    pub grounded: bool,
    pub ground_normal: Option<[f32; 3]>,
    pub hit_wall: bool,
}

/// World-space collision shape instance inside a [`CollisionWorld`].
#[derive(Clone, Debug, PartialEq)]
pub struct ColliderInstance {
    pub body_name: String,
    pub shape_name: String,
    pub surface_id: u16,
    pub region_index: Option<usize>,
    pub aabb_min: [f32; 3],
    pub aabb_max: [f32; 3],
    pub vertices: Vec<[f32; 3]>,
    pub indices: Vec<[u16; 3]>,
}

impl ColliderInstance {
    /// Build a world-space [`ColliderInstance`] from a parsed [`ClankShape`].
    ///
    /// `world_transform` is a row-major D3D9 4x4 matrix (`v_world = v_local * M`).
    /// When the upper 3x3 determinant is negative (reflection), triangle winding is flipped
    /// so outward normals remain consistent.
    pub fn from_shape(
        body_name: impl Into<String>,
        shape: &ClankShape<'_>,
        world_transform: Option<[f32; 16]>,
        region_index: Option<usize>,
    ) -> Self {
        let mut vertices = Vec::with_capacity(shape.vertices.len());
        let mut aabb_min = [f32::INFINITY; 3];
        let mut aabb_max = [f32::NEG_INFINITY; 3];

        let flip_winding = if let Some(m) = world_transform {
            for &v in &shape.vertices {
                let p = transform_point(&m, v);
                for axis in 0..3 {
                    aabb_min[axis] = aabb_min[axis].min(p[axis]);
                    aabb_max[axis] = aabb_max[axis].max(p[axis]);
                }
                vertices.push(p);
            }
            mat3_determinant(&m) < 0.0
        } else {
            for &v in &shape.vertices {
                for axis in 0..3 {
                    aabb_min[axis] = aabb_min[axis].min(v[axis]);
                    aabb_max[axis] = aabb_max[axis].max(v[axis]);
                }
                vertices.push(v);
            }
            false
        };

        if vertices.is_empty() {
            let c = world_transform.map_or(shape.aabb_center, |m| {
                transform_point(&m, shape.aabb_center)
            });
            aabb_min = c;
            aabb_max = c;
        }

        let indices = if flip_winding {
            shape.indices.iter().map(|&[a, b, c]| [a, c, b]).collect()
        } else {
            shape.indices.clone()
        };

        Self {
            body_name: body_name.into(),
            shape_name: shape.name.to_owned(),
            surface_id: shape.surface_id,
            region_index,
            aabb_min,
            aabb_max,
            vertices,
            indices,
        }
    }
}

/// Viewer-independent spatial query contract reusable by runtime gameplay and viewer.
pub trait CollisionQuery {
    fn raycast(&self, origin: [f32; 3], dir: [f32; 3], max_dist: f32) -> Option<RayHit>;

    fn ground_height_at(&self, pos: [f32; 3], max_drop: f32) -> Option<GroundHit>;

    fn resolve_sphere_collision(&self, center: [f32; 3], radius: f32) -> [f32; 3];

    fn move_grounded_capsule(
        &self,
        start: [f32; 3],
        delta: [f32; 3],
        radius: f32,
        height: f32,
    ) -> MoveSweepResult;
}

/// Aggregated world collision geometry with AABB broadphase and spatial queries.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CollisionWorld {
    pub instances: Vec<ColliderInstance>,
}

impl CollisionWorld {
    pub fn is_empty(&self) -> bool {
        self.instances.is_empty()
    }

    /// Append all shapes from a parsed [`ClankBody`] with an optional row-major D3D9 transform.
    pub fn add_body(
        &mut self,
        body: &ClankBody<'_>,
        world_transform: Option<[f32; 16]>,
        region_index: Option<usize>,
    ) {
        for shape in &body.shapes {
            if !shape.indices.is_empty() {
                self.instances.push(ColliderInstance::from_shape(
                    body.name,
                    shape,
                    world_transform,
                    region_index,
                ));
            }
        }
    }

    /// Compute combined world-space AABB bounds across all collider instances, if non-empty.
    pub fn world_bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let first = self.instances.first()?;
        let mut min = first.aabb_min;
        let mut max = first.aabb_max;
        for inst in &self.instances[1..] {
            for axis in 0..3 {
                min[axis] = min[axis].min(inst.aabb_min[axis]);
                max[axis] = max[axis].max(inst.aabb_max[axis]);
            }
        }
        Some((min, max))
    }

    fn raycast_filtered(
        &self,
        origin: [f32; 3],
        dir: [f32; 3],
        max_dist: f32,
        min_normal_y: Option<f32>,
    ) -> Option<RayHit> {
        if !vec3_finite(origin) || !vec3_finite(dir) || !max_dist.is_finite() || max_dist <= 0.0 {
            return None;
        }
        let dir_unit = normalize_or_none(dir)?;
        let inv_dir = [
            if dir_unit[0].abs() > 1e-12 {
                1.0 / dir_unit[0]
            } else {
                f32::INFINITY
            },
            if dir_unit[1].abs() > 1e-12 {
                1.0 / dir_unit[1]
            } else {
                f32::INFINITY
            },
            if dir_unit[2].abs() > 1e-12 {
                1.0 / dir_unit[2]
            } else {
                f32::INFINITY
            },
        ];

        let mut best_t = max_dist;
        let mut best_hit: Option<RayHit> = None;

        for (instance_idx, inst) in self.instances.iter().enumerate() {
            if !ray_intersects_aabb(
                origin,
                dir_unit,
                inv_dir,
                inst.aabb_min,
                inst.aabb_max,
                best_t,
            ) {
                continue;
            }
            for &[i0, i1, i2] in &inst.indices {
                let (Some(&v0), Some(&v1), Some(&v2)) = (
                    inst.vertices.get(usize::from(i0)),
                    inst.vertices.get(usize::from(i1)),
                    inst.vertices.get(usize::from(i2)),
                ) else {
                    continue;
                };
                if let Some((t, normal)) = ray_triangle_front(origin, dir_unit, best_t, v0, v1, v2)
                {
                    if let Some(min_ny) = min_normal_y
                        && normal[1] < min_ny
                    {
                        continue;
                    }
                    best_t = t;
                    best_hit = Some(RayHit {
                        t,
                        point: add(origin, scale(dir_unit, t)),
                        normal,
                        surface_id: inst.surface_id,
                        body_index: instance_idx,
                        shape_index: instance_idx,
                    });
                }
            }
        }

        best_hit
    }

    fn resolve_capsule_impl(
        &self,
        foot_pos: [f32; 3],
        radius: f32,
        height: f32,
        ignore_walkable_floors: bool,
    ) -> ([f32; 3], bool) {
        if !vec3_finite(foot_pos) || !radius.is_finite() || radius <= 0.0 {
            return (foot_pos, false);
        }
        let eff_height = height.max(radius * 2.0);
        let y_min_offset = radius;
        let y_max_offset = (eff_height - radius).max(radius);
        let span = y_max_offset - y_min_offset;
        let sample_count = if span <= 1e-4 {
            1
        } else {
            ((span / radius).ceil() as usize + 1).clamp(2, 6)
        };

        let mut pos = foot_pos;
        let mut hit_wall = false;

        for _ in 0..SOLVER_ITERATIONS {
            let mut moved = false;
            let q_min = [
                pos[0] - radius - 1e-3,
                pos[1] - 1e-3,
                pos[2] - radius - 1e-3,
            ];
            let q_max = [
                pos[0] + radius + 1e-3,
                pos[1] + eff_height + 1e-3,
                pos[2] + radius + 1e-3,
            ];

            for inst in &self.instances {
                if !aabb_overlap(q_min, q_max, inst.aabb_min, inst.aabb_max) {
                    continue;
                }
                for &[i0, i1, i2] in &inst.indices {
                    let (Some(&v0), Some(&v1), Some(&v2)) = (
                        inst.vertices.get(usize::from(i0)),
                        inst.vertices.get(usize::from(i1)),
                        inst.vertices.get(usize::from(i2)),
                    ) else {
                        continue;
                    };
                    let Some(face_n) = triangle_normal(v0, v1, v2) else {
                        continue;
                    };
                    if ignore_walkable_floors && face_n[1] >= WALKABLE_MIN_NORMAL_Y {
                        continue;
                    }

                    for s in 0..sample_count {
                        let frac = if sample_count == 1 {
                            0.0
                        } else {
                            s as f32 / (sample_count - 1) as f32
                        };
                        let sphere_center = [pos[0], pos[1] + y_min_offset + span * frac, pos[2]];
                        if let Some(push) =
                            sphere_triangle_push(sphere_center, radius, v0, v1, v2, face_n)
                        {
                            if face_n[1] < WALKABLE_MIN_NORMAL_Y
                                && (push[0] * push[0] + push[2] * push[2]) > 1e-10
                            {
                                hit_wall = true;
                            }
                            pos = add(pos, push);
                            moved = true;
                        }
                    }
                }
            }
            if !moved {
                break;
            }
        }

        (pos, hit_wall)
    }
}

impl CollisionQuery for CollisionWorld {
    fn raycast(&self, origin: [f32; 3], dir: [f32; 3], max_dist: f32) -> Option<RayHit> {
        self.raycast_filtered(origin, dir, max_dist, None)
    }

    fn ground_height_at(&self, pos: [f32; 3], max_drop: f32) -> Option<GroundHit> {
        if !vec3_finite(pos) || !max_drop.is_finite() || max_drop < 0.0 {
            return None;
        }
        let probe_bias = 0.005;
        let origin = [pos[0], pos[1] + probe_bias, pos[2]];
        let hit =
            self.raycast_filtered(origin, [0.0, -1.0, 0.0], max_drop + probe_bias, Some(1e-4))?;
        Some(GroundHit {
            height: hit.point[1],
            normal: hit.normal,
            surface_id: hit.surface_id,
            distance: (pos[1] - hit.point[1]).max(0.0),
        })
    }

    fn resolve_sphere_collision(&self, center: [f32; 3], radius: f32) -> [f32; 3] {
        if !vec3_finite(center) || !radius.is_finite() || radius <= 0.0 {
            return center;
        }
        let mut pos = center;
        let pad = radius + 1e-3;
        for _ in 0..SOLVER_ITERATIONS {
            let mut moved = false;
            let q_min = [pos[0] - pad, pos[1] - pad, pos[2] - pad];
            let q_max = [pos[0] + pad, pos[1] + pad, pos[2] + pad];
            for inst in &self.instances {
                if !aabb_overlap(q_min, q_max, inst.aabb_min, inst.aabb_max) {
                    continue;
                }
                for &[i0, i1, i2] in &inst.indices {
                    let (Some(&v0), Some(&v1), Some(&v2)) = (
                        inst.vertices.get(usize::from(i0)),
                        inst.vertices.get(usize::from(i1)),
                        inst.vertices.get(usize::from(i2)),
                    ) else {
                        continue;
                    };
                    let Some(face_n) = triangle_normal(v0, v1, v2) else {
                        continue;
                    };
                    if let Some(push) = sphere_triangle_push(pos, radius, v0, v1, v2, face_n) {
                        pos = add(pos, push);
                        moved = true;
                    }
                }
            }
            if !moved {
                break;
            }
        }
        pos
    }

    fn move_grounded_capsule(
        &self,
        start: [f32; 3],
        delta: [f32; 3],
        radius: f32,
        height: f32,
    ) -> MoveSweepResult {
        if !vec3_finite(start) || !vec3_finite(delta) || !radius.is_finite() || radius <= 0.0 {
            return MoveSweepResult {
                position: start,
                grounded: false,
                ground_normal: None,
                hit_wall: false,
            };
        }
        if self.instances.is_empty() {
            return MoveSweepResult {
                position: add(start, delta),
                grounded: false,
                ground_normal: None,
                hit_wall: false,
            };
        }

        let eff_height = height.max(radius * 2.0);
        let step_height = (eff_height * 0.25).clamp(0.25, 0.55);

        let mut pos = start;
        let mut hit_wall = false;

        let horiz_len = (delta[0] * delta[0] + delta[2] * delta[2]).sqrt();
        let max_step = (radius * 0.4).max(0.05);
        let substeps = if horiz_len > 1e-6 {
            ((horiz_len / max_step).ceil() as usize).clamp(1, MAX_SWEEP_SUBSTEPS)
        } else {
            1
        };
        let step_x = delta[0] / substeps as f32;
        let step_z = delta[2] / substeps as f32;

        for _ in 0..substeps {
            let before = pos;
            let candidate = [pos[0] + step_x, pos[1], pos[2] + step_z];
            let (slid, step_hit_wall) =
                self.resolve_capsule_impl(candidate, radius, eff_height, true);

            let desired_dist_sq = step_x * step_x + step_z * step_z;
            let slid_dx = slid[0] - before[0];
            let slid_dz = slid[2] - before[2];
            let slid_dist_sq = slid_dx * slid_dx + slid_dz * slid_dz;

            if step_hit_wall && desired_dist_sq > 1e-8 && slid_dist_sq + 1e-5 < desired_dist_sq {
                // Attempt step-up over a low ledge/stair.
                let lifted = [candidate[0], before[1] + step_height, candidate[2]];
                let (lifted_resolved, _) =
                    self.resolve_capsule_impl(lifted, radius, eff_height, true);
                let lift_dx = lifted_resolved[0] - before[0];
                let lift_dz = lifted_resolved[2] - before[2];
                let lift_dist_sq = lift_dx * lift_dx + lift_dz * lift_dz;

                if lift_dist_sq > slid_dist_sq + 1e-5 {
                    let dir_len = desired_dist_sq.sqrt();
                    let dir_x = step_x / dir_len;
                    let dir_z = step_z / dir_len;
                    let mut best_step_y: Option<f32> = None;
                    for probe_scale in [0.0_f32, radius * 0.5, radius * 0.95] {
                        let px = lifted_resolved[0] + dir_x * probe_scale;
                        let pz = lifted_resolved[2] + dir_z * probe_scale;
                        if let Some(floor) =
                            self.ground_height_at([px, lifted_resolved[1], pz], step_height + 0.05)
                            && floor.normal[1] >= WALKABLE_MIN_NORMAL_Y
                            && floor.height >= before[1] - 0.05
                            && floor.height <= before[1] + step_height
                        {
                            best_step_y =
                                Some(best_step_y.map_or(floor.height, |y| y.max(floor.height)));
                        }
                    }
                    if let Some(step_y) = best_step_y {
                        let stepped = [lifted_resolved[0], step_y, lifted_resolved[2]];
                        let (final_stepped, blocked_at_step) =
                            self.resolve_capsule_impl(stepped, radius, eff_height, true);
                        let final_dx = final_stepped[0] - before[0];
                        let final_dz = final_stepped[2] - before[2];
                        if !blocked_at_step
                            || (final_dx * final_dx + final_dz * final_dz) > slid_dist_sq + 1e-5
                        {
                            pos = final_stepped;
                            continue;
                        }
                    }
                }
            }

            if step_hit_wall {
                hit_wall = true;
            }
            pos = slid;

            // Keep foot snapped along walkable slopes during horizontal substeps.
            if delta[1] <= 0.0
                && let Some(floor) = self.ground_height_at(
                    [pos[0], pos[1] + step_height * 0.5, pos[2]],
                    step_height * 0.5 + DEFAULT_SNAP_DISTANCE,
                )
                && floor.normal[1] >= WALKABLE_MIN_NORMAL_Y
                && floor.height <= pos[1] + step_height * 0.5
            {
                pos[1] = floor.height;
            }
        }

        // Apply vertical delta and resolve grounding / ceilings.
        let pre_vertical_y = pos[1];
        pos[1] += delta[1];

        let mut grounded = false;
        let mut ground_normal = None;

        if delta[1] <= 0.0 {
            let sweep_drop = (pre_vertical_y - pos[1]).max(0.0) + DEFAULT_SNAP_DISTANCE;
            let probe_y = pre_vertical_y + step_height * 0.25;
            if let Some(floor) =
                self.ground_height_at([pos[0], probe_y, pos[2]], sweep_drop + step_height * 0.25)
                && floor.normal[1] >= WALKABLE_MIN_NORMAL_Y
                && floor.height >= pos[1] - DEFAULT_SNAP_DISTANCE
                && floor.height <= probe_y + 1e-3
            {
                pos[1] = floor.height;
                grounded = true;
                ground_normal = Some(floor.normal);
            }
        }

        let (final_pos, final_wall) = self.resolve_capsule_impl(pos, radius, eff_height, grounded);
        pos = final_pos;
        hit_wall |= final_wall;

        // Re-verify ground support after final push-out if not jumping upward.
        if !grounded
            && delta[1] <= 0.0
            && let Some(floor) = self.ground_height_at([pos[0], pos[1] + 0.05, pos[2]], 0.1)
            && floor.normal[1] >= WALKABLE_MIN_NORMAL_Y
            && floor.distance <= 0.08
        {
            pos[1] = floor.height;
            grounded = true;
            ground_normal = Some(floor.normal);
        }

        MoveSweepResult {
            position: pos,
            grounded,
            ground_normal,
            hit_wall,
        }
    }
}

fn transform_point(m: &[f32; 16], p: [f32; 3]) -> [f32; 3] {
    [
        p[0] * m[0] + p[1] * m[4] + p[2] * m[8] + m[12],
        p[0] * m[1] + p[1] * m[5] + p[2] * m[9] + m[13],
        p[0] * m[2] + p[1] * m[6] + p[2] * m[10] + m[14],
    ]
}

fn mat3_determinant(m: &[f32; 16]) -> f32 {
    m[0] * (m[5] * m[10] - m[6] * m[9]) - m[1] * (m[4] * m[10] - m[6] * m[8])
        + m[2] * (m[4] * m[9] - m[5] * m[8])
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(v: [f32; 3], s: f32) -> [f32; 3] {
    [v[0] * s, v[1] * s, v[2] * s]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize_or_none(v: [f32; 3]) -> Option<[f32; 3]> {
    let len_sq = dot(v, v);
    if len_sq.is_finite() && len_sq > 1e-12 {
        let inv = 1.0 / len_sq.sqrt();
        Some([v[0] * inv, v[1] * inv, v[2] * inv])
    } else {
        None
    }
}

fn triangle_normal(v0: [f32; 3], v1: [f32; 3], v2: [f32; 3]) -> Option<[f32; 3]> {
    normalize_or_none(cross(sub(v1, v0), sub(v2, v0)))
}

fn aabb_overlap(a_min: [f32; 3], a_max: [f32; 3], b_min: [f32; 3], b_max: [f32; 3]) -> bool {
    a_min[0] <= b_max[0]
        && a_max[0] >= b_min[0]
        && a_min[1] <= b_max[1]
        && a_max[1] >= b_min[1]
        && a_min[2] <= b_max[2]
        && a_max[2] >= b_min[2]
}

fn ray_intersects_aabb(
    origin: [f32; 3],
    dir: [f32; 3],
    inv_dir: [f32; 3],
    b_min: [f32; 3],
    b_max: [f32; 3],
    max_t: f32,
) -> bool {
    let pad = 1e-4;
    let mut tmin = 0.0f32;
    let mut tmax = max_t;
    for axis in 0..3 {
        let min_b = b_min[axis] - pad;
        let max_b = b_max[axis] + pad;
        if dir[axis].abs() <= 1e-12 {
            if origin[axis] < min_b || origin[axis] > max_b {
                return false;
            }
        } else {
            let mut t1 = (min_b - origin[axis]) * inv_dir[axis];
            let mut t2 = (max_b - origin[axis]) * inv_dir[axis];
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            tmin = tmin.max(t1);
            tmax = tmax.min(t2);
            if tmin > tmax {
                return false;
            }
        }
    }
    true
}

/// Front-facing Möller–Trumbore ray-triangle intersection matching `Scooby.exe` (`0x44fa30`).
///
/// Outward face normal is `cross(v1 - v0, v2 - v0)`. Rays hitting from the front side
/// (`dot(normal, dir) < 0`) have `det > 0`.
fn ray_triangle_front(
    origin: [f32; 3],
    dir: [f32; 3],
    max_t: f32,
    v0: [f32; 3],
    v1: [f32; 3],
    v2: [f32; 3],
) -> Option<(f32, [f32; 3])> {
    let e1 = sub(v1, v0);
    let e2 = sub(v2, v0);
    let pvec = cross(dir, e2);
    let det = dot(e1, pvec);
    if det <= 1e-7 {
        return None;
    }
    let inv_det = 1.0 / det;
    let tvec = sub(origin, v0);
    let u = dot(tvec, pvec) * inv_det;
    if !(-1e-5..=1.0 + 1e-5).contains(&u) {
        return None;
    }
    let qvec = cross(tvec, e1);
    let v = dot(dir, qvec) * inv_det;
    if v < -1e-5 || (u + v) > 1.0 + 1e-5 {
        return None;
    }
    let t = dot(e2, qvec) * inv_det;
    if t < 0.0 || t > max_t {
        return None;
    }
    let normal = normalize_or_none(cross(e1, e2))?;
    Some((t, normal))
}

/// Closest point on triangle `(a, b, c)` to point `p` (Christer Ericson, RTCD).
fn closest_point_on_triangle(p: [f32; 3], a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> [f32; 3] {
    let ab = sub(b, a);
    let ac = sub(c, a);
    let ap = sub(p, a);

    let d1 = dot(ab, ap);
    let d2 = dot(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }

    let bp = sub(p, b);
    let d3 = dot(ab, bp);
    let d4 = dot(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }

    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return add(a, scale(ab, v));
    }

    let cp = sub(p, c);
    let d5 = dot(ab, cp);
    let d6 = dot(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }

    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return add(a, scale(ac, w));
    }

    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return add(b, scale(sub(c, b), w));
    }

    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    add(a, add(scale(ab, v), scale(ac, w)))
}

fn sphere_triangle_push(
    center: [f32; 3],
    radius: f32,
    v0: [f32; 3],
    v1: [f32; 3],
    v2: [f32; 3],
    face_n: [f32; 3],
) -> Option<[f32; 3]> {
    let closest = closest_point_on_triangle(center, v0, v1, v2);
    let diff = sub(center, closest);
    let dist_sq = dot(diff, diff);
    if dist_sq >= radius * radius {
        return None;
    }
    if dist_sq > 1e-12 {
        let dist = dist_sq.sqrt();
        let dir = scale(diff, 1.0 / dist);
        if dot(dir, face_n) >= -1e-4 {
            return Some(scale(dir, radius - dist));
        }
        // Shallow penetration behind a front face: push back out along +face_n,
        // ignoring deep back-face contacts so thin walls do not pull spheres across.
        let signed = dot(sub(center, v0), face_n);
        if signed > -0.35 * radius {
            let pen = radius - signed;
            if pen > 0.0 {
                return Some(scale(face_n, pen));
            }
        }
        None
    } else {
        Some(scale(face_n, radius))
    }
}
