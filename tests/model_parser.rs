use back2frights_packfile::assets::{
    GraphicsError, HunkFile, MaterialParamValue, Model, PrimitiveType,
};

fn chunk(out: &mut Vec<u8>, tag: u32, payload: &[u8]) {
    out.extend((payload.len() as u32).to_le_bytes());
    out.extend(tag.to_le_bytes());
    out.extend(payload);
}

fn model_hunk(name: &str, children: &[(u32, &[u8])]) -> Vec<u8> {
    let mut bytes = Vec::new();
    chunk(&mut bytes, 0x40070, &[0; 0x250]);
    let mut descriptor = vec![0; 4];
    descriptor.extend((children.len() as u16).to_le_bytes());
    let class = "RenderModelTemplate";
    for string in [class, name] {
        descriptor.extend(((string.len() + 1) as u16).to_le_bytes());
    }
    for string in [class, name] {
        descriptor.extend(string.as_bytes());
        descriptor.push(0);
    }
    chunk(&mut bytes, 0x40071, &descriptor);
    for (tag, payload) in children {
        chunk(&mut bytes, *tag, payload);
    }
    chunk(&mut bytes, 0x40072, &[]);
    bytes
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

fn write_mat4(buf: &mut [u8], off: usize, mat: &[f32; 16]) {
    for (i, &v) in mat.iter().enumerate() {
        write_f32(buf, off + i * 4, v);
    }
}

fn push_cstr(buf: &mut Vec<u8>, s: &str) -> u32 {
    let off = buf.len() as u32;
    buf.extend_from_slice(s.as_bytes());
    buf.push(0);
    off
}

fn decl_elem(stream: u16, offset: u16, storage_type: u8, usage: u8, usage_index: u8) -> [u8; 8] {
    let mut out = [0_u8; 8];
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

fn translation(x: f32, y: f32, z: f32) -> [f32; 16] {
    [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        x, y, z, 1.0,
    ]
}

fn rot_z_90() -> [f32; 16] {
    [
        0.0, 1.0, 0.0, 0.0, //
        -1.0, 0.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ]
}

struct SyntheticBuilder {
    d: Vec<u8>,
}

impl SyntheticBuilder {
    fn new_rigid_and_skinned() -> (Vec<u8>, Self) {
        // Layout:
        // 0x00..0x4c: header
        // 0x4c..0x74: 2 buffer rows (2 * 20 = 40 bytes)
        // 0x74..0x7a: 3 node_parents (i16 * 3 = 6 bytes; node 0 -> parent 2, node 1 -> 0, node 2 -> -1)
        // 0x7a..0x13a: 3 node_local_matrices (3 * 64 = 192 bytes)
        // 0x13a..0x142: 1 attachment (node 1 -> draw 0)
        // 0x142..0x17a: 2 materials (2 * 28 = 56 bytes)
        // 0x17a..0x1ba: 4 material params (4 * 16 = 64 bytes)
        // 0x1ba..0x1da: float4 colors (2 * 16 = 32 bytes)
        // 0x1da..0x27a: 2 draw records (2 * 80 = 160 bytes)
        // 0x27a..0x286: material ptr tables (draw 0: 1 ptr; draw 1: 2 ptrs = 12 bytes)
        // 0x286..0x2a2: rigid batch (28 bytes)
        // 0x2a2..0x2ba: skin header (24 bytes)
        // 0x2ba..0x2c0: palettes (batch 0: [len=2, 0, 1], batch 1: [len=2, 1, 2])
        // 0x2c0..0x2c6: bone_to_node (3 * u16 = 6 bytes: [2, 0, 1])
        // 0x2c6..0x386: inverse_bind (3 * 64 = 192 bytes)
        // 0x386..0x3be: 2 skin batches (2 * 28 = 56 bytes)
        // 0x3be..: strings
        let mut d = vec![0_u8; 0x3be];

        let shader0 = push_cstr(&mut d, "character.fx");
        let tech0 = push_cstr(&mut d, "Opaque");
        let shader1 = push_cstr(&mut d, "props.fx");
        let p_diff = push_cstr(&mut d, "diffuseTex");
        let p_spec = push_cstr(&mut d, "specTex");
        let p_col = push_cstr(&mut d, "diffuseColour");
        let p_mode = push_cstr(&mut d, "blendMode");
        let tex_diff = push_cstr(&mut d, "scooby_coat.tga");
        let tex_spec = push_cstr(&mut d, "shiny.dds");
        let draw0_name = push_cstr(&mut d, "HeadProp");
        let draw1_name = push_cstr(&mut d, "BodySkin");

        // Header
        write_u16(&mut d, 0x04, 2); // draw_count
        write_u16(&mut d, 0x06, 3); // node_count
        write_u16(&mut d, 0x08, 1); // attachment_count
        write_u16(&mut d, 0x16, 2); // decl_count
        write_u16(&mut d, 0x18, 2); // buf_count
        write_u16(&mut d, 0x1a, 2); // material_count
        write_u32(&mut d, 0x20, 0x4c); // buf_off
        write_u32(&mut d, 0x24, 0x1da); // draw_off
        write_u32(&mut d, 0x28, 0x13a); // attachment_off
        write_u32(&mut d, 0x34, 0x74); // node_parents_off
        write_u32(&mut d, 0x38, 0x7a); // node_local_matrices_off
        write_u32(&mut d, 0x44, 0x142); // material_off

        // Buffer descriptors (2 pairs)
        // Pair 0 (rigid): 3 vertices * 36 bytes = 108 bytes, 3 indices * 2 = 6 bytes
        write_u32(&mut d, 0x4c, 6);
        write_u32(&mut d, 0x50, 108);
        write_u32(&mut d, 0x54, 36);
        // Pair 1 (skinned): 6 vertices * 32 bytes = 192 bytes, 6 indices * 2 = 12 bytes
        write_u32(&mut d, 0x60, 12);
        write_u32(&mut d, 0x64, 192);
        write_u32(&mut d, 0x68, 32);

        // Node parents (non-topological order: node 0 -> 2, node 1 -> 0, node 2 -> -1)
        write_i16(&mut d, 0x74, 2);
        write_i16(&mut d, 0x76, 0);
        write_i16(&mut d, 0x78, -1);

        // Node local matrices:
        // node 2 (root): translate(10, 0, 0)
        // node 0 (child of 2): rot_z_90()
        // node 1 (child of 0): translate(0, 2, 0) -> in world: local(0,2,0) * rot_z_90 = (-2, 0, 0), then + (10,0,0) = (8, 0, 0)
        write_mat4(&mut d, 0x7a, &rot_z_90());
        write_mat4(&mut d, 0x7a + 64, &translation(0.0, 2.0, 0.0));
        write_mat4(&mut d, 0x7a + 128, &translation(10.0, 0.0, 0.0));

        // Attachment: node 1 -> draw 0
        write_u16(&mut d, 0x13a, 1);
        write_u16(&mut d, 0x13c, 0);

        // Materials
        // Material 0: shader0, tech0, 3 params at 0x17a
        write_u32(&mut d, 0x142, shader0);
        write_u32(&mut d, 0x146, tech0);
        write_u32(&mut d, 0x142 + 0x14, 3);
        write_u32(&mut d, 0x142 + 0x18, 0x17a);
        // Material 1: shader1, None tech, 1 param at 0x1aa
        write_u32(&mut d, 0x15e, shader1);
        write_u32(&mut d, 0x162, 0);
        write_u32(&mut d, 0x15e + 0x14, 1);
        write_u32(&mut d, 0x15e + 0x18, 0x1aa);

        // Params at 0x17a..0x1ba
        // Param 0: diffuseTex (kind 0, reg 0) -> tex_diff
        write_u32(&mut d, 0x17a, p_diff);
        write_u32(&mut d, 0x17a + 8, tex_diff);
        write_u16(&mut d, 0x17a + 12, 0);
        write_u16(&mut d, 0x17a + 14, 0);
        // Param 1: diffuseColour (kind 2, reg 3) -> 0x1ba
        write_u32(&mut d, 0x18a, p_col);
        write_u32(&mut d, 0x18a + 8, 0x1ba);
        write_u16(&mut d, 0x18a + 12, 2);
        write_u16(&mut d, 0x18a + 14, 3);
        // Param 2: blendMode (kind 3, reg 1) -> Raw(7)
        write_u32(&mut d, 0x19a, p_mode);
        write_u32(&mut d, 0x19a + 8, 7);
        write_u16(&mut d, 0x19a + 12, 3);
        write_u16(&mut d, 0x19a + 14, 1);
        // Param 3 (mat 1): specTex (kind 0, reg 0) -> tex_spec (no extensionless fallback test, has .dds)
        write_u32(&mut d, 0x1aa, p_spec);
        write_u32(&mut d, 0x1aa + 8, tex_spec);
        write_u16(&mut d, 0x1aa + 12, 0);
        write_u16(&mut d, 0x1aa + 14, 0);

        // Float4 at 0x1ba
        write_f32(&mut d, 0x1ba, 0.25);
        write_f32(&mut d, 0x1be, 0.5);
        write_f32(&mut d, 0x1c2, 0.75);
        write_f32(&mut d, 0x1c6, 1.0);

        // Draw 0 (rigid): flags=0, batch_count=1, decl=0, buf=0, data=0x286, name=draw0_name, mat_ptrs=0x27a
        write_u32(&mut d, 0x1da + 0x20, 0);
        write_u16(&mut d, 0x1da + 0x22, 2);
        write_u16(&mut d, 0x1da + 0x24, 5);
        write_u16(&mut d, 0x1da + 0x26, 1);
        write_u32(&mut d, 0x1da + 0x3c, 0);
        write_u32(&mut d, 0x1da + 0x40, 0);
        write_u32(&mut d, 0x1da + 0x44, 0x286);
        write_u32(&mut d, 0x1da + 0x48, draw0_name);
        write_u32(&mut d, 0x1da + 0x4c, 0x27a);

        // Draw 1 (skinned): flags=1, batch_count=2, decl=1, buf=1, data=0x2a2, name=draw1_name, mat_ptrs=0x27e
        write_u32(&mut d, 0x22a + 0x20, 1);
        write_u16(&mut d, 0x22a + 0x26, 2);
        write_u32(&mut d, 0x22a + 0x3c, 1);
        write_u32(&mut d, 0x22a + 0x40, 1);
        write_u32(&mut d, 0x22a + 0x44, 0x2a2);
        write_u32(&mut d, 0x22a + 0x48, draw1_name);
        write_u32(&mut d, 0x22a + 0x4c, 0x27e);

        // Material ptr tables
        write_u32(&mut d, 0x27a, 0x15e); // draw 0 slot 0 -> mat 1
        write_u32(&mut d, 0x27e, 0x142); // draw 1 slot 0 -> mat 0
        write_u32(&mut d, 0x282, 0x15e); // draw 1 slot 1 -> mat 1

        // Rigid batch at 0x286
        write_u32(&mut d, 0x286, 0); // slot 0 -> mat 1
        write_u32(&mut d, 0x286 + 4, 4); // TriangleList
        write_u32(&mut d, 0x286 + 8, 1); // 1 tri
        write_u32(&mut d, 0x286 + 12, 0); // start_index
        write_u32(&mut d, 0x286 + 16, 0); // min_v
        write_i32(&mut d, 0x286 + 20, 0); // base_v
        write_u32(&mut d, 0x286 + 24, 3); // num_v

        // Skin header at 0x2a2
        write_u16(&mut d, 0x2a2, 3); // bone_count
        write_u16(&mut d, 0x2a2 + 2, 2); // max_weights
        write_u32(&mut d, 0x2a2 + 4, 0x2ba); // palette_off
        write_u32(&mut d, 0x2a2 + 8, 0x2c0); // bone_to_node_off
        write_u32(&mut d, 0x2a2 + 16, 0x2c6); // inverse_bind_off
        write_u32(&mut d, 0x2a2 + 20, 0x386); // batches_off

        // Palettes: batch 0 = [0, 1], batch 1 = [1, 2]
        d[0x2ba] = 2;
        d[0x2bb] = 0;
        d[0x2bc] = 1;
        d[0x2bd] = 2;
        d[0x2be] = 1;
        d[0x2bf] = 2;

        // bone_to_node: bone 0 -> node 2, bone 1 -> node 0, bone 2 -> node 1
        write_u16(&mut d, 0x2c0, 2);
        write_u16(&mut d, 0x2c2, 0);
        write_u16(&mut d, 0x2c4, 1);

        // Inverse bind matrices matching exact world matrices of nodes 2, 0, 1:
        // world[2] = T(10,0,0) => inv_bind[0] = T(-10,0,0)
        // world[0] = rot_z_90 * T(10,0,0) => inv_bind[1] = T(-10,0,0) * rot_z_-90
        // world[1] = T(0,2,0) * rot_z_90 * T(10,0,0) => inv_bind[2] = T(-10,0,0) * rot_z_-90 * T(0,-2,0)
        let inv0 = translation(-10.0, 0.0, 0.0);
        let inv1 = [
            0.0, -1.0, 0.0, 0.0, //
            1.0, 0.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.0, 10.0, 0.0, 1.0,
        ];
        let inv2 = [
            0.0, -1.0, 0.0, 0.0, //
            1.0, 0.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.0, 8.0, 0.0, 1.0,
        ];
        write_mat4(&mut d, 0x2c6, &inv0);
        write_mat4(&mut d, 0x2c6 + 64, &inv1);
        write_mat4(&mut d, 0x2c6 + 128, &inv2);

        // Skin batch 0 (slot 0, 1 tri, start_index 0, base_v 0)
        write_u32(&mut d, 0x386, 0);
        write_u32(&mut d, 0x386 + 4, 4);
        write_u32(&mut d, 0x386 + 8, 1);
        write_u32(&mut d, 0x386 + 12, 0);
        write_u32(&mut d, 0x386 + 16, 0);
        write_i32(&mut d, 0x386 + 20, 0);
        write_u32(&mut d, 0x386 + 24, 3);

        // Skin batch 1 (slot 1, 1 tri, start_index 3, base_v 3)
        write_u32(&mut d, 0x3a2, 1);
        write_u32(&mut d, 0x3a2 + 4, 4);
        write_u32(&mut d, 0x3a2 + 8, 1);
        write_u32(&mut d, 0x3a2 + 12, 3);
        write_u32(&mut d, 0x3a2 + 16, 0);
        write_i32(&mut d, 0x3a2 + 20, 3);
        write_u32(&mut d, 0x3a2 + 24, 3);

        let hunk = Self::build_hunk(&d);
        (hunk, Self { d })
    }

    fn build_hunk(d: &[u8]) -> Vec<u8> {
        // Decl 0 (rigid, 36 bytes): pos@0, normal@12, uv@24, color@32
        // Decl 1 (skinned, 32 bytes): pos@0, blendweight(FLOAT1)@12, blendindices(UBYTE4)@16, normal@20
        let mut decls = Vec::new();
        for el in [
            decl_elem(0, 0, 2, 0, 0),
            decl_elem(0, 12, 2, 3, 0),
            decl_elem(0, 24, 1, 5, 0),
            decl_elem(0, 32, 4, 10, 0),
            decl_end(),
            decl_elem(0, 0, 2, 0, 0),
            decl_elem(0, 12, 0, 1, 0),
            decl_elem(0, 16, 5, 2, 0),
            decl_elem(0, 20, 2, 3, 0),
            decl_end(),
        ] {
            decls.extend_from_slice(&el);
        }

        // Rigid VB: 3 vertices * 36 bytes = 108 bytes
        let mut vb0 = vec![0_u8; 108];
        let verts0 = [
            (
                [1.0_f32, 0.0, 0.0],
                [1.0_f32, 0.0, 0.0],
                [0.1_f32, 0.2],
                [10_u8, 20, 30, 255],
            ),
            (
                [0.0, 1.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.3, 0.4],
                [0, 255, 0, 128],
            ),
            (
                [0.0, 0.0, 1.0],
                [0.0, 0.0, 1.0],
                [0.5, 0.6],
                [255, 0, 0, 255],
            ),
        ];
        for (i, (p, n, uv, bgra)) in verts0.iter().enumerate() {
            let base = i * 36;
            for j in 0..3 {
                write_f32(&mut vb0, base + j * 4, p[j]);
                write_f32(&mut vb0, base + 12 + j * 4, n[j]);
            }
            write_f32(&mut vb0, base + 24, uv[0]);
            write_f32(&mut vb0, base + 28, uv[1]);
            vb0[base + 32..base + 36].copy_from_slice(bgra);
        }
        let ib0: Vec<u8> = [0_u16, 1, 2]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();

        // Skinned VB: 6 vertices * 32 bytes = 192 bytes (verts 0..2 batch 0, verts 3..5 batch 1)
        let mut vb1 = vec![0_u8; 192];
        for i in 0..6 {
            let base = i * 32;
            write_f32(&mut vb1, base, i as f32);
            write_f32(&mut vb1, base + 4, 1.0);
            write_f32(&mut vb1, base + 8, 2.0);
            write_f32(&mut vb1, base + 12, 0.4); // blendweight w0=0.4, w1=0.6
            vb1[base + 16] = 0; // palette-local index 0
            vb1[base + 17] = 1; // palette-local index 1
            write_f32(&mut vb1, base + 20, 0.0);
            write_f32(&mut vb1, base + 24, 1.0);
            write_f32(&mut vb1, base + 28, 0.0);
        }
        // indices: batch 0 uses 0,1,2 with basev=0; batch 1 uses 0,1,2 with basev=3 -> verts 3,4,5
        let ib1: Vec<u8> = [0_u16, 1, 2, 0, 1, 2]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();

        model_hunk(
            "SyntheticModel",
            &[
                (0x101050, d),
                (0x40052, &decls),
                (0x40054, &vb0),
                (0x20055, &ib0),
                (0x40054, &vb1),
                (0x20055, &ib1),
            ],
        )
    }
}

fn parse_model(bytes: &[u8]) -> Result<Model<'_>, GraphicsError> {
    let resource = HunkFile::parse(bytes)
        .unwrap()
        .resources()
        .next()
        .unwrap()
        .unwrap();
    Model::parse(&resource)
}

fn assert_vec3_close(a: [f32; 3], b: [f32; 3]) {
    for i in 0..3 {
        assert!(
            (a[i] - b[i]).abs() < 1e-5,
            "mismatch at index {i}: {a:?} vs {b:?}"
        );
    }
}

fn assert_mat4_close(a: &[f32; 16], b: &[f32; 16]) {
    for i in 0..16 {
        assert!(
            (a[i] - b[i]).abs() < 1e-5,
            "matrix mismatch at {i}: {a:?} vs {b:?}"
        );
    }
}

#[test]
fn parses_rigid_and_skinned_model_materials_and_bind_pose() {
    let (bytes, _) = SyntheticBuilder::new_rigid_and_skinned();
    let model = parse_model(&bytes).unwrap();

    // Materials
    assert_eq!(model.materials().len(), 2);
    let m0 = &model.materials()[0];
    assert_eq!(m0.shader_name, "character.fx");
    assert_eq!(m0.technique_name, Some("Opaque"));
    assert_eq!(m0.diffuse_texture_stem(), Some("scooby_coat"));
    assert_eq!(m0.diffuse_color(), [0.25, 0.5, 0.75, 1.0]);
    assert_eq!(m0.params[2].value, MaterialParamValue::Raw(7));

    let m1 = &model.materials()[1];
    assert_eq!(m1.shader_name, "props.fx");
    assert_eq!(m1.technique_name, None);
    assert_eq!(m1.diffuse_texture_stem(), Some("shiny"));
    assert_eq!(m1.diffuse_color(), [1.0, 1.0, 1.0, 1.0]);

    // Skeleton bind pose world matrices (non-topological parent order)
    let world = model.bind_pose_world_matrices();
    assert_mat4_close(
        &world[2],
        &[
            1.0, 0.0, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            10.0, 0.0, 0.0, 1.0,
        ],
    );
    assert_mat4_close(
        &world[0],
        &[
            0.0, 1.0, 0.0, 0.0, //
            -1.0, 0.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            10.0, 0.0, 0.0, 1.0,
        ],
    );
    assert_mat4_close(
        &world[1],
        &[
            0.0, 1.0, 0.0, 0.0, //
            -1.0, 0.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            8.0, 0.0, 0.0, 1.0,
        ],
    );

    // Draws & attachments
    assert_eq!(model.draws().len(), 2);
    assert_eq!(model.draw_node_index(0), Some(1));
    assert_eq!(model.draw_node_index(1), None);

    let d0 = &model.draws()[0];
    assert!(!d0.is_skinned());
    assert_eq!(d0.cull_selector(), 2);
    assert_eq!(d0.render_queue, 5);
    assert_eq!(d0.name, "HeadProp");
    assert_eq!(d0.batches.len(), 1);
    assert_eq!(d0.batches[0].material_index, 1);
    assert_eq!(d0.batches[0].primitive_type, PrimitiveType::TriangleList);

    let d1 = &model.draws()[1];
    assert!(d1.is_skinned());
    assert_eq!(d1.cull_selector(), 0);
    assert_eq!(d1.render_queue, 0);
    assert_eq!(d1.name, "BodySkin");
    let skin = d1.skin.as_ref().unwrap();
    assert_eq!(skin.bone_count, 3);
    assert_eq!(skin.max_weights, 2);
    assert_eq!(skin.batch_palettes, vec![vec![0, 1], vec![1, 2]]);
    assert_eq!(skin.bone_to_node, vec![2, 0, 1]);
    assert_eq!(d1.batches[0].material_index, 0);
    assert_eq!(d1.batches[1].material_index, 1);

    // Rigid vertex decoding: transformed by world[1] (rot_z_90 + translate(8, 0, 0))
    let rigid_verts = model.decode_draw_vertices(0).unwrap();
    assert_eq!(rigid_verts.len(), 3);
    assert_vec3_close(rigid_verts[0].position, [8.0, 1.0, 0.0]);
    assert_vec3_close(rigid_verts[0].normal, [0.0, 1.0, 0.0]);
    assert_eq!(rigid_verts[0].uv, [0.1, 0.2]);
    // BGRA [10, 20, 30, 255] -> RGBA [30/255, 20/255, 10/255, 1.0]
    assert_eq!(
        rigid_verts[0].color,
        [30.0 / 255.0, 20.0 / 255.0, 10.0 / 255.0, 1.0]
    );
    assert_vec3_close(rigid_verts[1].position, [7.0, 0.0, 0.0]);
    assert_vec3_close(rigid_verts[1].normal, [-1.0, 0.0, 0.0]);
    assert_vec3_close(rigid_verts[2].position, [8.0, 0.0, 1.0]);
    assert_vec3_close(rigid_verts[2].normal, [0.0, 0.0, 1.0]);

    // Skinned vertex decoding: bind-pose inv_bind * world == I, defaults for absent uv/color
    let b0_verts = model.decode_batch_vertices(1, 0).unwrap();
    assert_eq!(b0_verts.len(), 3);
    assert_vec3_close(b0_verts[0].position, [0.0, 1.0, 2.0]);
    assert_vec3_close(b0_verts[2].position, [2.0, 1.0, 2.0]);
    assert_eq!(b0_verts[0].uv, [0.0, 0.0]);
    assert_eq!(b0_verts[0].color, [1.0; 4]);

    let b1_verts = model.decode_batch_vertices(1, 1).unwrap();
    assert_eq!(b1_verts.len(), 3);
    assert_vec3_close(b1_verts[0].position, [3.0, 1.0, 2.0]);
    assert_vec3_close(b1_verts[2].position, [5.0, 1.0, 2.0]);
    assert_eq!(model.decode_draw_vertices(1).unwrap().len(), 6);
}

#[test]
fn rejects_malformed_model_descriptors_and_indices() {
    // Truncated descriptor < 0x4c
    let short_hunk = model_hunk("Short", &[(0x101050, &[0; 0x38]), (0x40052, &[])]);
    assert_eq!(
        parse_model(&short_hunk).unwrap_err(),
        GraphicsError::MeshDescriptor
    );

    // Cyclic skeleton parents
    let (_, mut b) = SyntheticBuilder::new_rigid_and_skinned();
    write_i16(&mut b.d, 0x78, 1); // node 2 -> node 1 -> node 0 -> node 2
    assert_eq!(
        parse_model(&SyntheticBuilder::build_hunk(&b.d)).unwrap_err(),
        GraphicsError::MeshDescriptor
    );

    // Out-of-range node parent
    let (_, mut b) = SyntheticBuilder::new_rigid_and_skinned();
    write_i16(&mut b.d, 0x74, 3);
    assert_eq!(
        parse_model(&SyntheticBuilder::build_hunk(&b.d)).unwrap_err(),
        GraphicsError::MeshDescriptor
    );

    // Out-of-range attachment
    let (_, mut b) = SyntheticBuilder::new_rigid_and_skinned();
    write_u16(&mut b.d, 0x13c, 9);
    assert_eq!(
        parse_model(&SyntheticBuilder::build_hunk(&b.d)).unwrap_err(),
        GraphicsError::MeshDescriptor
    );

    // Misaligned material pointer
    let (_, mut b) = SyntheticBuilder::new_rigid_and_skinned();
    write_u32(&mut b.d, 0x27a, 0x143);
    assert_eq!(
        parse_model(&SyntheticBuilder::build_hunk(&b.d)).unwrap_err(),
        GraphicsError::MeshDescriptor
    );

    // Non-TriangleList primitive type
    let (_, mut b) = SyntheticBuilder::new_rigid_and_skinned();
    write_u32(&mut b.d, 0x286 + 4, 5);
    assert_eq!(
        parse_model(&SyntheticBuilder::build_hunk(&b.d)).unwrap_err(),
        GraphicsError::MeshDescriptor
    );

    // Batch index range past buffer index count
    let (_, mut b) = SyntheticBuilder::new_rigid_and_skinned();
    write_u32(&mut b.d, 0x286 + 8, 2);
    assert_eq!(
        parse_model(&SyntheticBuilder::build_hunk(&b.d)).unwrap_err(),
        GraphicsError::MeshData(0)
    );

    // Skin palette bone index >= bone_count
    let (_, mut b) = SyntheticBuilder::new_rigid_and_skinned();
    b.d[0x2bb] = 3;
    assert_eq!(
        parse_model(&SyntheticBuilder::build_hunk(&b.d)).unwrap_err(),
        GraphicsError::MeshDescriptor
    );

    // Float4 material param with offset 0
    let (_, mut b) = SyntheticBuilder::new_rigid_and_skinned();
    write_u32(&mut b.d, 0x18a + 8, 0);
    assert_eq!(
        parse_model(&SyntheticBuilder::build_hunk(&b.d)).unwrap_err(),
        GraphicsError::MeshDescriptor
    );
}

#[test]
fn rejects_out_of_range_palette_index_during_vertex_decode() {
    let (_, mut b) = SyntheticBuilder::new_rigid_and_skinned();
    // Shrink batch 0 palette to [0] (len 1) while vertices reference palette index 1
    b.d[0x2ba] = 1;
    b.d[0x2bb] = 0;
    let bytes = SyntheticBuilder::build_hunk(&b.d);
    let model = parse_model(&bytes).unwrap();
    assert_eq!(
        model.decode_batch_vertices(1, 0).unwrap_err(),
        GraphicsError::MeshData(1)
    );
}

#[test]
fn parses_scalar_float_material_params_and_dynamic_lighting_flag() {
    let (_, mut b) = SyntheticBuilder::new_rigid_and_skinned();
    // Append extra parameter table for Material 0 with kind == 1 (non-null and null) and kind == 0
    let p_spec_pow = push_cstr(&mut b.d, "specularPower");
    let p_time = push_cstr(&mut b.d, "fTime:TIME");
    let p_gloss = push_cstr(&mut b.d, "glossTex");
    let p_scroll = push_cstr(&mut b.d, "scrollUV");
    let tex_gloss = push_cstr(&mut b.d, "coat_gloss.tga");
    let float_off = b.d.len() as u32;
    b.d.extend_from_slice(&3.5_f32.to_le_bytes());
    let vec4_off = b.d.len() as u32;
    for v in [0.25_f32, -0.5, 0.0, 0.0] {
        b.d.extend_from_slice(&v.to_le_bytes());
    }

    let param_off = b.d.len() as u32;
    b.d.resize(b.d.len() + 4 * 16, 0);
    // specularPower (kind=1, val_or_off=float_off)
    write_u32(&mut b.d, param_off as usize, p_spec_pow);
    write_u32(&mut b.d, param_off as usize + 8, float_off);
    write_u16(&mut b.d, param_off as usize + 12, 1);
    // fTime:TIME (kind=1, val_or_off=0)
    write_u32(&mut b.d, param_off as usize + 16, p_time);
    write_u32(&mut b.d, param_off as usize + 24, 0);
    write_u16(&mut b.d, param_off as usize + 28, 1);
    // glossTex (kind=0)
    write_u32(&mut b.d, param_off as usize + 32, p_gloss);
    write_u32(&mut b.d, param_off as usize + 40, tex_gloss);
    write_u16(&mut b.d, param_off as usize + 44, 0);
    // scrollUV (kind=2)
    write_u32(&mut b.d, param_off as usize + 48, p_scroll);
    write_u32(&mut b.d, param_off as usize + 56, vec4_off);
    write_u16(&mut b.d, param_off as usize + 60, 2);

    // Point Material 0 to the new param table and mark Draw 0 with flags & 0x400
    write_u32(&mut b.d, 0x142 + 0x14, 4);
    write_u32(&mut b.d, 0x142 + 0x18, param_off);
    write_u32(&mut b.d, 0x1da + 0x20, 0x0400 | (2 << 16));

    let bytes = SyntheticBuilder::build_hunk(&b.d);
    let model = parse_model(&bytes).unwrap();
    let m0 = &model.materials()[0];
    assert_eq!(m0.params[0].value, MaterialParamValue::Float(Some(3.5)));
    assert_eq!(m0.params[1].value, MaterialParamValue::Float(None));
    assert_eq!(m0.float_param("specularPower"), Some(3.5));
    assert_eq!(m0.float_param("fTime:TIME"), None);
    assert_eq!(m0.texture_stem("glossTex"), Some("coat_gloss"));
    assert_eq!(m0.float4_param("scrollUV"), Some([0.25, -0.5, 0.0, 0.0]));
    assert!(model.draws()[0].is_dynamically_lit());
    assert!(!model.draws()[1].is_dynamically_lit());

    // Out-of-bounds kind == 1 float offset must be rejected
    let bad_off = (b.d.len() - 2) as u32;
    write_u32(&mut b.d, param_off as usize + 8, bad_off);
    assert_eq!(
        parse_model(&SyntheticBuilder::build_hunk(&b.d)).unwrap_err(),
        GraphicsError::MeshDescriptor
    );
}
