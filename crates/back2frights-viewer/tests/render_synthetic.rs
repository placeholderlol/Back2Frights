use std::collections::{HashMap, HashSet};

use back2frights_packfile::assets::{HunkFile, Model};
use back2frights_viewer::{
    Camera, CameraMode, CameraOptions, ModelInstance, SceneData, collect_textures,
    render_offscreen, render_offscreen_with_options, write_png,
};
use glam::Vec3;
use winit::keyboard::KeyCode;

fn chunk(out: &mut Vec<u8>, tag: u32, payload: &[u8]) {
    out.extend((payload.len() as u32).to_le_bytes());
    out.extend(tag.to_le_bytes());
    out.extend(payload);
}

fn append_resource(out: &mut Vec<u8>, class: &str, name: &str, children: &[(u32, &[u8])]) {
    let mut descriptor = vec![0u8; 4];
    descriptor.extend((children.len() as u16).to_le_bytes());
    descriptor.extend(((class.len() + 1) as u16).to_le_bytes());
    descriptor.extend(((name.len() + 1) as u16).to_le_bytes());
    descriptor.extend_from_slice(class.as_bytes());
    descriptor.push(0);
    descriptor.extend_from_slice(name.as_bytes());
    descriptor.push(0);
    chunk(out, 0x40071, &descriptor);
    for (tag, payload) in children {
        chunk(out, *tag, payload);
    }
    chunk(out, 0x40072, &[]);
}

fn write_u16(buf: &mut [u8], off: usize, val: u16) {
    buf[off..off + 2].copy_from_slice(&val.to_le_bytes());
}

fn write_i16(buf: &mut [u8], off: usize, val: i16) {
    buf[off..off + 2].copy_from_slice(&val.to_le_bytes());
}

fn write_u32(buf: &mut [u8], off: usize, val: u32) {
    buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
}

fn write_i32(buf: &mut [u8], off: usize, val: i32) {
    buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
}

fn write_f32(buf: &mut [u8], off: usize, val: f32) {
    buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
}

fn push_cstr(buf: &mut Vec<u8>, s: &str) -> u32 {
    let off = buf.len() as u32;
    buf.extend_from_slice(s.as_bytes());
    buf.push(0);
    off
}

fn decl_elem(stream: u16, offset: u16, storage_type: u8, usage: u8, usage_index: u8) -> [u8; 8] {
    let mut out = [0u8; 8];
    out[..2].copy_from_slice(&stream.to_le_bytes());
    out[2..4].copy_from_slice(&offset.to_le_bytes());
    out[4] = storage_type;
    out[5] = 0;
    out[6] = usage;
    out[7] = usage_index;
    out
}

fn decl_end() -> [u8; 8] {
    decl_elem(0xff, 0, 17, 0, 0)
}

fn build_checker_texture_chunks(res_name: &str, tex_name: &str) -> (Vec<u8>, Vec<u8>) {
    // 4x4 BGRA8 checkerboard (mip 0: 4x4, mip 1: 2x2, mip 2: 1x1)
    let mut descriptor = vec![0u8; 96];
    write_u32(&mut descriptor, 4, 1);
    write_u16(&mut descriptor, 48, 4);
    write_u16(&mut descriptor, 50, 4);
    write_u16(&mut descriptor, 54, 3);
    write_u32(&mut descriptor, 56, 0x15); // D3DFMT_A8R8G8B8 (BGRA8)
    let name_bytes = tex_name.as_bytes();
    let copy_len = name_bytes.len().min(32);
    descriptor[0x40..0x40 + copy_len].copy_from_slice(&name_bytes[..copy_len]);

    let mut pixels = Vec::new();
    let orange_bgra = [0u8, 128, 255, 255];
    let cyan_bgra = [255u8, 255, 0, 255];

    // Mip 0: 4x4
    for y in 0..4 {
        for x in 0..4 {
            let color = if (x + y) % 2 == 0 {
                orange_bgra
            } else {
                cyan_bgra
            };
            pixels.extend_from_slice(&color);
        }
    }
    // Mip 1: 2x2
    for y in 0..2 {
        for x in 0..2 {
            let color = if (x + y) % 2 == 0 {
                orange_bgra
            } else {
                cyan_bgra
            };
            pixels.extend_from_slice(&color);
        }
    }
    // Mip 2: 1x1
    pixels.extend_from_slice(&[128u8, 192, 128, 255]);

    let _ = res_name;
    (descriptor, pixels)
}

