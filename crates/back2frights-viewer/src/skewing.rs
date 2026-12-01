//! Procedural `_Skewing` animated prop evaluator matching `Scooby.exe` `0x53dd5f` / `0x53dfb8`.

use back2frights_packfile::{
    assets::{Model, SkewParams},
    packfile_name_hash,
};
use glam::{Mat3, Mat4, Vec3};

use crate::scene::{GpuVertex, SceneData};

/// Single `x_skew<N>` or `x_skewt<N>` skeleton node animated by `FUN_0053dfb8`.
#[derive(Clone, Debug)]
pub struct SkewNode {
    pub node_index: usize,
    pub is_tree: bool,
    pub initial_phase: f32,
    pub base_local: Mat4,
}

/// Bind-pose vertex range of a `_Skewing` model batch driven by a skeleton node.
#[derive(Clone, Debug)]
pub struct SkewDrawSlice {
    pub scene_batch_index: usize,
    pub vertex_start: usize,
    pub node_index: usize,
    pub inv_bind_world: Mat4,
    pub base_vertices: Vec<GpuVertex>,
}

/// One `_Skewing` model's skeleton hierarchy and animated draw slices.
#[derive(Clone, Debug)]
pub struct SkewingModelInstance {
    pub parents: Vec<i32>,
    pub base_locals: Vec<Mat4>,
    pub skew_nodes: Vec<SkewNode>,
    pub slices: Vec<SkewDrawSlice>,
    pub params: SkewParams,
}

/// Collection of all `_Skewing` animated prop instances in a loaded level scene.
#[derive(Clone, Debug, Default)]
pub struct SkewingAnimator {
    pub instances: Vec<SkewingModelInstance>,
    dirty_batches: Vec<usize>,
}

impl SkewingAnimator {
    pub fn is_empty(&self) -> bool {
        self.instances.is_empty()
    }

    /// Return the deduplicated scene batch indices mutated by this animator.
    pub fn dirty_batches(&self) -> &[usize] {
        &self.dirty_batches
    }

    pub fn push_instance(&mut self, instance: SkewingModelInstance) {
        for slice in &instance.slices {
            if !self.dirty_batches.contains(&slice.scene_batch_index) {
                self.dirty_batches.push(slice.scene_batch_index);
            }
        }
        self.instances.push(instance);
    }

    /// Evaluate all `_Skewing` nodes at `time_sec` and write deformed vertices into `scene`.
    pub fn apply_at_time(&self, scene: &mut SceneData, time_sec: f32) {
        let t = if time_sec.is_finite() { time_sec } else { 0.0 };
        for inst in &self.instances {
            let mut locals = inst.base_locals.clone();
            for node in &inst.skew_nodes {
                let (amp, speed) = if node.is_tree {
                    (inst.params.tree_amplitude, inst.params.tree_speed)
                } else {
                    (inst.params.amplitude, inst.params.speed)
                };
                // Matches Scooby.exe FUN_0053dfb8:
                // phase = initial_phase + speed * t
                // angle = sin(phase) * amplitude
                // skew_mat = Identity with row 1 = [sin(angle), cos(angle), 0, 0]
                // result = skew_mat * base_local (row-vector convention), preserving translation
                let phase = node.initial_phase + speed * t;
                let angle = phase.sin() * amp;
                let s = angle.sin();
                let c = angle.cos();
                // Row-vector `v * (skew * base)` == column-vector `(base^T * skew^T) * v`.
                // In glam column-major Mat4 representing row-major layout:
                // row 1 of `skew` is [s, c, 0, 0], so col 0 row 1 = s, col 1 row 1 = c.
                let skew = Mat4::from_cols_array(&[
                    1.0, 0.0, 0.0, 0.0, // col 0
                    s, c, 0.0, 0.0, // col 1 (row-vector row 1 = [s, c, 0, 0])
                    0.0, 0.0, 1.0, 0.0, // col 2
                    0.0, 0.0, 0.0, 1.0, // col 3
                ]);
                let mut combined = node.base_local * skew;
                // Preserve base translation (row 3 in row-major == col 3 in glam Mat4).
                combined.w_axis = node.base_local.w_axis;
                locals[node.node_index] = combined;
            }

            // Compose hierarchical world matrices (row-vector: child * parent == glam parent * child).
            let mut worlds = vec![Mat4::IDENTITY; locals.len()];
            for i in 0..locals.len() {
                let parent = inst.parents[i];
                worlds[i] = if parent >= 0 && (parent as usize) < i {
                    worlds[parent as usize] * locals[i]
                } else {
                    locals[i]
                };
            }

            for slice in &inst.slices {
                let Some(batch) = scene.batches.get_mut(slice.scene_batch_index) else {
                    continue;
                };
                let delta = worlds[slice.node_index] * slice.inv_bind_world;
                let normal_mat = Mat3::from_mat4(delta).inverse().transpose();
                for (offset, src) in slice.base_vertices.iter().enumerate() {
                    let dst_idx = slice.vertex_start + offset;
                    if dst_idx >= batch.vertices.len() {
                        break;
                    }
                    let pos = delta.transform_point3(Vec3::from_array(src.position));
                    let nrm = normal_mat * Vec3::from_array(src.normal);
                    let nrm = if nrm.length_squared() > 1e-12 {
                        nrm.normalize()
                    } else {
                        Vec3::from_array(src.normal)
                    };
                    batch.vertices[dst_idx] = GpuVertex {
                        position: pos.to_array(),
                        normal: nrm.to_array(),
                        uv: src.uv,
                        color: src.color,
                    };
                }
            }
        }
    }
}

