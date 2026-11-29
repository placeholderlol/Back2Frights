use back2frights_viewer::{SceneData, render_offscreen};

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