fn push_vertex(vb: &mut Vec<u8>, pos: [f32; 3], normal: [f32; 3], uv: [f32; 2], bgra: [u8; 4]) {
    for v in pos {
        vb.extend_from_slice(&v.to_le_bytes());
    }
    for v in normal {
        vb.extend_from_slice(&v.to_le_bytes());
    }
    for v in uv {
        vb.extend_from_slice(&v.to_le_bytes());
    }
    vb.extend_from_slice(&bgra);
}

fn build_synthetic_cube_hunk() -> Vec<u8> {
    let mut out = Vec::new();
    chunk(&mut out, 0x40070, &[0u8; 0x250]);

    // 1. Add synthetic checkerboard RenderTextureSet
    let (tex_desc, tex_pixels) = build_checker_texture_chunks("checker_res", "CheckerBoard");
    append_resource(
        &mut out,
        "RenderTextureSet",
        "checker_res",
        &[(0x41056, &tex_desc), (0x40002, &[]), (0x40057, &tex_pixels)],
    );

    // 2. Build cube geometry: 6 faces * 4 verts = 24 verts (stride 36 bytes), 12 triangles = 36 indices
    let mut vb = Vec::new();
    let mut ib = Vec::new();
    let faces: [([f32; 3], [[f32; 3]; 4]); 6] = [
        // +Z
        (
            [0.0, 0.0, 1.0],
            [
                [-1.0, -1.0, 1.0],
                [1.0, -1.0, 1.0],
                [1.0, 1.0, 1.0],
                [-1.0, 1.0, 1.0],
            ],
        ),
        // -Z
        (
            [0.0, 0.0, -1.0],
            [
                [1.0, -1.0, -1.0],
                [-1.0, -1.0, -1.0],
                [-1.0, 1.0, -1.0],
                [1.0, 1.0, -1.0],
            ],
        ),
        // +X
        (
            [1.0, 0.0, 0.0],
            [
                [1.0, -1.0, 1.0],
                [1.0, -1.0, -1.0],
                [1.0, 1.0, -1.0],
                [1.0, 1.0, 1.0],
            ],
        ),
        // -X
        (
            [-1.0, 0.0, 0.0],
            [
                [-1.0, -1.0, -1.0],
                [-1.0, -1.0, 1.0],
                [-1.0, 1.0, 1.0],
                [-1.0, 1.0, -1.0],
            ],
        ),
        // +Y
        (
            [0.0, 1.0, 0.0],
            [
                [-1.0, 1.0, 1.0],
                [1.0, 1.0, 1.0],
                [1.0, 1.0, -1.0],
                [-1.0, 1.0, -1.0],
            ],
        ),
        // -Y
        (
            [0.0, -1.0, 0.0],
            [
                [-1.0, -1.0, -1.0],
                [1.0, -1.0, -1.0],
                [1.0, -1.0, 1.0],
                [-1.0, -1.0, 1.0],
            ],
        ),
    ];
    let uvs = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];

    for (face_idx, (normal, corners)) in faces.iter().enumerate() {
        let base = (face_idx * 4) as u16;
        for i in 0..4 {
            push_vertex(&mut vb, corners[i], *normal, uvs[i], [255, 255, 255, 255]);
        }
        for idx in [base, base + 1, base + 2, base, base + 2, base + 3] {
            ib.extend_from_slice(&idx.to_le_bytes());
        }
    }

    // 3. Vertex declaration chunk (0x40052)
    let mut decl_bytes = Vec::new();
    for elem in [
        decl_elem(0, 0, 2, 0, 0),   // position float3
        decl_elem(0, 12, 2, 3, 0),  // normal float3
        decl_elem(0, 24, 1, 5, 0),  // uv float2
        decl_elem(0, 32, 4, 10, 0), // color d3dcolor
        decl_end(),
    ] {
        decl_bytes.extend_from_slice(&elem);
    }

    // 4. Model descriptor layout
    // 0x00..0x4c: header
    // 0x4c..0x60: 1 buffer row (20 bytes)
    // 0x60..0x62: 1 node parent (i16 = -1)
    // 0x62..0xa2: 1 node local matrix (64 bytes, identity)
    // 0xa2..0xaa: 1 attachment (8 bytes: node 0 -> draw 0)
    // 0xaa..0xc6: 1 material (28 bytes)
    // 0xc6..0xe6: 2 material params (32 bytes)
    // 0xe6..0xf6: float4 diffuseColour (16 bytes)
    // 0xf6..0x146: 1 draw record (80 bytes)
    // 0x146..0x14a: material ptr table (4 bytes -> 0xaa)
    // 0x14a..0x166: 1 batch (28 bytes)
    let mut d = vec![0u8; 0x166];
    let shader_name_off = push_cstr(&mut d, "diffuse_rim.fx");
    let param_tex_name_off = push_cstr(&mut d, "diffuseTex");
    let param_tex_val_off = push_cstr(&mut d, "checkerboard.tga");
    let param_col_name_off = push_cstr(&mut d, "diffuseColour");
    let draw_name_off = push_cstr(&mut d, "CubeMesh");

    // Header
    write_u16(&mut d, 0x04, 1); // draw_count
    write_u16(&mut d, 0x06, 1); // node_count
    write_u16(&mut d, 0x08, 1); // attachment_count
    write_u16(&mut d, 0x1a, 1); // material_count
    write_u16(&mut d, 0x16, 1); // decl_count
    write_u16(&mut d, 0x18, 1); // buffer_count
    write_u32(&mut d, 0x20, 0x4c); // buffer table off
    write_u32(&mut d, 0x24, 0xf6); // draw_off
    write_u32(&mut d, 0x28, 0xa2); // attachment_off
    write_u32(&mut d, 0x34, 0x60); // node_parents_off
    write_u32(&mut d, 0x38, 0x62); // node_local_matrices_off
    write_u32(&mut d, 0x44, 0xaa); // material_off

    // Buffer row at 0x4c
    write_u32(&mut d, 0x4c, ib.len() as u32);
    write_u32(&mut d, 0x50, vb.len() as u32);
    write_u32(&mut d, 0x54, 36);

    // Node parent at 0x60
    write_i16(&mut d, 0x60, -1);

    // Node local matrix (identity) at 0x62
    for (idx, val) in [
        1.0_f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
    .into_iter()
    .enumerate()
    {
        write_f32(&mut d, 0x62 + idx * 4, val);
    }

    // Attachment at 0xa2
    write_u16(&mut d, 0xa2, 0);
    write_u16(&mut d, 0xa4, 0);

    // Material at 0xaa
    write_u32(&mut d, 0xaa, shader_name_off);
    write_u32(&mut d, 0xaa + 0x14, 2); // param_count
    write_u32(&mut d, 0xaa + 0x18, 0xc6); // param_off

    // Param 0 (diffuseTex) at 0xc6
    write_u32(&mut d, 0xc6, param_tex_name_off);
    write_u32(&mut d, 0xc6 + 0x08, param_tex_val_off);
    write_u16(&mut d, 0xc6 + 0x0c, 0);

    // Param 1 (diffuseColour) at 0xd6
    write_u32(&mut d, 0xd6, param_col_name_off);
    write_u32(&mut d, 0xd6 + 0x08, 0xe6);
    write_u16(&mut d, 0xd6 + 0x0c, 2);
    for i in 0..4 {
        write_f32(&mut d, 0xe6 + i * 4, 1.0);
    }

    // Draw record at 0xf6
    write_u32(&mut d, 0xf6 + 0x20, 0); // flags (rigid)
    write_u16(&mut d, 0xf6 + 0x26, 1); // batch_count
    write_u32(&mut d, 0xf6 + 0x3c, 0); // decl_index
    write_u32(&mut d, 0xf6 + 0x40, 0); // buffer_index
    write_u32(&mut d, 0xf6 + 0x44, 0x14a); // batches_off
    write_u32(&mut d, 0xf6 + 0x48, draw_name_off);
    write_u32(&mut d, 0xf6 + 0x4c, 0x146); // material_ptrs_off

    // Material ptr table at 0x146
    write_u32(&mut d, 0x146, 0xaa);

    // Batch at 0x14a
    write_u32(&mut d, 0x14a, 0); // material_slot
    write_u32(&mut d, 0x14a + 0x04, 4); // TriangleList
    write_u32(&mut d, 0x14a + 0x08, 12); // primitive_count
    write_u32(&mut d, 0x14a + 0x0c, 0); // start_index
    write_u32(&mut d, 0x14a + 0x10, 0); // min_vertex_index
    write_i32(&mut d, 0x14a + 0x14, 0); // base_vertex_index
    write_u32(&mut d, 0x14a + 0x18, 24); // num_vertices

    append_resource(
        &mut out,
        "RenderModelTemplate",
        "SyntheticCube",
        &[
            (0x101050, &d),
            (0x40052, &decl_bytes),
            (0x40054, &vb),
            (0x20055, &ib),
        ],
    );

    out
}

