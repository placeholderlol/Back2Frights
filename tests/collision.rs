use back2frights_packfile::assets::{
    ClankBody, ClankChunkVersion, ClankShape, ColliderInstance, CollisionError, CollisionQuery,
    CollisionWorld, HunkFile,
};

fn chunk(out: &mut Vec<u8>, tag: u32, payload: &[u8]) {
    out.extend((payload.len() as u32).to_le_bytes());
    out.extend(tag.to_le_bytes());
    out.extend(payload);
}

fn hunk(class: &str, name: &str, children: &[(u32, &[u8])]) -> Vec<u8> {
    let mut bytes = Vec::new();
    chunk(&mut bytes, 0x40070, &[0; 0x250]);
    let mut descriptor = vec![0; 4];
    descriptor.extend((children.len() as u16).to_le_bytes());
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

struct SyntheticShape<'a> {
    name: &'a str,
    shape_type: u16,
    surface_id: u16,
    property_scalar: f32,
    aabb_center: [f32; 3],
    aabb_half_extents: [f32; 3],
    vertices: &'a [[f32; 3]],
    indices: &'a [[u16; 3]],
}

fn build_clank_hunk(tag: u32, body_name: &str, shapes: &[SyntheticShape<'_>]) -> Vec<u8> {
    let mut c1 = Vec::new();
    let mut shape_name_offs = Vec::with_capacity(shapes.len());
    for shape in shapes {
        shape_name_offs.push(c1.len() as u32);
        c1.extend_from_slice(shape.name.as_bytes());
        c1.push(0);
    }
    let body_name_off = c1.len() as u32;
    c1.extend_from_slice(body_name.as_bytes());
    c1.push(0);

    let mut c2 = Vec::new();
    let mut c3 = Vec::new();
    let mut c0 = vec![0u8; 16 + shapes.len() * 48];
    let mut relocs = Vec::new();

    for (i, shape) in shapes.iter().enumerate() {
        let v_off = c3.len() as u32;
        for v in shape.vertices {
            for coord in v {
                c3.extend_from_slice(&coord.to_le_bytes());
            }
        }
        let i_off = c2.len() as u32;
        for tri in shape.indices {
            for idx in tri {
                c2.extend_from_slice(&idx.to_le_bytes());
            }
        }

        let rec_off = 16 + i * 48;
        let type_surf = u32::from(shape.shape_type) | (u32::from(shape.surface_id) << 16);
        c0[rec_off + 4..rec_off + 8].copy_from_slice(&type_surf.to_le_bytes());
        c0[rec_off + 8..rec_off + 12].copy_from_slice(&shape.property_scalar.to_le_bytes());
        for (axis, val) in shape.aabb_center.iter().enumerate() {
            let off = rec_off + 12 + axis * 4;
            c0[off..off + 4].copy_from_slice(&val.to_le_bytes());
        }
        for (axis, val) in shape.aabb_half_extents.iter().enumerate() {
            let off = rec_off + 24 + axis * 4;
            c0[off..off + 4].copy_from_slice(&val.to_le_bytes());
        }
        c0[rec_off + 36..rec_off + 40].copy_from_slice(&(0xC000_0000 | v_off).to_le_bytes());
        c0[rec_off + 40..rec_off + 42]
            .copy_from_slice(&(shape.vertices.len() as u16).to_le_bytes());
        c0[rec_off + 42..rec_off + 44]
            .copy_from_slice(&((shape.indices.len() * 3) as u16).to_le_bytes());
        c0[rec_off + 44..rec_off + 48].copy_from_slice(&(0x8000_0000 | i_off).to_le_bytes());

        relocs.push((rec_off + 36) as u32);
        relocs.push((rec_off + 44) as u32);
    }

    let shape_ptrs_off = c3.len() as u32;
    for i in 0..shapes.len() {
        let off_in_c3 = c3.len() as u32;
        c3.extend_from_slice(&((16 + i * 48) as u32).to_le_bytes());
        relocs.push(0xC000_0000 | off_in_c3);
    }

    let shape_names_off = c3.len() as u32;
    for &name_off in &shape_name_offs {
        let off_in_c3 = c3.len() as u32;
        c3.extend_from_slice(&(0x4000_0000 | name_off).to_le_bytes());
        relocs.push(0xC000_0000 | off_in_c3);
    }

    c0[0..4].copy_from_slice(&(0x4000_0000 | body_name_off).to_le_bytes());
    c0[4..8].copy_from_slice(&(0xC000_0000 | shape_ptrs_off).to_le_bytes());
    c0[8..12].copy_from_slice(&(0xC000_0000 | shape_names_off).to_le_bytes());
    c0[12..16].copy_from_slice(&(shapes.len() as u32).to_le_bytes());
    relocs.push(4);
    relocs.push(8);
    relocs.push(0);

    let mut c4 = Vec::with_capacity(4 + relocs.len() * 4);
    c4.extend_from_slice(&(0x0200_0000 | (relocs.len() as u32)).to_le_bytes());
    for r in relocs {
        c4.extend_from_slice(&r.to_le_bytes());
    }

    hunk(
        "ClankBodyTemplate",
        body_name,
        &[
            (tag, &c0),
            (tag, &c1),
            (tag, &c2),
            (tag, &c3),
            (0x040002, &c4),
        ],
    )
}

fn parse_body(bytes: &[u8]) -> Result<ClankBody<'_>, CollisionError> {
    let parsed = HunkFile::parse(bytes).unwrap();
    let res = parsed.resources().next().unwrap().unwrap();
    ClankBody::parse(&res)
}

