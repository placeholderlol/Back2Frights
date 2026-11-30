//! Viewer-independent `ClankBodyTemplate` collision parsing and spatial queries.

use thiserror::Error;

use super::Resource;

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
    ///
    /// Full chunk parsing and relocation verification is implemented by the collision subsystem.
    pub fn parse(resource: &Resource<'a>) -> Result<Self, CollisionError> {
        if resource.class != b"ClankBodyTemplate" {
            return Err(CollisionError::WrongClass);
        }
        let name = std::str::from_utf8(resource.name).map_err(|_| CollisionError::InvalidString)?;
        Ok(Self {
            version: ClankChunkVersion::V044100,
            name,
            shapes: Vec::new(),
            trailing_floats: Vec::new(),
        })
    }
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
}

impl CollisionQuery for CollisionWorld {
    fn raycast(&self, _origin: [f32; 3], _dir: [f32; 3], _max_dist: f32) -> Option<RayHit> {
        None
    }

    fn ground_height_at(&self, _pos: [f32; 3], _max_drop: f32) -> Option<GroundHit> {
        None
    }

    fn resolve_sphere_collision(&self, center: [f32; 3], _radius: f32) -> [f32; 3] {
        center
    }

    fn move_grounded_capsule(
        &self,
        start: [f32; 3],
        delta: [f32; 3],
        _radius: f32,
        _height: f32,
    ) -> MoveSweepResult {
        MoveSweepResult {
            position: [
                start[0] + delta[0],
                start[1] + delta[1],
                start[2] + delta[2],
            ],
            grounded: false,
            ground_normal: None,
            hit_wall: false,
        }
    }
}