fn pixel_at(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * width + x) * 4) as usize;
    [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]
}

#[test]
fn offscreen_renders_textured_synthetic_cube() {
    let hunk = build_synthetic_cube_hunk();
    let scene = SceneData::from_hunk_bytes(&hunk, &[], Some("SyntheticCube"))
        .expect("load synthetic cube scene");

    assert_eq!(scene.model_name, "SyntheticCube");
    assert_eq!(scene.textures.len(), 1);
    assert_eq!(scene.batches.len(), 1);
    assert!(
        scene.missing_textures.is_empty(),
        "unexpected missing textures: {:?}",
        scene.missing_textures
    );

    let width = 128;
    let height = 128;
    let rgba = render_offscreen(&scene, width, height, 35.0, 20.0)
        .expect("offscreen render synthetic cube");
    assert_eq!(rgba.len(), (width * height * 4) as usize);

    let bg = pixel_at(&rgba, width, 0, 0);
    for (cx, cy) in [(width - 1, 0), (0, height - 1), (width - 1, height - 1)] {
        assert_eq!(
            pixel_at(&rgba, width, cx, cy),
            bg,
            "corner ({cx}, {cy}) should match clear color"
        );
    }

    let mut center_colors = std::collections::HashSet::new();
    for y in 40..88 {
        for x in 40..88 {
            let px = pixel_at(&rgba, width, x, y);
            if px != bg {
                center_colors.insert(px);
            }
        }
    }

    assert!(
        center_colors.len() > 4,
        "expected multiple shaded checkerboard colors in center, got {} distinct colors",
        center_colors.len()
    );
}