fn box_mesh(min: [f32; 3], max: [f32; 3]) -> (Vec<[f32; 3]>, Vec<[u16; 3]>) {
    // Outward-facing normals under cross(v1 - v0, v2 - v0) in D3D9 left-handed coordinates.
    let verts = vec![
        [min[0], min[1], min[2]], // 0: -x -y -z
        [max[0], min[1], min[2]], // 1: +x -y -z
        [max[0], max[1], min[2]], // 2: +x +y -z
        [min[0], max[1], min[2]], // 3: -x +y -z
        [min[0], min[1], max[2]], // 4: -x -y +z
        [max[0], min[1], max[2]], // 5: +x -y +z
        [max[0], max[1], max[2]], // 6: +x +y +z
        [min[0], max[1], max[2]], // 7: -x +y +z
    ];
    let tris = vec![
        // -Z face (normal 0,0,-1)
        [0, 3, 2],
        [0, 2, 1],
        // +Z face (normal 0,0,+1)
        [4, 5, 6],
        [4, 6, 7],
        // -X face (normal -1,0,0)
        [0, 4, 7],
        [0, 7, 3],
        // +X face (normal +1,0,0)
        [1, 2, 6],
        [1, 6, 5],
        // +Y top face (normal 0,+1,0)
        [3, 7, 6],
        [3, 6, 2],
        // -Y bottom face (normal 0,-1,0)
        [0, 1, 5],
        [0, 5, 4],
    ];
    (verts, tris)
}

#[test]
fn parses_both_044100_and_043100_clank_bodies() {
    let (verts_a, tris_a) = box_mesh([-1.0, 0.0, -1.0], [1.0, 2.0, 1.0]);
    let verts_b = vec![[2.0, 0.0, 0.0], [2.0, 0.0, 2.0], [4.0, 0.0, 0.0]];
    let tris_b = vec![[0, 1, 2]];

    for (tag, expected_version) in [
        (0x043100_u32, ClankChunkVersion::V043100),
        (0x044100_u32, ClankChunkVersion::V044100),
    ] {
        let bytes = build_clank_hunk(
            tag,
            "synthetic_body",
            &[
                SyntheticShape {
                    name: "shape_box",
                    shape_type: 4,
                    surface_id: 9,
                    property_scalar: 10.0,
                    aabb_center: [0.0, 1.0, 0.0],
                    aabb_half_extents: [1.0, 1.0, 1.0],
                    vertices: &verts_a,
                    indices: &tris_a,
                },
                SyntheticShape {
                    name: "shape_tri",
                    shape_type: 4,
                    surface_id: 25,
                    property_scalar: 10.0,
                    aabb_center: [3.0, 0.0, 1.0],
                    aabb_half_extents: [1.0, 0.0, 1.0],
                    vertices: &verts_b,
                    indices: &tris_b,
                },
            ],
        );

        let body = parse_body(&bytes).unwrap();
        assert_eq!(body.version, expected_version);
        assert_eq!(body.name, "synthetic_body");
        assert_eq!(body.shapes.len(), 2);
        assert_eq!(body.shapes[0].name, "shape_box");
        assert_eq!(body.shapes[0].shape_type, 4);
        assert_eq!(body.shapes[0].surface_id, 9);
        assert_eq!(body.shapes[0].vertices, verts_a);
        assert_eq!(body.shapes[0].indices, tris_a);
        assert_eq!(body.shapes[1].name, "shape_tri");
        assert_eq!(body.shapes[1].surface_id, 25);
        assert_eq!(body.shapes[1].vertices, verts_b);
        assert_eq!(body.shapes[1].indices, tris_b);
        assert_eq!(body.trailing_floats.len(), 4);
    }
}

