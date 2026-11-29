use back2frights_viewer::{
    Camera, CameraMode, CameraOptions, GpuVertex, SceneBatch, SceneData, SceneTexture,
    material::{
        AddressMode, CullMode, DepthTest, DiagnosticMode, FilterMode, MaterialLighting,
        MaterialMode, MaterialSettings, MaterialState, SamplerSettings,
    },
    render_offscreen_with_options,
    renderer::{RenderStats, render_offscreen_with_materials, render_offscreen_with_stats},
};

const SIZE: u32 = 128;
const CLEAR: [f32; 3] = [0.04, 0.05, 0.08];

fn quad(
    x: f32,
    y: f32,
    z: f32,
    half_size: f32,
    diffuse: [f32; 4],
    vertex_alpha: f32,
) -> SceneBatch {
    let vertices =
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(side_x, side_y)| GpuVertex {
            position: [x + side_x * half_size, y + side_y * half_size, z],
            normal: [0.0, 0.0, -1.0],
            uv: [0.5, 0.5],
            color: [1.0, 1.0, 1.0, vertex_alpha],
        });
    SceneBatch {
        draw_name: String::new(),
        vertices: vertices.to_vec(),
        indices: vec![0, 1, 2, 0, 2, 3],
        diffuse_color: diffuse,
        texture_index: None,
        texture_stem: None,
    }
}

fn scene(batches: Vec<SceneBatch>) -> SceneData {
    SceneData {
        model_name: "Material fixture".to_owned(),
        batches,
        textures: Vec::new(),
        bounds_min: [-1.0, -1.0, 1.0],
        bounds_max: [1.0, 1.0, 5.0],
        center: [0.0, 0.0, 3.0],
        radius: 3.0,
        missing_textures: Vec::new(),
    }
}

fn camera_options(behind: bool) -> CameraOptions {
    CameraOptions {
        mode: CameraMode::FreeFly,
        yaw_deg: if behind { 180.0 } else { 0.0 },
        pitch_deg: 0.0,
        eye: Some([0.0, 0.0, if behind { 6.0 } else { 0.0 }]),
        move_speed: None,
    }
}

fn settings(overrides: impl IntoIterator<Item = (usize, MaterialState)>) -> MaterialSettings {
    MaterialSettings {
        batch_overrides: overrides.into_iter().collect(),
    }
}

fn mode(mode: MaterialMode) -> MaterialState {
    MaterialState {
        mode,
        ..Default::default()
    }
}

fn render(
    scene: &SceneData,
    materials: &MaterialSettings,
    behind: bool,
    diagnostic: DiagnosticMode,
) -> (Vec<u8>, RenderStats) {
    let camera = Camera::from_options(scene, &camera_options(behind));
    render_offscreen_with_stats(scene, SIZE, SIZE, &camera, materials, diagnostic)
        .expect("render fixture offscreen")
}

fn pixel(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
    let index = ((y * SIZE + x) * 4) as usize;
    rgba[index..index + 4].try_into().unwrap()
}

fn assert_linear(actual: [u8; 4], rgb: [f32; 3]) {
    let expected = rgb.map(|value| {
        let srgb = if value <= 0.0031308 {
            12.92 * value
        } else {
            1.055 * value.powf(1.0 / 2.4) - 0.055
        };
        (srgb.clamp(0.0, 1.0) * 255.0).round() as u8
    });
    for (actual, expected) in actual[..3].iter().zip(expected) {
        assert!(
            actual.abs_diff(expected) <= 2,
            "channel {actual}, expected {expected}"
        );
    }
    assert_eq!(actual[3], 255);
}

