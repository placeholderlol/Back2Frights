//! Ray inspection of decoded viewer geometry.

use std::fmt;

use glam::{DVec3, Vec3};

use crate::scene::{SceneData, SceneTexture};

/// The nearest triangle along a scene ray, with its render batch metadata.
#[derive(Clone, Copy, Debug)]
pub struct SceneHit<'a> {
    /// Zero-based index in [`SceneData::batches`].
    pub batch_index: usize,
    /// Zero-based index of the triangle within the batch's index triples.
    pub triangle_index: usize,
    /// Distance from the ray origin in scene units.
    pub distance: f64,
    /// Intersection in the coordinate space of the scene vertices.
    pub position: [f32; 3],
    /// Draw name stored on the assembled batch.
    pub draw_name: &'a str,
    /// RGBA diffuse color stored on the batch.
    pub diffuse_color: [f32; 4],
    /// Texture index specified by the batch, if any.
    pub texture_index: Option<usize>,
    /// Texture stem specified by the batch, if any.
    pub texture_stem: Option<&'a str>,
    /// Decoded texture resolved by the batch's index.
    pub texture: Option<&'a SceneTexture>,
}

impl fmt::Display for SceneHit<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [x, y, z] = self.position;
        write!(
            f,
            "batch {} triangle {} draw {:?}, distance {:.3}, position [{x:.3}, {y:.3}, {z:.3}], diffuse {:?}, ",
            self.batch_index,
            self.triangle_index,
            self.draw_name,
            self.distance,
            self.diffuse_color,
        )?;
        match (self.texture_index, self.texture) {
            (Some(index), Some(texture)) => write!(
                f,
                "texture #{index} {:?} ({}x{}, mip levels {})",
                texture.name,
                texture.width,
                texture.height,
                texture.mips.len(),
            )?,
            (Some(index), None) => write!(f, "unavailable texture #{index}")?,
            _ if self.texture_stem.is_some() => f.write_str("unresolved texture")?,
            _ => f.write_str("no texture")?,
        }
        if let Some(stem) = self.texture_stem {
            write!(f, ", texture stem {stem:?}")?;
        }
        Ok(())
    }
}

/// Find the closest indexed triangle hit by the ray in either winding order.
///
/// Both ray vectors use scene coordinates. The direction may have any nonzero
/// length. Hits at the ray origin are included. An invalid ray or a miss returns
/// `None`. Invalid triangles and incomplete index triples are skipped. For
/// coincident hits, the first triangle in batch and index order wins.
pub fn pick_scene(
    scene: &SceneData,
    origin: [f32; 3],
    direction: [f32; 3],
) -> Option<SceneHit<'_>> {
    pick_scene_filtered(scene, origin, direction, |_, _| true)
}

/// Find the closest indexed triangle hit by the ray across batches matching `is_batch_visible`.
pub fn pick_scene_filtered<'a>(
    scene: &'a SceneData,
    origin: [f32; 3],
    direction: [f32; 3],
    is_batch_visible: impl Fn(usize, &crate::scene::SceneBatch) -> bool,
) -> Option<SceneHit<'a>> {
    // Use f64 to keep arithmetic finite over the full range of f32 coordinates.
    let origin = Vec3::from_array(origin).as_dvec3();
    let direction = Vec3::from_array(direction).as_dvec3();
    if !origin.is_finite() || !direction.is_finite() || direction == DVec3::ZERO {
        return None;
    }
    let direction = direction.normalize();

    let mut nearest = None;
    let mut nearest_distance = f64::INFINITY;
    for (batch_index, batch) in scene.batches.iter().enumerate() {
        if !is_batch_visible(batch_index, batch) {
            continue;
        }
        let (triangles, _) = batch.indices.as_chunks::<3>();
        for (triangle_index, &[a, b, c]) in triangles.iter().enumerate() {
            let (Some(a), Some(b), Some(c)) = (
                batch.vertices.get(a as usize),
                batch.vertices.get(b as usize),
                batch.vertices.get(c as usize),
            ) else {
                continue;
            };
            let a = Vec3::from_array(a.position).as_dvec3();
            let b = Vec3::from_array(b.position).as_dvec3();
            let c = Vec3::from_array(c.position).as_dvec3();
            if let Some((distance, u, v)) = intersect_triangle(origin, direction, a, b, c)
                && distance < nearest_distance
            {
                nearest_distance = distance;
                nearest = Some((
                    batch_index,
                    triangle_index,
                    a * (1.0 - (u + v)) + b * u + c * v,
                ));
            }
        }
    }

    let (batch_index, triangle_index, position) = nearest?;
    let batch = &scene.batches[batch_index];
    Some(SceneHit {
        batch_index,
        triangle_index,
        distance: nearest_distance,
        position: position.as_vec3().to_array(),
        draw_name: &batch.draw_name,
        diffuse_color: batch.diffuse_color,
        texture_index: batch.texture_index,
        texture_stem: batch.texture_stem.as_deref(),
        texture: batch
            .texture_index
            .and_then(|index| scene.textures.get(index)),
    })
}

fn intersect_triangle(
    origin: DVec3,
    direction: DVec3,
    a: DVec3,
    b: DVec3,
    c: DVec3,
) -> Option<(f64, f64, f64)> {
    if !(a.is_finite() && b.is_finite() && c.is_finite()) {
        return None;
    }

    // Möller–Trumbore intersection. Scale the parallel test by the area so
    // small triangles are still selectable and zero-area triangles are rejected.
    let ab = b - a;
    let ac = c - a;
    let normal = ab.cross(ac);
    let determinant = -normal.dot(direction);
    let epsilon_squared = f64::EPSILON * f64::EPSILON;
    if determinant * determinant <= epsilon_squared * normal.length_squared() {
        return None;
    }

    let inverse_determinant = determinant.recip();
    let offset = origin - a;
    let p = direction.cross(ac);
    let u = offset.dot(p) * inverse_determinant;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = offset.cross(ab);
    let v = direction.dot(q) * inverse_determinant;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }

    let distance = ac.dot(q) * inverse_determinant;
    (distance >= 0.0).then_some((distance, u, v))
}