#[test]
fn rejects_malformed_and_out_of_bounds_clank_bodies() {
    let wrong_class = hunk("EntityPlacement", "not_clank", &[(0x044100, &[0; 16])]);
    assert_eq!(parse_body(&wrong_class), Err(CollisionError::WrongClass));

    let bad_chunks = hunk("ClankBodyTemplate", "bad_chunks", &[(0x044100, &[0; 16])]);
    assert_eq!(parse_body(&bad_chunks), Err(CollisionError::InvalidChunks));

    // Vertex index out of bounds
    let bad_verts = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let bad_tris = [[0, 1, 9]];
    let oob_bytes = build_clank_hunk(
        0x044100,
        "oob_idx",
        &[SyntheticShape {
            name: "s0",
            shape_type: 4,
            surface_id: 1,
            property_scalar: 10.0,
            aabb_center: [0.5, 0.0, 0.5],
            aabb_half_extents: [0.5, 0.0, 0.5],
            vertices: &bad_verts,
            indices: &bad_tris,
        }],
    );
    assert_eq!(
        parse_body(&oob_bytes),
        Err(CollisionError::VertexIndexOutOfBounds {
            shape_index: 0,
            vertex_index: 9,
        })
    );

    // Corrupt index offset in chunk 0 to overflow chunk 2
    let (verts, tris) = box_mesh([-1.0, 0.0, -1.0], [1.0, 1.0, 1.0]);
    let mut bad_range_hunk = build_clank_hunk(
        0x044100,
        "bad_range",
        &[SyntheticShape {
            name: "s0",
            shape_type: 4,
            surface_id: 2,
            property_scalar: 10.0,
            aabb_center: [0.0, 0.5, 0.0],
            aabb_half_extents: [1.0, 0.5, 1.0],
            vertices: &verts,
            indices: &tris,
        }],
    );
    // Find chunk 0 payload (tagged 0x044100) and corrupt shape[0]'s index offset to overflow chunk 2.
    let c0_hdr = [64_u32.to_le_bytes(), 0x044100_u32.to_le_bytes()].concat();
    let c0_start = bad_range_hunk
        .windows(c0_hdr.len())
        .position(|w| w == c0_hdr)
        .unwrap()
        + 8;
    let iptr_pos = c0_start + 16 + 44;
    bad_range_hunk[iptr_pos..iptr_pos + 4].copy_from_slice(&0x8000_0100_u32.to_le_bytes());
    assert_eq!(
        parse_body(&bad_range_hunk),
        Err(CollisionError::InvalidShapeRange { shape_index: 0 })
    );
}