#[test]
fn authored_alpha_and_blend_equations() {
    let cases = [
        (MaterialMode::Opaque, [1.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        (
            MaterialMode::Cutout { threshold: 0.25 },
            [0.0, 1.0, 0.0, 0.5],
            [0.0, 1.0, 0.0],
        ),
        (
            MaterialMode::Cutout { threshold: 0.26 },
            [0.0, 1.0, 0.0, 0.5],
            CLEAR,
        ),
        (
            MaterialMode::AlphaBlend,
            [1.0, 0.0, 0.0, 0.5],
            [0.25 + CLEAR[0] * 0.75, CLEAR[1] * 0.75, CLEAR[2] * 0.75],
        ),
        (
            MaterialMode::Additive,
            [0.0, 1.0, 0.0, 0.5],
            [CLEAR[0], CLEAR[1] + 0.25, CLEAR[2]],
        ),
        (
            MaterialMode::Premultiplied,
            [0.25, 0.0, 0.0, 0.5],
            [0.25 + CLEAR[0] * 0.75, CLEAR[1] * 0.75, CLEAR[2] * 0.75],
        ),
        (
            MaterialMode::Multiply,
            [0.5, 0.0, 1.0, 0.5],
            [CLEAR[0] * 0.5, 0.0, CLEAR[2]],
        ),
        (
            MaterialMode::ReverseSubtract,
            [0.01, 0.02, 0.03, 0.5],
            [CLEAR[0] - 0.01, CLEAR[1] - 0.02, CLEAR[2] - 0.03],
        ),
        (MaterialMode::Multiply, [0.0, 0.0, 0.0, 0.0], CLEAR),
    ];
    let fixture = scene(
        cases
            .iter()
            .enumerate()
            .map(|(index, &(_, diffuse, _))| {
                let x = (index % 3) as f32 * 0.65 - 0.65;
                let y = 0.65 - (index / 3) as f32 * 0.65;
                quad(x, y, 3.0, 0.25, diffuse, 0.5)
            })
            .collect(),
    );
    let overrides = settings(cases.iter().enumerate().map(|(index, &(material, _, _))| {
        (
            index,
            MaterialState {
                mode: material,
                lighting: MaterialLighting::Unlit,
                discard_zero_alpha: index == 8,
                ..Default::default()
            },
        )
    }));
    let (pixels, stats) = render(&fixture, &overrides, false, DiagnosticMode::Lit);
    assert_eq!(stats.pipeline_count, 6);
    for (index, &(_, _, color)) in cases.iter().enumerate() {
        assert_linear(
            pixel(
                &pixels,
                26 + (index % 3) as u32 * 38,
                26 + (index / 3) as u32 * 38,
            ),
            color,
        );
    }
}

#[test]
fn legacy_coverage_and_material_binding_reuse() {
    let mut left = quad(-0.55, 0.0, 3.0, 0.3, [1.0, 0.0, 0.0, 0.25], 0.0);
    left.texture_index = Some(99);
    let right = quad(0.55, 0.0, 3.0, 0.3, left.diffuse_color, 0.0);
    let below_cutoff = quad(0.0, 0.0, 3.0, 0.24, [1.0, 0.0, 0.0, 0.24], 1.0);
    let fixture = scene(vec![left, right, below_cutoff]);
    let camera = camera_options(false);
    let legacy = render_offscreen_with_options(&fixture, SIZE, SIZE, &camera).unwrap();
    let explicit_default = render_offscreen_with_materials(
        &fixture,
        SIZE,
        SIZE,
        &camera,
        &MaterialSettings::default(),
    )
    .unwrap();
    assert_eq!(legacy, explicit_default);
    let (pixels, stats) = render(
        &fixture,
        &MaterialSettings::default(),
        false,
        DiagnosticMode::Unlit,
    );
    assert_eq!(
        stats,
        RenderStats {
            pipeline_count: 1,
            material_binding_count: 2,
            uploaded_textures: 0,
            texture_bytes: 4,
        }
    );
    assert_linear(pixel(&pixels, 32, 64), [1.0, 0.0, 0.0]);
    assert_linear(pixel(&pixels, 96, 64), [1.0, 0.0, 0.0]);
    assert_linear(pixel(&pixels, 64, 64), CLEAR);
    let (batches, _) = render(
        &fixture,
        &MaterialSettings::default(),
        false,
        DiagnosticMode::Batches,
    );
    assert_ne!(pixel(&batches, 32, 64), pixel(&batches, 96, 64));
}

#[test]
fn transparent_batches_sort_by_indexed_bounds_and_camera_depth() {
    let mut near = quad(0.0, 0.0, 2.0, 0.6, [1.0, 0.0, 0.0, 0.5], 1.0);
    let far = quad(0.0, 0.0, 4.0, 0.8, [0.0, 0.0, 1.0, 0.5], 1.0);
    let mut unused = near.vertices[0];
    unused.position[2] = 30.0;
    near.vertices.push(unused);
    let fixture = scene(vec![near, far]);
    let alpha = mode(MaterialMode::AlphaBlend);
    let overrides = settings([(0, alpha), (1, alpha)]);
    let (forward, _) = render(&fixture, &overrides, false, DiagnosticMode::Unlit);
    let (reverse, _) = render(&fixture, &overrides, true, DiagnosticMode::Unlit);
    let red_over_blue = [
        0.5 + CLEAR[0] * 0.25,
        CLEAR[1] * 0.25,
        0.25 + CLEAR[2] * 0.25,
    ];
    let blue_over_red = [
        0.25 + CLEAR[0] * 0.25,
        CLEAR[1] * 0.25,
        0.5 + CLEAR[2] * 0.25,
    ];
    assert_linear(pixel(&forward, 64, 64), red_over_blue);
    assert_linear(pixel(&reverse, 64, 64), blue_over_red);

    let authored_order = settings([
        (0, alpha),
        (
            1,
            MaterialState {
                render_order: 1,
                ..alpha
            },
        ),
    ]);
    let (ordered, _) = render(&fixture, &authored_order, false, DiagnosticMode::Unlit);
    assert_linear(pixel(&ordered, 64, 64), blue_over_red);
    let writes_depth = settings([
        (
            0,
            MaterialState {
                depth_write: Some(true),
                ..alpha
            },
        ),
        (
            1,
            MaterialState {
                render_order: 1,
                ..alpha
            },
        ),
    ]);
    let (blocked, _) = render(&fixture, &writes_depth, false, DiagnosticMode::Unlit);
    assert_linear(
        pixel(&blocked, 64, 64),
        [0.5 + CLEAR[0] * 0.5, CLEAR[1] * 0.5, CLEAR[2] * 0.5],
    );
}

#[test]
fn culling_sampling_and_depth_compare() {
    let red = [1.0, 0.0, 0.0, 1.0];
    let green = [0.0, 1.0, 0.0, 1.0];
    let front = quad(-0.55, 0.55, 3.0, 0.24, red, 1.0);
    let mut back = quad(0.55, 0.55, 3.0, 0.24, red, 1.0);
    back.indices = vec![0, 2, 1, 0, 3, 2];
    let less = quad(-0.55, -0.55, 3.0, 0.24, red, 1.0);
    let less_equal = quad(0.55, -0.55, 3.0, 0.24, red, 1.0);
    let mut repeat = quad(-0.55, 0.0, 3.0, 0.24, [1.0; 4], 1.0);
    let mut clamp = quad(0.55, 0.0, 3.0, 0.24, [1.0; 4], 1.0);
    for batch in [&mut repeat, &mut clamp] {
        batch.texture_index = Some(0);
        for vertex in &mut batch.vertices {
            vertex.uv = [1.1, 0.5];
        }
    }
    let culled = MaterialState {
        cull: CullMode::Back,
        ..Default::default()
    };
    let nearest = SamplerSettings {
        filter: FilterMode::Nearest,
        ..Default::default()
    };
    let overrides = settings([
        (0, culled),
        (1, culled),
        (
            5,
            MaterialState {
                depth_test: DepthTest::LessEqual,
                ..Default::default()
            },
        ),
        (
            6,
            MaterialState {
                sampler: nearest,
                ..Default::default()
            },
        ),
        (
            7,
            MaterialState {
                sampler: SamplerSettings {
                    address_u: AddressMode::Clamp,
                    ..nearest
                },
                ..Default::default()
            },
        ),
    ]);
    let mut fixture = scene(vec![
        front,
        back,
        less,
        less_equal,
        quad(-0.55, -0.55, 3.0, 0.24, green, 1.0),
        quad(0.55, -0.55, 3.0, 0.24, green, 1.0),
        repeat,
        clamp,
    ]);
    fixture.textures.push(SceneTexture {
        name: "Two texels".to_owned(),
        width: 2,
        height: 1,
        mips: vec![vec![255, 0, 0, 255, 0, 0, 255, 255]],
    });
    let (pixels, stats) = render(&fixture, &overrides, false, DiagnosticMode::Unlit);
    assert_eq!(stats.pipeline_count, 3);
    assert_eq!(stats.material_binding_count, 4);
    assert_linear(pixel(&pixels, 32, 32), [1.0, 0.0, 0.0]);
    assert_linear(pixel(&pixels, 96, 32), CLEAR);
    assert_linear(pixel(&pixels, 32, 64), [1.0, 0.0, 0.0]);
    assert_linear(pixel(&pixels, 96, 64), [0.0, 0.0, 1.0]);
    assert_linear(pixel(&pixels, 32, 96), [1.0, 0.0, 0.0]);
    assert_linear(pixel(&pixels, 96, 96), [0.0, 1.0, 0.0]);
}