fn assert_vec3_approx(actual: Vec3, expected: Vec3, label: &str) {
    let diff = (actual - expected).length();
    assert!(
        diff < 1e-4,
        "{label}: expected {expected:?}, got {actual:?} (diff={diff})"
    );
}

#[test]
fn free_fly_left_handed_basis_and_wasd_movement() {
    let hunk = build_synthetic_cube_hunk();
    let scene = SceneData::from_hunk_bytes(&hunk, &[], Some("SyntheticCube"))
        .expect("load synthetic cube scene");

    for (yaw_deg, pitch_deg) in [(0.0, 0.0), (35.0, 15.0), (-60.0, -25.0)] {
        let cam = Camera::from_options(
            &scene,
            &CameraOptions {
                mode: CameraMode::FreeFly,
                yaw_deg,
                pitch_deg,
                eye: Some([1.0, 2.0, -5.0]),
                move_speed: Some(10.0),
            },
        );
        let view = cam.view_matrix();
        let right = cam.right();
        let forward = cam.forward();

        assert_vec3_approx(
            view.transform_vector3(right),
            Vec3::new(1.0, 0.0, 0.0),
            "view * right",
        );
        assert_vec3_approx(
            view.transform_vector3(forward),
            Vec3::new(0.0, 0.0, 1.0),
            "view * forward",
        );
    }

    let mut cam = Camera::from_options(
        &scene,
        &CameraOptions {
            mode: CameraMode::FreeFly,
            yaw_deg: 25.0,
            pitch_deg: -10.0,
            eye: Some([0.0, 1.0, -4.0]),
            move_speed: Some(10.0),
        },
    );
    let forward = cam.forward();
    let right = cam.right();

    let mut keys = HashSet::new();
    keys.insert(KeyCode::KeyW);
    assert!(cam.apply_free_fly_movement(&keys, 0.5));
    assert_vec3_approx(
        cam.eye(),
        Vec3::new(0.0, 1.0, -4.0) + forward * 5.0,
        "W forward movement",
    );

    keys.clear();
    keys.insert(KeyCode::KeyD);
    let after_w = cam.eye();
    assert!(cam.apply_free_fly_movement(&keys, 0.5));
    assert_vec3_approx(cam.eye(), after_w + right * 5.0, "D right movement");

    keys.clear();
    keys.insert(KeyCode::KeyE);
    let after_d = cam.eye();
    assert!(cam.apply_free_fly_movement(&keys, 0.5));
    assert_vec3_approx(cam.eye(), after_d + Vec3::Y * 5.0, "E up movement");

    keys.clear();
    keys.insert(KeyCode::KeyW);
    keys.insert(KeyCode::ShiftLeft);
    let after_e = cam.eye();
    assert!(cam.apply_free_fly_movement(&keys, 0.5));
    assert_vec3_approx(
        cam.eye(),
        after_e + forward * 15.0,
        "Shift+W boosted movement",
    );

    // Mode toggle Orbit <-> FreeFly should preserve view matrix cleanly.
    let mut orbit = Camera::from_options(&scene, &CameraOptions::default());
    let orbit_view = orbit.view_matrix();
    orbit.toggle_mode();
    assert_eq!(orbit.mode(), CameraMode::FreeFly);
    let fly_view = orbit.view_matrix();
    for col in 0..4 {
        assert_vec3_approx(
            fly_view.col(col).truncate(),
            orbit_view.col(col).truncate(),
            "Orbit -> FreeFly view continuity",
        );
    }
    orbit.toggle_mode();
    assert_eq!(orbit.mode(), CameraMode::Orbit);
    let back_view = orbit.view_matrix();
    for col in 0..4 {
        assert_vec3_approx(
            back_view.col(col).truncate(),
            orbit_view.col(col).truncate(),
            "FreeFly -> Orbit view continuity",
        );
    }
}