#[test]
fn raycast_and_ground_height_respect_winding_surfaces_and_transforms() {
    let (floor_v, floor_t) = box_mesh([-10.0, -1.0, -10.0], [10.0, 0.0, 10.0]);
    let (plat_v, plat_t) = box_mesh([-2.0, 0.0, -2.0], [2.0, 1.0, 2.0]);

    let mut world = CollisionWorld::default();
    world.instances.push(ColliderInstance::from_shape(
        "floor",
        &ClankShape {
            name: "floor_shape",
            shape_type: 4,
            surface_id: 3,
            property_scalar: 10.0,
            aabb_center: [0.0, -0.5, 0.0],
            aabb_half_extents: [10.0, 0.5, 10.0],
            vertices: floor_v,
            indices: floor_t,
        },
        None,
        None,
    ));

    // Place elevated platform at (5, 2, 0) via row-major D3D9 translation matrix.
    let xform = [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        5.0, 2.0, 0.0, 1.0, //
    ];
    world.instances.push(ColliderInstance::from_shape(
        "platform",
        &ClankShape {
            name: "plat_shape",
            shape_type: 4,
            surface_id: 12,
            property_scalar: 10.0,
            aabb_center: [0.0, 0.5, 0.0],
            aabb_half_extents: [2.0, 0.5, 2.0],
            vertices: plat_v,
            indices: plat_t,
        },
        Some(xform),
        Some(0),
    ));

    // Raycast hits top of floor at y=0.
    let hit = world
        .raycast([0.0, 5.0, 0.0], [0.0, -1.0, 0.0], 10.0)
        .unwrap();
    assert!((hit.t - 5.0).abs() < 1e-4);
    assert!((hit.point[1] - 0.0).abs() < 1e-4);
    assert!((hit.normal[1] - 1.0).abs() < 1e-4);
    assert_eq!(hit.surface_id, 3);
    assert_eq!(hit.shape_index, 0);

    // Raycast hits top of transformed platform at y=3.
    let plat_hit = world
        .raycast([5.0, 6.0, 0.0], [0.0, -1.0, 0.0], 10.0)
        .unwrap();
    assert!((plat_hit.t - 3.0).abs() < 1e-4);
    assert!((plat_hit.point[1] - 3.0).abs() < 1e-4);
    assert_eq!(plat_hit.surface_id, 12);
    assert_eq!(plat_hit.shape_index, 1);

    // Raycast starting inside closed floor slab does NOT hit back-facing underside.
    assert!(
        world
            .raycast([0.0, -0.5, 0.0], [0.0, -1.0, 0.0], 2.0)
            .is_none()
    );

    // Max distance limits hit.
    assert!(
        world
            .raycast([0.0, 5.0, 0.0], [0.0, -1.0, 0.0], 4.0)
            .is_none()
    );

    // Ground height queries.
    let g_floor = world.ground_height_at([0.0, 1.5, 0.0], 2.0).unwrap();
    assert!((g_floor.height - 0.0).abs() < 1e-4);
    assert!((g_floor.distance - 1.5).abs() < 1e-4);
    assert_eq!(g_floor.surface_id, 3);

    let g_plat = world.ground_height_at([5.0, 4.0, 0.0], 2.0).unwrap();
    assert!((g_plat.height - 3.0).abs() < 1e-4);
    assert_eq!(g_plat.surface_id, 12);
    assert!(world.ground_height_at([0.0, 5.0, 0.0], 2.0).is_none());
}

#[test]
fn negative_determinant_transform_preserves_outward_normals() {
    let (box_v, box_t) = box_mesh([-1.0, 0.0, -1.0], [1.0, 2.0, 1.0]);
    let mirror_x = [
        -1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0, //
    ];
    let mut world = CollisionWorld::default();
    world.instances.push(ColliderInstance::from_shape(
        "mirrored",
        &ClankShape {
            name: "box",
            shape_type: 4,
            surface_id: 5,
            property_scalar: 10.0,
            aabb_center: [0.0, 1.0, 0.0],
            aabb_half_extents: [1.0, 1.0, 1.0],
            vertices: box_v,
            indices: box_t,
        },
        Some(mirror_x),
        None,
    ));

    let hit = world
        .raycast([0.0, 5.0, 0.0], [0.0, -1.0, 0.0], 10.0)
        .unwrap();
    assert!((hit.point[1] - 2.0).abs() < 1e-4);
    assert!(hit.normal[1] > 0.99);
}