/// Detect `x_skew1..16` and `x_skewt1..16` skeleton nodes on a `_Skewing` model,
/// matching `Scooby.exe` `FUN_0053dd5f`.
pub fn detect_skew_nodes(model: &Model<'_>) -> Option<(Vec<i32>, Vec<Mat4>, Vec<SkewNode>)> {
    let raw_parents = model.node_parents();
    let raw_locals = model.node_local_matrices();
    let node_count = raw_parents.len().min(raw_locals.len());
    if node_count == 0 {
        return None;
    }

    let mut parents = Vec::with_capacity(node_count);
    let mut base_locals = Vec::with_capacity(node_count);
    for i in 0..node_count {
        parents.push(i32::from(raw_parents[i]));
        base_locals.push(Mat4::from_cols_array(&raw_locals[i]));
    }

    let mut skew_nodes = Vec::new();
    for idx in 1..=16_u32 {
        let name_prop = format!("x_skew{idx}");
        let hash_prop = packfile_name_hash(name_prop.as_bytes());
        if let Some(node_index) = model.find_node_by_hash(hash_prop)
            && node_index < node_count
        {
            // Deterministic phase in [0, 10) matching FUN_0053dd5f's [0.0, 10.0] range.
            let initial_phase = ((hash_prop % 1000) as f32) * 0.01;
            skew_nodes.push(SkewNode {
                node_index,
                is_tree: false,
                initial_phase,
                base_local: base_locals[node_index],
            });
        }

        let name_tree = format!("x_skewt{idx}");
        let hash_tree = packfile_name_hash(name_tree.as_bytes());
        if let Some(node_index) = model.find_node_by_hash(hash_tree)
            && node_index < node_count
        {
            let initial_phase = ((hash_tree % 1000) as f32) * 0.01;
            skew_nodes.push(SkewNode {
                node_index,
                is_tree: true,
                initial_phase,
                base_local: base_locals[node_index],
            });
        }
    }

    if skew_nodes.is_empty() {
        None
    } else {
        Some((parents, base_locals, skew_nodes))
    }
}

/// Compute hierarchical world bind matrices for a skeleton.
pub fn compute_bind_worlds(parents: &[i32], base_locals: &[Mat4]) -> Vec<Mat4> {
    let mut worlds = vec![Mat4::IDENTITY; base_locals.len()];
    for i in 0..base_locals.len() {
        let parent = parents[i];
        worlds[i] = if parent >= 0 && (parent as usize) < i {
            worlds[parent as usize] * base_locals[i]
        } else {
            base_locals[i]
        };
    }
    worlds
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::SceneBatch;

    #[test]
    fn skewing_animator_leans_y_axis_matching_fun_0053dfb8() {
        let base_vertex = GpuVertex {
            position: [0.0, 2.0, 0.0],
            normal: [0.0, 1.0, 0.0],
            uv: [0.0, 0.0],
            color: [1.0, 1.0, 1.0, 1.0],
        };
        let mut scene = SceneData {
            model_name: "skew_fixture".to_owned(),
            batches: vec![SceneBatch {
                draw_name: "x_skew1".to_owned(),
                vertices: vec![base_vertex],
                indices: vec![0, 0, 0],
                diffuse_color: [1.0; 4],
                texture_index: None,
                texture_stem: None,
                region_index: None,
            }],
            textures: Vec::new(),
            bounds_min: [0.0; 3],
            bounds_max: [2.0; 3],
            center: [0.0; 3],
            radius: 2.0,
            missing_textures: Vec::new(),
            region_graph: None,
            region_names: Vec::new(),
            scene_lighting: None,
            collision_world: None,
        };
        let mut animator = SkewingAnimator::default();
        animator.push_instance(SkewingModelInstance {
            parents: vec![-1],
            base_locals: vec![Mat4::IDENTITY],
            skew_nodes: vec![SkewNode {
                node_index: 0,
                is_tree: false,
                initial_phase: 0.0,
                base_local: Mat4::IDENTITY,
            }],
            slices: vec![SkewDrawSlice {
                scene_batch_index: 0,
                vertex_start: 0,
                node_index: 0,
                inv_bind_world: Mat4::IDENTITY,
                base_vertices: vec![base_vertex],
            }],
            params: SkewParams {
                amplitude: 0.5,
                speed: 1.0,
                tree_amplitude: 0.2,
                tree_speed: 0.4,
            },
        });

        animator.apply_at_time(&mut scene, 0.0);
        let p0 = scene.batches[0].vertices[0].position;
        assert!((p0[0]).abs() < 1e-5 && (p0[1] - 2.0).abs() < 1e-5);

        // At t = pi/2, phase = pi/2 -> sin(phase) = 1.0 -> angle = 0.5 rad.
        // Y-axis vertex [0, 2, 0] leans to [2 * sin(0.5), 2 * cos(0.5), 0].
        animator.apply_at_time(&mut scene, std::f32::consts::FRAC_PI_2);
        let p1 = scene.batches[0].vertices[0].position;
        assert!((p1[0] - 2.0 * 0.5_f32.sin()).abs() < 1e-4, "got {p1:?}");
        assert!((p1[1] - 2.0 * 0.5_f32.cos()).abs() < 1e-4, "got {p1:?}");
    }
}