#[test]
fn offscreen_renders_synthetic_cube_in_free_fly_mode() {
    let hunk = build_synthetic_cube_hunk();
    let scene = SceneData::from_hunk_bytes(&hunk, &[], Some("SyntheticCube"))
        .expect("load synthetic cube scene");

    let width = 128;
    let height = 128;
    let rgba = render_offscreen_with_options(
        &scene,
        width,
        height,
        &CameraOptions {
            mode: CameraMode::FreeFly,
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            eye: Some([0.0, 0.0, -6.0]),
            move_speed: None,
        },
    )
    .expect("offscreen render free-fly");
    assert_eq!(rgba.len(), (width * height * 4) as usize);

    let bg = pixel_at(&rgba, width, 0, 0);
    let mut center_colors = HashSet::new();
    for y in 48..80 {
        for x in 48..80 {
            let px = pixel_at(&rgba, width, x, y);
            if px != bg {
                center_colors.insert(px);
            }
        }
    }
    assert!(
        center_colors.len() > 2,
        "expected shaded cube colors in center when looking along +Z, got {}",
        center_colors.len()
    );

    // Looking along -Z away from the cube should yield only the background clear color.
    let away = render_offscreen_with_options(
        &scene,
        width,
        height,
        &CameraOptions {
            mode: CameraMode::FreeFly,
            yaw_deg: 180.0,
            pitch_deg: 0.0,
            eye: Some([0.0, 0.0, -6.0]),
            move_speed: None,
        },
    )
    .expect("offscreen render free-fly looking away");
    assert_eq!(pixel_at(&away, width, width / 2, height / 2), bg);
}

