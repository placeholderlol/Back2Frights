use std::collections::{HashMap, HashSet};

use back2frights_packfile::assets::{
    ClankBody, ColliderInstance, CollisionWorld, EntityPlacement, HunkFile,
};

use crate::{
    ViewerError,
    scene::{GpuVertex, IDENTITY_TRANSFORM, SceneBatch},
};

/// Extract a [`CollisionWorld`] for a single model by matching `ClankBodyTemplate` resource names.
pub fn extract_single_model_collision(
    hunks: &[HunkFile<'_>],
    model_name: &str,
) -> Result<Option<CollisionWorld>, ViewerError> {
    let target = model_name.to_ascii_lowercase();
    let mut world = CollisionWorld::default();
    for hunk in hunks {
        for resource in hunk.resources() {
            let resource = resource?;
            if resource.class != b"ClankBodyTemplate" {
                continue;
            }
            let name = String::from_utf8_lossy(resource.name);
            if name.to_ascii_lowercase() == target {
                let body = ClankBody::parse(&resource)?;
                world.add_body(&body, None, None);
                if !world.is_empty() {
                    return Ok(Some(world));
                }
            }
        }
    }
    Ok((!world.is_empty()).then_some(world))
}

/// Extract a world-space [`CollisionWorld`] from loaded level hunks, matching static region
/// collision meshes and `EntityPlacement` prop transforms.
pub fn extract_level_collision(
    hunks: &[HunkFile<'_>],
    aliases: &[(String, String)],
) -> Result<Option<CollisionWorld>, ViewerError> {
    let mut bodies: Vec<ClankBody<'_>> = Vec::new();
    let mut body_map: HashMap<String, usize> = HashMap::new();

    for hunk in hunks {
        for resource in hunk.resources() {
            let resource = resource?;
            if resource.class != b"ClankBodyTemplate" {
                continue;
            }
            let body = ClankBody::parse(&resource)?;
            let key = body.name.to_ascii_lowercase();
            if let std::collections::hash_map::Entry::Vacant(slot) = body_map.entry(key) {
                let idx = bodies.len();
                slot.insert(idx);
                bodies.push(body);
            }
        }
    }

    if bodies.is_empty() {
        return Ok(None);
    }

    for (original, alias) in aliases {
        let orig_key = original.to_ascii_lowercase();
        let alias_key = alias.to_ascii_lowercase();
        if let Some(&idx) = body_map.get(&orig_key) {
            body_map.entry(alias_key).or_insert(idx);
        }
    }

    let mut world = CollisionWorld::default();
    let mut seen_region_bodies: HashSet<String> = HashSet::new();
    let mut region_counter = 0usize;

    for hunk in hunks {
        for resource in hunk.resources() {
            let resource = resource?;
            if resource.class != b"EntityPlacement" {
                continue;
            }
            let placement = EntityPlacement::parse(&resource)?;
            let placement_name = String::from_utf8_lossy(resource.name);
            let region_index = Some(region_counter);
            region_counter += 1;

            for suffix in ["", "_skewing"] {
                let candidate = format!("{placement_name}{suffix}");
                let key = candidate.to_ascii_lowercase();
                if seen_region_bodies.insert(key.clone())
                    && let Some(&body_idx) = body_map.get(&key)
                {
                    world.add_body(&bodies[body_idx], None, region_index);
                }
            }

            for entity in placement.entities() {
                let stem = entity
                    .primary_clank_body_stem()
                    .or_else(|| entity.primary_model_stem());
                let Some(stem) = stem else {
                    continue;
                };
                let key = stem.to_ascii_lowercase();
                if let Some(&body_idx) = body_map.get(&key) {
                    let world_transform =
                        entity.d3d9_world_transform().unwrap_or(IDENTITY_TRANSFORM);
                    world.add_body(&bodies[body_idx], Some(world_transform), region_index);
                }
            }
        }
    }

    Ok((!world.is_empty()).then_some(world))
}

/// GPU-ready triangle fill and wireframe edge batches for visualizing a [`CollisionWorld`].
#[derive(Clone, Debug)]
pub struct CollisionOverlayGeometry {
    pub fill_batch: SceneBatch,
    pub wireframe_batch: SceneBatch,
}

/// Build surface-ID-colored filled triangles and deduplicated wireframe edge geometry
/// for all colliders in `world`.
pub fn build_collision_overlay(world: &CollisionWorld) -> Option<CollisionOverlayGeometry> {
    if world.is_empty() {
        return None;
    }

    let total_tris: usize = world.instances.iter().map(|i| i.indices.len()).sum();
    if total_tris == 0 {
        return None;
    }

    let mut fill_vertices = Vec::with_capacity(total_tris * 3);
    let mut fill_indices = Vec::with_capacity(total_tris * 3);
    let mut line_vertices = Vec::with_capacity(total_tris * 4);
    let mut line_indices = Vec::with_capacity(total_tris * 6);
    let mut seen_edges: HashSet<(u16, u16)> = HashSet::new();

    for inst in &world.instances {
        let base_rgb = surface_color(inst.surface_id);
        let fill_color = [base_rgb[0], base_rgb[1], base_rgb[2], 1.0];
        let wire_color = [
            (base_rgb[0] * 1.15 + 0.12).min(1.0),
            (base_rgb[1] * 1.15 + 0.12).min(1.0),
            (base_rgb[2] * 1.15 + 0.12).min(1.0),
            1.0,
        ];

        append_instance_fill(inst, fill_color, &mut fill_vertices, &mut fill_indices);
        append_instance_wireframe(
            inst,
            wire_color,
            &mut seen_edges,
            &mut line_vertices,
            &mut line_indices,
        );
    }

    if fill_indices.is_empty() {
        return None;
    }

    Some(CollisionOverlayGeometry {
        fill_batch: SceneBatch {
            draw_name: "<collision-fill>".to_owned(),
            vertices: fill_vertices,
            indices: fill_indices,
            diffuse_color: [1.0, 1.0, 1.0, 1.0],
            texture_index: None,
            texture_stem: None,
            region_index: None,
        },
        wireframe_batch: SceneBatch {
            draw_name: "<collision-wireframe>".to_owned(),
            vertices: line_vertices,
            indices: line_indices,
            diffuse_color: [1.0, 1.0, 1.0, 1.0],
            texture_index: None,
            texture_stem: None,
            region_index: None,
        },
    })
}

fn append_instance_fill(
    inst: &ColliderInstance,
    color: [f32; 4],
    vertices: &mut Vec<GpuVertex>,
    indices: &mut Vec<u32>,
) {
    for &[i0, i1, i2] in &inst.indices {
        let (Some(&v0), Some(&v1), Some(&v2)) = (
            inst.vertices.get(usize::from(i0)),
            inst.vertices.get(usize::from(i1)),
            inst.vertices.get(usize::from(i2)),
        ) else {
            continue;
        };
        let normal = face_normal(v0, v1, v2);
        let base = vertices.len() as u32;
        for pos in [v0, v1, v2] {
            vertices.push(GpuVertex {
                position: pos,
                normal,
                uv: [0.0, 0.0],
                color,
            });
        }
        indices.extend_from_slice(&[base, base + 1, base + 2]);
    }
}

fn append_instance_wireframe(
    inst: &ColliderInstance,
    color: [f32; 4],
    seen_edges: &mut HashSet<(u16, u16)>,
    vertices: &mut Vec<GpuVertex>,
    indices: &mut Vec<u32>,
) {
    seen_edges.clear();
    let base = vertices.len() as u32;
    for &pos in &inst.vertices {
        vertices.push(GpuVertex {
            position: pos,
            normal: [0.0, 1.0, 0.0],
            uv: [0.0, 0.0],
            color,
        });
    }
    for &[i0, i1, i2] in &inst.indices {
        for (a, b) in [(i0, i1), (i1, i2), (i2, i0)] {
            let edge = if a <= b { (a, b) } else { (b, a) };
            if usize::from(edge.1) < inst.vertices.len() && seen_edges.insert(edge) {
                indices.push(base + u32::from(edge.0));
                indices.push(base + u32::from(edge.1));
            }
        }
    }
}

fn face_normal(v0: [f32; 3], v1: [f32; 3], v2: [f32; 3]) -> [f32; 3] {
    let e1 = [v1[0] - v0[0], v1[1] - v0[1], v1[2] - v0[2]];
    let e2 = [v2[0] - v0[0], v2[1] - v0[1], v2[2] - v0[2]];
    let nx = e1[1] * e2[2] - e1[2] * e2[1];
    let ny = e1[2] * e2[0] - e1[0] * e2[2];
    let nz = e1[0] * e2[1] - e1[1] * e2[0];
    let len_sq = nx * nx + ny * ny + nz * nz;
    if len_sq > 1e-12 {
        let inv = 1.0 / len_sq.sqrt();
        [nx * inv, ny * inv, nz * inv]
    } else {
        [0.0, 1.0, 0.0]
    }
}

/// Deterministic high-contrast RGB color keyed by collision `surface_id`.
pub fn surface_color(surface_id: u16) -> [f32; 3] {
    match surface_id {
        0 => [0.22, 0.78, 0.88],  // default generic cyan
        1 => [0.30, 0.85, 0.38],  // grass / ground green
        2 => [0.85, 0.68, 0.25],  // dirt / sand ochre
        3 => [0.55, 0.62, 0.72],  // stone / concrete slate
        4 => [0.76, 0.45, 0.22],  // wood / plank brown
        5 => [0.68, 0.78, 0.90],  // metal / glass steel
        9 => [0.95, 0.52, 0.18],  // interactive vehicle / prop orange
        10 => [0.92, 0.82, 0.20], // lever / switch gold
        25 => [0.90, 0.30, 0.58], // rope / bridge / special magenta
        _ => {
            let hue = ((u32::from(surface_id) * 137) % 360) as f32;
            hsv_to_rgb(hue, 0.78, 0.92)
        }
    }
}

fn hsv_to_rgb(h_deg: f32, s: f32, v: f32) -> [f32; 3] {
    let c = v * s;
    let h = h_deg / 60.0;
    let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
    let (r1, g1, b1) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    [r1 + m, g1 + m, b1 + m]
}
