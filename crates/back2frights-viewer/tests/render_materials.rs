use back2frights_viewer::{
    Camera, CameraMode, CameraOptions, GpuVertex, SceneBatch, SceneData, SceneTexture,
    material::{
        AddressMode, CullMode, DepthTest, DiagnosticMode, FilterMode, MaterialLighting,
        MaterialMode, MaterialSettings, MaterialState, SamplerSettings, ShaderTechnique,
    },
    render_offscreen_with_options,
    renderer::{
        RenderStats, render_offscreen_with_materials, render_offscreen_with_stats,
        render_offscreen_with_stats_at_time,
    },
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
        region_index: None,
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
        region_graph: None,
        region_names: Vec::new(),
        scene_lighting: None,
        collision_world: None,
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

fn render_at_time(
    scene: &SceneData,
    materials: &MaterialSettings,
    time_sec: f32,
) -> (Vec<u8>, RenderStats) {
    let camera = Camera::from_options(scene, &camera_options(false));
    render_offscreen_with_stats_at_time(
        scene,
        SIZE,
        SIZE,
        &camera,
        materials,
        DiagnosticMode::Lit,
        time_sec,
    )
    .expect("render fixture offscreen at time")
}

#[test]
fn uv_anim_scrolls_and_quantizes_over_time() {
    let mut batch = quad(0.0, 0.0, 3.0, 0.8, [1.0; 4], 1.0);
    batch.texture_index = Some(0);
    for vertex in &mut batch.vertices {
        vertex.uv = [0.1, 0.5];
    }
    let mut fixture = scene(vec![batch]);
    fixture.textures.push(SceneTexture {
        name: "RedBlueStrip".to_owned(),
        width: 2,
        height: 1,
        mips: vec![vec![255, 0, 0, 255, 0, 0, 255, 255]],
    });
    let overrides = settings([(
        0,
        MaterialState {
            mode: MaterialMode::Opaque,
            lighting: MaterialLighting::Unlit,
            shader: ShaderTechnique::UvAnim,
            uv_scroll: [0.5, 0.0],
            uv_step: [0.5, 0.5],
            sampler: SamplerSettings {
                filter: FilterMode::Nearest,
                ..Default::default()
            },
            ..Default::default()
        },
    )]);

    let (t0, _) = render_at_time(&fixture, &overrides, 0.0);
    let (t_half, _) = render_at_time(&fixture, &overrides, 0.5);
    let (t1, _) = render_at_time(&fixture, &overrides, 1.0);
    assert_linear(pixel(&t0, 64, 64), [1.0, 0.0, 0.0]);
    // time=0.5 gives scroll 0.25, quantized down to 0.0 -> UV 0.1 (still red texel)
    assert_linear(pixel(&t_half, 64, 64), [1.0, 0.0, 0.0]);
    // time=1.0 gives scroll 0.5, quantized to 0.5 -> UV 0.6 (blue texel)
    assert_linear(pixel(&t1, 64, 64), [0.0, 0.0, 1.0]);
}

#[test]
fn sky_pins_depth_to_far_plane() {
    let sky_quad = quad(0.0, 0.0, 1.5, 0.8, [0.0, 0.0, 1.0, 1.0], 1.0);
    let foreground_quad = quad(0.0, 0.0, 3.0, 0.4, [1.0, 0.0, 0.0, 1.0], 1.0);
    let fixture = scene(vec![sky_quad, foreground_quad]);
    let overrides = settings([
        (
            0,
            MaterialState {
                mode: MaterialMode::Opaque,
                lighting: MaterialLighting::Unlit,
                shader: ShaderTechnique::Sky,
                ..Default::default()
            },
        ),
        (
            1,
            MaterialState {
                mode: MaterialMode::Opaque,
                lighting: MaterialLighting::Unlit,
                ..Default::default()
            },
        ),
    ]);
    let (pixels, _) = render(&fixture, &overrides, false, DiagnosticMode::Lit);
    // Center is covered by foreground_quad (z=3.0), which wins depth test against Sky (0.999*w).
    assert_linear(pixel(&pixels, 64, 64), [1.0, 0.0, 0.0]);
    // Outer edge is covered only by sky_quad.
    assert_linear(pixel(&pixels, 20, 64), [0.0, 0.0, 1.0]);
}

#[test]
fn specular_adds_gloss_modulated_highlight() {
    let mut left = quad(-0.55, 0.0, 3.0, 0.35, [0.2, 0.2, 0.2, 1.0], 1.0);
    let mut right = quad(0.55, 0.0, 3.0, 0.35, [0.2, 0.2, 0.2, 1.0], 1.0);
    for vertex in left.vertices.iter_mut().chain(right.vertices.iter_mut()) {
        // Point normal toward the key + view half-vector so specular reflection is strong.
        vertex.normal = [0.24, 0.42, -0.87];
    }
    let mut fixture = scene(vec![left, right]);
    fixture.textures.push(SceneTexture {
        name: "BlackGloss".to_owned(),
        width: 1,
        height: 1,
        mips: vec![vec![0, 0, 0, 255]],
    });
    fixture.textures.push(SceneTexture {
        name: "WhiteGloss".to_owned(),
        width: 1,
        height: 1,
        mips: vec![vec![255, 255, 255, 255]],
    });
    let overrides = settings([
        (
            0,
            MaterialState {
                mode: MaterialMode::Opaque,
                lighting: MaterialLighting::Preview,
                shader: ShaderTechnique::Specular,
                specular_color: [1.0, 0.5, 0.0],
                specular_power: 1.0,
                secondary_texture_index: Some(0),
                ..Default::default()
            },
        ),
        (
            1,
            MaterialState {
                mode: MaterialMode::Opaque,
                lighting: MaterialLighting::Preview,
                shader: ShaderTechnique::Specular,
                specular_color: [1.0, 0.5, 0.0],
                specular_power: 1.0,
                secondary_texture_index: Some(1),
                ..Default::default()
            },
        ),
    ]);
    let (pixels, _) = render(&fixture, &overrides, false, DiagnosticMode::Lit);
    let dark_gloss = pixel(&pixels, 32, 64);
    let bright_gloss = pixel(&pixels, 96, 64);
    assert!(
        bright_gloss[0] > dark_gloss[0] + 50,
        "expected bright gloss highlight ({bright_gloss:?}) > black gloss ({dark_gloss:?})"
    );
}

#[test]
fn water_wii_samples_reflection_with_fresnel_alpha_and_animates() {
    let background = quad(0.0, 0.0, 4.0, 1.5, [0.0, 0.5, 0.0, 1.0], 1.0);
    // Horizontal water sheet spanning X/Z in front of the camera at y = -0.2, z in [1.5, 3.5]
    let water_verts =
        [(-1.5_f32, 1.5_f32), (1.5, 1.5), (1.5, 3.5), (-1.5, 3.5)].map(|(x, z)| GpuVertex {
            position: [x, -0.2, z],
            normal: [0.0, 1.0, 0.0],
            uv: [0.0, 0.0],
            color: [1.0, 1.0, 1.0, 1.0],
        });
    let mut water = SceneBatch {
        draw_name: String::new(),
        vertices: water_verts.to_vec(),
        indices: vec![0, 1, 2, 0, 2, 3],
        diffuse_color: [1.0; 4],
        texture_index: Some(0),
        texture_stem: Some("water_tex".to_owned()),
        region_index: None,
    };
    let mut fixture = scene(vec![background, {
        water.texture_index = Some(0);
        water
    }]);
    // Texture 0: flat tangent-space normal map (0.5, 0.5, 1.0)
    fixture.textures.push(SceneTexture {
        name: "FlatNormal".to_owned(),
        width: 1,
        height: 1,
        mips: vec![vec![128, 128, 255, 255]],
    });
    // Texture 1: 2x1 red/white reflection strip so UV scrolling visibly changes color over time
    fixture.textures.push(SceneTexture {
        name: "WaterReflection".to_owned(),
        width: 2,
        height: 1,
        mips: vec![vec![255, 0, 0, 255, 255, 255, 255, 255]],
    });
    let overrides = settings([
        (
            0,
            MaterialState {
                mode: MaterialMode::Opaque,
                lighting: MaterialLighting::Unlit,
                ..Default::default()
            },
        ),
        (
            1,
            MaterialState {
                mode: MaterialMode::AlphaBlend,
                lighting: MaterialLighting::Unlit,
                shader: ShaderTechnique::WaterWii,
                reflectivity: 0.4,
                secondary_texture_index: Some(1),
                sampler: SamplerSettings {
                    filter: FilterMode::Nearest,
                    ..Default::default()
                },
                ..Default::default()
            },
        ),
    ]);

    let (t0, _) = render_at_time(&fixture, &overrides, 0.0);
    let (t_later, _) = render_at_time(&fixture, &overrides, 5.0);
    let center_t0 = pixel(&t0, 64, 80);
    let center_later = pixel(&t_later, 64, 80);
    // Blue channel includes waterwii's +0.02 tint blended over green background.
    assert!(center_t0[2] > 0, "expected blue tint in {center_t0:?}");
    assert_ne!(
        center_t0, center_later,
        "expected water reflection to animate across time"
    );
}

#[test]
fn original_sh_dynamic_lights_and_fog_render_on_gpu() {
    use back2frights_packfile::assets::{
        DistanceFalloff, FogMode, FogState, LevelLightingDefaults, LightPulseFunc, PointLight,
        SceneLighting,
    };
    use back2frights_viewer::{
        regions::RegionRenderOptions,
        renderer::{LightingOptions, render_offscreen_with_lighting_options},
    };

    let mut fixture = scene(vec![quad(0.0, 0.0, 3.0, 1.0, [1.0, 1.0, 1.0, 1.0], 1.0)]);
    // Quad sits at z=3 with normal (0, 0, -1), camera at (0, 0, 0) looking +Z (view_z = 3.0).
    // Fog linear from start=0.0 to end=6.0 -> fog_factor = 0.5 toward pure blue [0, 0, 1].
    fixture.scene_lighting = Some(SceneLighting {
        defaults: LevelLightingDefaults {
            fog: FogState {
                mode: FogMode::Linear,
                start: 0.0,
                end: 6.0,
                colour_rgba: [0.0, 0.0, 1.0, 1.0],
            },
            ambient_rgb: [0.0, 0.0, 0.0],
            directional_dir_d3d9: [0.0, 0.0, 1.0],
            directional_rgb: [0.0, 0.0, 0.0],
        },
        directional_zones: Vec::new(),
        point_lights: vec![PointLight {
            entity_index: 0,
            aabb_center_d3d9: [0.0, 0.0, 1.0],
            aabb_half_extents: [20.0, 20.0, 20.0],
            position_d3d9: [0.0, 0.0, 1.0],
            colour_rgb: [1.0, 0.0, 0.0],
            reference_brightness: 0.9,
            reference_distance: 4.0,
            distance_func: DistanceFalloff::Medium,
            pulse_func: LightPulseFunc::None,
            func_colour_0: [1.0, 0.0, 0.0],
            func_colour_1: [1.0, 0.0, 0.0],
            func_frequency: 0.0,
            lights_level: true,
            enabled: true,
        }],
        spot_lights: Vec::new(),
    });

    let overrides = settings([(
        0,
        MaterialState {
            mode: MaterialMode::Opaque,
            lighting: MaterialLighting::default(),
            ..Default::default()
        },
    )]);
    let cam = Camera::from_options(&fixture, &camera_options(false));

    let (with_fog, _) = render_offscreen_with_lighting_options(
        &fixture,
        SIZE,
        SIZE,
        &cam,
        &overrides,
        DiagnosticMode::Lit,
        0.0,
        &RegionRenderOptions::default(),
        LightingOptions {
            no_fog: false,
            studio_light: false,
            no_cull: false,
        },
    )
    .unwrap();
    let (no_fog, _) = render_offscreen_with_lighting_options(
        &fixture,
        SIZE,
        SIZE,
        &cam,
        &overrides,
        DiagnosticMode::Lit,
        0.0,
        &RegionRenderOptions::default(),
        LightingOptions {
            no_fog: true,
            studio_light: false,
            no_cull: false,
        },
    )
    .unwrap();

    let p_fog = pixel(&with_fog, 64, 64);
    let p_nofog = pixel(&no_fog, 64, 64);
    // Red point light illuminates the quad without fog; blue channel stays 0 without fog.
    assert!(p_nofog[0] > 100 && p_nofog[2] == 0, "got {p_nofog:?}");
    // With linear fog at 50% toward pure blue, blue rises strongly and red drops.
    assert!(
        p_fog[2] > 100 && p_fog[0] < p_nofog[0],
        "expected fog blend: with_fog={p_fog:?}, no_fog={p_nofog:?}"
    );
}