#[test]
fn from_model_instances_transforms_mirrors_and_merges_batches() {
    let hunk_bytes = build_synthetic_cube_hunk();
    let mut textures = Vec::new();
    let mut texture_map = HashMap::new();
    collect_textures(&hunk_bytes, &mut textures, &mut texture_map).expect("collect textures");

    let hunk = HunkFile::parse(&hunk_bytes).expect("parse hunk");
    let model_res = hunk
        .resources()
        .map(|r| r.expect("resource"))
        .find(|r| r.class == b"RenderModelTemplate")
        .expect("model resource");
    let model = Model::parse(&model_res).expect("parse model");

    // Instance 0: translated to +X=4.0 and rotated 45 deg around Y (det = +1).
    let angle = std::f32::consts::FRAC_PI_4;
    let (s, c) = angle.sin_cos();
    let right_xform = [
        c, 0.0, -s, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        s, 0.0, c, 0.0, //
        4.0, 0.0, 0.0, 1.0, //
    ];

    // Instance 1: translated to -X=4.0 and mirrored across X (det = -1).
    let mirrored_xform = [
        -1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        -4.0, 0.0, 0.0, 1.0, //
    ];

    let mut missing = HashSet::new();
    let scene = SceneData::from_model_instances(
        "TwoCubes".to_owned(),
        &[
            ModelInstance {
                model: &model,
                world_transform: right_xform,
            },
            ModelInstance {
                model: &model,
                world_transform: mirrored_xform,
            },
        ],
        textures,
        &texture_map,
        &mut missing,
    )
    .expect("build multi-instance scene");

    assert!(missing.is_empty());
    // Both instances share the same texture and diffuse color -> merged into 1 batch.
    assert_eq!(scene.batches.len(), 1);
    let batch = &scene.batches[0];
    assert_eq!(batch.vertices.len(), 72);
    assert_eq!(batch.indices.len(), 72);
    // Non-mirrored instance keeps (0, 1, 2) winding; mirrored instance swaps (i0, i2, i1).
    assert_eq!(&batch.indices[0..3], &[0, 1, 2]);
    assert_eq!(&batch.indices[36..39], &[36, 38, 37]);
    assert!(scene.bounds_min[0] < -4.5);
    assert!(scene.bounds_max[0] > 4.5);

    let width = 256;
    let height = 128;
    let rgba = render_offscreen_with_options(
        &scene,
        width,
        height,
        &CameraOptions {
            mode: CameraMode::FreeFly,
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            eye: Some([0.0, 0.0, -14.0]),
            move_speed: None,
        },
    )
    .expect("offscreen render two instances");

    let png_path = std::env::temp_dir().join("b2f_viewer_multi_instance_test.png");
    write_png(&png_path, width, height, &rgba).expect("write test png");
    let png_bytes = std::fs::read(&png_path).expect("read test png");
    assert!(png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    let _ = std::fs::remove_file(&png_path);

    let bg = pixel_at(&rgba, width, 0, 0);
    // Gap at X=0 (screen center) should remain clear color.
    assert_eq!(pixel_at(&rgba, width, width / 2, height / 2), bg);

    // Mirrored instance sits at -X (left half of screen in LH view).
    let mut left_colors = HashSet::new();
    for y in 40..88 {
        for x in 36..84 {
            let px = pixel_at(&rgba, width, x, y);
            if px != bg {
                left_colors.insert(px);
            }
        }
    }
    assert!(
        left_colors.len() > 2,
        "expected mirrored cube on left half of screen, got {} colors",
        left_colors.len()
    );

    // Rotated + translated instance sits at +X (right half of screen in LH view).
    let mut right_colors = HashSet::new();
    for y in 40..88 {
        for x in 172..220 {
            let px = pixel_at(&rgba, width, x, y);
            if px != bg {
                right_colors.insert(px);
            }
        }
    }
    assert!(
        right_colors.len() > 2,
        "expected rotated cube on right half of screen, got {} colors",
        right_colors.len()
    );
}

fn build_synthetic_placement_payload(translations: &[[f32; 3]], model_ref: &str) -> Vec<u8> {
    let entity_count = translations.len();
    let header_size = 60usize;
    let entities_offset = header_size;
    let name_offsets_offset = entities_offset + entity_count * 12;
    let names_offset = name_offsets_offset + entity_count * 4;

    let mut names_buf = Vec::new();
    let mut name_offsets = Vec::with_capacity(entity_count);
    for i in 0..entity_count {
        name_offsets.push(names_buf.len() as u32);
        push_cstr(&mut names_buf, &format!("|_ENTITIES|Cube_{i}"));
    }

    let mut prop_strings = Vec::new();
    let model_key_off = push_cstr(&mut prop_strings, "Model");
    let model_val_off = push_cstr(&mut prop_strings, model_ref);

    // 2 properties per entity (transform + model StringPair)
    let prop_lists_offset = names_offset + names_buf.len();
    let prop_list_stride = 8 + 2 * 20;
    let matrices_raw = prop_lists_offset + entity_count * prop_list_stride;
    let matrices_offset = (matrices_raw + 15) & !15;
    let prop_strings_offset = matrices_offset + entity_count * 64;
    let total_len = prop_strings_offset + prop_strings.len();

    let mut payload = vec![0u8; total_len];
    write_u32(&mut payload, 0x00, entity_count as u32);
    write_u32(&mut payload, 0x04, entities_offset as u32);
    write_u32(&mut payload, 0x10, name_offsets_offset as u32);
    write_u32(&mut payload, 0x14, names_offset as u32);
    write_u32(&mut payload, 0x18, names_buf.len() as u32);
    write_u32(&mut payload, 0x1c, matrices_offset as u32);
    write_u32(&mut payload, 0x34, prop_strings_offset as u32);
    write_u32(&mut payload, 0x38, prop_strings.len() as u32);

    payload[names_offset..names_offset + names_buf.len()].copy_from_slice(&names_buf);
    payload[prop_strings_offset..prop_strings_offset + prop_strings.len()]
        .copy_from_slice(&prop_strings);

    for (i, &[tx, ty, tz]) in translations.iter().enumerate() {
        write_u32(&mut payload, name_offsets_offset + i * 4, name_offsets[i]);

        let prop_list_off = prop_lists_offset + i * prop_list_stride;
        let ent_off = entities_offset + i * 12;
        write_u32(&mut payload, ent_off, 1);
        write_u32(&mut payload, ent_off + 4, i as u32);
        write_u32(&mut payload, ent_off + 8, prop_list_off as u32);

        let items_off = prop_list_off + 8;
        write_u32(&mut payload, prop_list_off, 2);
        write_u32(&mut payload, prop_list_off + 4, items_off as u32);

        // Property 0: transform matrix index `i`
        write_i32(&mut payload, items_off, -2);
        write_u32(&mut payload, items_off + 4, 3);
        write_u32(&mut payload, items_off + 8, i as u32);

        // Property 1: StringPair ("Model", "models|SyntheticCube.scene")
        let p1 = items_off + 20;
        write_i32(&mut payload, p1, 10);
        write_u32(&mut payload, p1 + 4, 17);
        let packed = (model_val_off << 16) | model_key_off;
        write_u32(&mut payload, p1 + 8, packed);

        let mat_off = matrices_offset + i * 64;
        let matrix = [
            1.0, 0.0, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            tx, ty, tz, 1.0, //
        ];
        for (idx, &val) in matrix.iter().enumerate() {
            write_f32(&mut payload, mat_off + idx * 4, val);
        }
    }

    payload
}

#[test]
fn from_level_hunk_bytes_places_models_and_renders_offscreen() {
    let mut hunk = build_synthetic_cube_hunk();
    // Placement X=-4.0 conjugates to D3D9 X=+4.0; Placement X=+5.0 conjugates to D3D9 X=-5.0.
    let ep_payload = build_synthetic_placement_payload(
        &[[-4.0, 0.0, 0.0], [5.0, 0.0, 0.0]],
        "models|AliasedCube.scene",
    );
    append_resource(
        &mut hunk,
        "EntityPlacement",
        "test_region",
        &[(0x102009, &ep_payload)],
    );

    let aliases = vec![("SyntheticCube".to_owned(), "AliasedCube".to_owned())];
    let (scene, stats) =
        SceneData::from_level_hunk_bytes(&[&hunk], &aliases, "TestLevel".to_owned())
            .expect("assemble level scene");

    assert_eq!(stats.hunks_loaded, 1);
    assert_eq!(stats.static_region_models, 0);
    assert_eq!(stats.placed_instances, 2);
    assert_eq!(stats.unique_models_used, 1);
    assert!(stats.missing_models.is_empty());
    assert_eq!(scene.batches.len(), 1);
    assert_eq!(scene.batches[0].vertices.len(), 72);
    assert!(
        scene.bounds_min[0] < -5.5,
        "expected +5.0 RH placement to conjugate to -5.0 D3D9, got {:?}",
        scene.bounds_min
    );
    assert!(
        scene.bounds_max[0] < 5.5,
        "expected -4.0 RH placement to conjugate to +4.0 D3D9, got {:?}",
        scene.bounds_max
    );

    let width = 256;
    let height = 128;
    let rgba = render_offscreen_with_options(
        &scene,
        width,
        height,
        &CameraOptions {
            mode: CameraMode::FreeFly,
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            eye: Some([0.0, 0.0, -14.0]),
            move_speed: None,
        },
    )
    .expect("offscreen render level scene");

    let bg = pixel_at(&rgba, width, 0, 0);
    assert_eq!(pixel_at(&rgba, width, width / 2, height / 2), bg);

    let left_non_bg = (40..88)
        .flat_map(|y| (36..84).map(move |x| (x, y)))
        .filter(|&(x, y)| pixel_at(&rgba, width, x, y) != bg)
        .count();
    let right_non_bg = (40..88)
        .flat_map(|y| (172..220).map(move |x| (x, y)))
        .filter(|&(x, y)| pixel_at(&rgba, width, x, y) != bg)
        .count();

    assert!(
        left_non_bg > 50,
        "expected left placed instance pixels, got {left_non_bg}"
    );
    assert!(
        right_non_bg > 50,
        "expected right placed instance pixels, got {right_non_bg}"
    );
}

#[test]
fn offscreen_region_filtering_and_trigger_wireframes() {
    use back2frights_packfile::assets::{
        AreaTriggerVolume, LevelRegionSpec, RegionAction, RegionGraph, TriggerEvent,
        TriggerRegionLink,
    };
    use back2frights_viewer::{
        GpuVertex, SceneBatch,
        material::{DiagnosticMode, MaterialSettings},
        regions::RegionRenderOptions,
        renderer::render_offscreen_with_region_options,
    };

    let make_quad_batch = |x: f32, color: [f32; 4], region_index: Option<usize>| {
        let vertices = [(-1.2_f32, -1.2_f32), (1.2, -1.2), (1.2, 1.2), (-1.2, 1.2)]
            .map(|(dx, dy)| GpuVertex {
                position: [x + dx, dy, 0.0],
                normal: [0.0, 0.0, -1.0],
                uv: [0.5, 0.5],
                color,
            })
            .to_vec();
        SceneBatch {
            draw_name: format!("region_{region_index:?}"),
            vertices,
            indices: vec![0, 1, 2, 0, 2, 3],
            diffuse_color: [1.0; 4],
            texture_index: None,
            texture_stem: None,
            region_index,
        }
    };

    // Trigger around (0, 0, -10) with half-extents (2, 2, 2) loads region 1.
    let trig_xform = [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, -10.0, 1.0, //
    ];
    let inv_trig_xform = [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 10.0, 1.0, //
    ];
    let graph = RegionGraph {
        first_region: Some(0),
        startup_regions: Vec::new(),
        regions: vec![
            LevelRegionSpec {
                entity_index: 0,
                filename: "Reg0".to_owned(),
                placement_set_filename: None,
                create_physics: true,
                can_start_in: true,
                first_load_region: false,
            },
            LevelRegionSpec {
                entity_index: 1,
                filename: "Reg1".to_owned(),
                placement_set_filename: None,
                create_physics: true,
                can_start_in: false,
                first_load_region: false,
            },
        ],
        triggers: vec![AreaTriggerVolume {
            entity_index: 2,
            active: true,
            loop_count: 0,
            loop_count_type: 0,
            transform_d3d9: trig_xform,
            inv_transform_d3d9: inv_trig_xform,
            half_extents: [2.0, 2.0, 2.0],
            links: vec![TriggerRegionLink {
                event: TriggerEvent::Enter,
                region_index: 1,
                action: RegionAction::Load,
            }],
        }],
    };
    let scene = SceneData {
        model_name: "RegionRenderFixture".to_owned(),
        batches: vec![
            make_quad_batch(-5.0, [1.0, 0.0, 0.0, 1.0], Some(0)),
            make_quad_batch(5.0, [0.0, 1.0, 0.0, 1.0], Some(1)),
            make_quad_batch(0.0, [0.0, 0.0, 1.0, 1.0], None),
        ],
        textures: Vec::new(),
        bounds_min: [-6.5, -1.5, -12.0],
        bounds_max: [6.5, 1.5, 1.0],
        center: [0.0, 0.0, -5.0],
        radius: 8.0,
        missing_textures: Vec::new(),
        region_graph: Some(graph),
        region_names: vec!["Reg0".to_owned(), "Reg1".to_owned()],
        scene_lighting: None,
        collision_world: None,
    };

    let width = 256;
    let height = 128;
    let cam_outside = Camera::from_options(
        &scene,
        &CameraOptions {
            mode: CameraMode::FreeFly,
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            eye: Some([0.0, 0.0, -14.0]),
            move_speed: None,
        },
    );
    let (rgba_outside, _) = render_offscreen_with_region_options(
        &scene,
        width,
        height,
        &cam_outside,
        &MaterialSettings::default(),
        DiagnosticMode::Unlit,
        0.0,
        &RegionRenderOptions {
            trigger_regions: true,
            explicit_regions: Vec::new(),
            show_triggers: false,
        },
    )
    .expect("render outside trigger");
    let bg = pixel_at(&rgba_outside, width, 0, 0);
    let right_non_bg = |rgba: &[u8]| {
        (0..height)
            .flat_map(|y| (160..width).map(move |x| (x, y)))
            .filter(|&(x, y)| pixel_at(rgba, width, x, y) != bg)
            .count()
    };
    let left_non_bg = |rgba: &[u8]| {
        (0..height)
            .flat_map(|y| (0..96).map(move |x| (x, y)))
            .filter(|&(x, y)| pixel_at(rgba, width, x, y) != bg)
            .count()
    };

    // Left quad (Reg0) and center quad (root None) visible; right quad (Reg1) hidden.
    assert!(left_non_bg(&rgba_outside) > 50);
    assert_ne!(pixel_at(&rgba_outside, width, width / 2, height / 2), bg);
    assert_eq!(right_non_bg(&rgba_outside), 0);

    // Move camera inside trigger at z=-10: Reg1 becomes visible.
    let cam_inside = Camera::from_options(
        &scene,
        &CameraOptions {
            mode: CameraMode::FreeFly,
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            eye: Some([0.0, 0.0, -10.0]),
            move_speed: None,
        },
    );
    let (rgba_inside, _) = render_offscreen_with_region_options(
        &scene,
        width,
        height,
        &cam_inside,
        &MaterialSettings::default(),
        DiagnosticMode::Unlit,
        0.0,
        &RegionRenderOptions {
            trigger_regions: true,
            explicit_regions: Vec::new(),
            show_triggers: false,
        },
    )
    .expect("render inside trigger");
    assert!(right_non_bg(&rgba_inside) > 50);

    // Render outside trigger WITH --show-triggers: green wireframe lines appear over background.
    let (rgba_wire, _) = render_offscreen_with_region_options(
        &scene,
        width,
        height,
        &cam_outside,
        &MaterialSettings::default(),
        DiagnosticMode::Unlit,
        0.0,
        &RegionRenderOptions {
            trigger_regions: true,
            explicit_regions: Vec::new(),
            show_triggers: true,
        },
    )
    .expect("render with trigger wireframes");
    assert_ne!(
        rgba_outside, rgba_wire,
        "expected trigger wireframe overlay to draw visible lines"
    );
}
