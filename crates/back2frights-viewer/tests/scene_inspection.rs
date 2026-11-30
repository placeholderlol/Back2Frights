use back2frights_viewer::{GpuVertex, SceneBatch, SceneData, SceneTexture, inspect::pick_scene};

const ORIGIN: [f32; 3] = [0.0; 3];
const FORWARD: [f32; 3] = [0.0, 0.0, 1.0];

fn batch(name: &str, positions: &[[f32; 3]], indices: &[u32]) -> SceneBatch {
    SceneBatch {
        draw_name: name.to_owned(),
        vertices: positions
            .iter()
            .map(|&position| GpuVertex {
                position,
                normal: FORWARD,
                uv: [0.0; 2],
                color: [1.0; 4],
            })
            .collect(),
        indices: indices.to_vec(),
        diffuse_color: [1.0; 4],
        texture_index: None,
        texture_stem: None,
        region_index: None,
    }
}

fn scene(batches: Vec<SceneBatch>) -> SceneData {
    SceneData {
        model_name: "synthetic".to_owned(),
        batches,
        textures: Vec::new(),
        bounds_min: [-1.0, -1.0, 1.0],
        bounds_max: [1.0, 1.0, 5.0],
        center: [0.0, 0.0, 3.0],
        radius: 3.0,
        missing_textures: Vec::new(),
        region_graph: None,
        region_names: Vec::new(),
        scene_lighting: None,
        collision_world: None,
    }
}

fn triangle(z: f32) -> [[f32; 3]; 3] {
    [[-1.0, -1.0, z], [1.0, -1.0, z], [0.0, 1.0, z]]
}

#[test]
fn picks_nearest_indexed_triangle_and_reports_batch_metadata() {
    let far = batch("far", &triangle(5.0), &[0, 1, 2]);
    let mut near = batch(
        "near",
        &[triangle(3.0), triangle(2.0)].concat(),
        &[0, 1, 2, 5, 4, 3],
    );
    near.texture_index = Some(0);
    near.texture_stem = Some("checker".to_owned());
    near.diffuse_color = [0.25, 0.5, 0.75, 1.0];
    let mut scene = scene(vec![far, near]);
    scene.textures.push(SceneTexture {
        name: "Checker".to_owned(),
        width: 2,
        height: 3,
        mips: vec![vec![255; 24]],
    });

    let hit = pick_scene(&scene, ORIGIN, [0.0, 0.0, 9.0]).expect("center ray hits near triangle");
    assert_eq!((hit.batch_index, hit.triangle_index), (1, 1));
    assert_eq!(hit.position, [0.0, 0.0, 2.0]);
    assert_eq!(hit.distance, 2.0);
    assert_eq!(hit.draw_name, "near");
    assert_eq!(hit.diffuse_color, [0.25, 0.5, 0.75, 1.0]);
    assert_eq!(hit.texture_index, Some(0));
    assert_eq!(hit.texture_stem, Some("checker"));
    assert!(std::ptr::eq(hit.texture.unwrap(), &scene.textures[0]));
    assert!(
        hit.to_string()
            .contains("texture #0 \"Checker\" (2x3, mip levels 1)")
    );

    let hit =
        pick_scene(&scene, [0.0, 0.0, 6.0], [0.0, 0.0, -1.0]).expect("opposite ray hits far batch");
    assert_eq!((hit.batch_index, hit.triangle_index), (0, 0));
    assert_eq!(hit.distance, 1.0);
}

#[test]
fn skips_invalid_triangles_and_preserves_index_order_on_equal_hits() {
    let malformed = batch(
        "malformed",
        &[
            [-1.0, 0.0, 1.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
            [f32::NAN, 1.0, 1.0],
        ],
        &[0, 1, 2, 0, 1, 3, 0, 1, u32::MAX, 0, 1],
    );
    let mut first = batch("first", &triangle(2.0), &[0, 1, 2, 0, 1, 2]);
    first.texture_index = Some(5);
    first.texture_stem = Some("missing".to_owned());
    let second = batch("second", &triangle(2.0), &[0, 2, 1]);
    let scene = scene(vec![malformed, first, second]);

    let hit = pick_scene(&scene, ORIGIN, FORWARD).expect("valid hits follow malformed triangles");
    assert_eq!((hit.batch_index, hit.triangle_index), (1, 0));
    assert_eq!(hit.texture_index, Some(5));
    assert_eq!(hit.texture_stem, Some("missing"));
    assert!(hit.texture.is_none());
}

#[test]
fn rejects_misses_and_invalid_rays() {
    let scene = scene(vec![batch("triangle", &triangle(2.0), &[0, 1, 2])]);
    for (origin, direction) in [
        ([2.0, 0.0, 0.0], FORWARD),
        (ORIGIN, [0.0, 0.0, -1.0]),
        ([0.0, 0.0, 2.0], [1.0, 0.0, 0.0]),
        (ORIGIN, ORIGIN),
        ([f32::NAN, 0.0, 0.0], FORWARD),
        (ORIGIN, [0.0, 0.0, f32::INFINITY]),
    ] {
        assert!(pick_scene(&scene, origin, direction).is_none());
    }
}

#[test]
fn handles_small_geometry_and_distances_above_the_f32_range() {
    let tiny = f32::from_bits(1);
    let tiny_triangle = [[-tiny, -tiny, 1.0], [tiny, -tiny, 1.0], [0.0, tiny, 1.0]];
    let near = scene(vec![batch("tiny", &tiny_triangle, &[0, 1, 2])]);
    let hit = pick_scene(&near, ORIGIN, [0.0, 0.0, tiny]).expect("tiny ray and triangle");
    assert_eq!(hit.distance, 1.0);
    assert_eq!(hit.position, [0.0, 0.0, 1.0]);

    let far = scene(vec![batch("distant", &triangle(f32::MAX), &[0, 1, 2])]);
    let hit = pick_scene(&far, [0.0, 0.0, -f32::MAX], FORWARD).expect("distant triangle");
    assert_eq!(hit.distance, 2.0 * f64::from(f32::MAX));
    assert_eq!(hit.position, [0.0, 0.0, f32::MAX]);
}