#[test]
fn sphere_push_out_and_grounded_capsule_sweep_step_slope_and_wall_slide() {
    let mut world = CollisionWorld::default();

    // Main ground floor: [-20..20, -1..0, -20..20]
    let (floor_v, floor_t) = box_mesh([-20.0, -1.0, -20.0], [20.0, 0.0, 20.0]);
    world.instances.push(ColliderInstance::from_shape(
        "floor",
        &ClankShape {
            name: "floor",
            shape_type: 4,
            surface_id: 1,
            property_scalar: 10.0,
            aabb_center: [0.0, -0.5, 0.0],
            aabb_half_extents: [20.0, 0.5, 20.0],
            vertices: floor_v,
            indices: floor_t,
        },
        None,
        None,
    ));

    // Low step at x in [2..4], z in [-2..2], top at y=0.25
    let (step_v, step_t) = box_mesh([2.0, 0.0, -2.0], [4.0, 0.25, 2.0]);
    world.instances.push(ColliderInstance::from_shape(
        "step",
        &ClankShape {
            name: "step",
            shape_type: 4,
            surface_id: 2,
            property_scalar: 10.0,
            aabb_center: [3.0, 0.125, 0.0],
            aabb_half_extents: [1.0, 0.125, 2.0],
            vertices: step_v,
            indices: step_t,
        },
        None,
        None,
    ));

    // Tall wall at x in [-5..-4], z in [-5..5], top at y=3.0
    let (wall_v, wall_t) = box_mesh([-5.0, 0.0, -5.0], [-4.0, 3.0, 5.0]);
    world.instances.push(ColliderInstance::from_shape(
        "wall",
        &ClankShape {
            name: "wall",
            shape_type: 4,
            surface_id: 7,
            property_scalar: 10.0,
            aabb_center: [-4.5, 1.5, 0.0],
            aabb_half_extents: [0.5, 1.5, 5.0],
            vertices: wall_v,
            indices: wall_t,
        },
        None,
        None,
    ));

    // Gentle walkable ramp along +Z (z in [5..10], rising from y=0 to y=1.5 -> ~16.7 deg)
    let ramp_v = vec![
        [-2.0, 0.0, 5.0],  // 0
        [2.0, 0.0, 5.0],   // 1
        [2.0, 1.5, 10.0],  // 2
        [-2.0, 1.5, 10.0], // 3
    ];
    let ramp_t = vec![[0, 2, 1], [0, 3, 2]]; // cross(v1-v0, v2-v0) points +Y
    world.instances.push(ColliderInstance::from_shape(
        "ramp",
        &ClankShape {
            name: "ramp",
            shape_type: 4,
            surface_id: 4,
            property_scalar: 10.0,
            aabb_center: [0.0, 0.75, 7.5],
            aabb_half_extents: [2.0, 0.75, 2.5],
            vertices: ramp_v,
            indices: ramp_t,
        },
        None,
        None,
    ));

    // Sphere push-out against wall (+X face at x = -4.0)
    let pushed = world.resolve_sphere_collision([-3.75, 1.0, 0.0], 0.5);
    assert!(
        pushed[0] >= -3.5 - 1e-3,
        "expected x >= -3.5, got {pushed:?}"
    );

    // 1. Flat walking
    let flat = world.move_grounded_capsule([0.0, 0.0, 0.0], [1.0, -0.05, 0.0], 0.35, 1.6);
    assert!(flat.grounded);
    assert!(!flat.hit_wall);
    assert!((flat.position[0] - 1.0).abs() < 1e-3);
    assert!(flat.position[1].abs() < 1e-3);

    // 2. Step-up onto 0.25m ledge
    let step_up = world.move_grounded_capsule([1.5, 0.0, 0.0], [1.0, -0.05, 0.0], 0.35, 1.6);
    assert!(step_up.grounded);
    assert!((step_up.position[0] - 2.5).abs() < 0.05);
    assert!((step_up.position[1] - 0.25).abs() < 0.05);

    // 3. Diagonal wall slide against vertical wall at x = -4.0
    let slide = world.move_grounded_capsule([-3.5, 0.0, 0.0], [-1.0, -0.05, 1.2], 0.35, 1.6);
    assert!(slide.hit_wall);
    assert!(slide.grounded);
    assert!(slide.position[0] >= -3.65 - 1e-3);
    assert!(
        slide.position[2] > 0.9,
        "should slide along +Z, got {:?}",
        slide.position
    );

    // 4. Walk up gentle ramp (z=5..10 -> y=0..1.5 => slope dy/dz = 0.3)
    let ramp = world.move_grounded_capsule([0.0, 0.0, 4.8], [0.0, -0.05, 2.2], 0.35, 1.6);
    assert!(ramp.grounded);
    assert!((ramp.position[2] - 7.0).abs() < 0.05);
    assert!(
        (ramp.position[1] - 0.6).abs() < 0.08,
        "expected y ~ 0.6 on ramp, got {:?}",
        ramp.position
    );
    assert!(ramp.ground_normal.unwrap()[1] > 0.9);
}
