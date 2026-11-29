use back2frights_packfile::assets::{
    EntityPlacement, EntityRef, HunkFile, PlacementError, PropertyValue,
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

fn put_u32(buf: &mut [u8], offset: usize, val: u32) {
    buf[offset..offset + 4].copy_from_slice(&val.to_le_bytes());
}

fn push_prop(
    out: &mut Vec<u8>,
    name_offset: i32,
    prop_type: u32,
    raw_value: u32,
    owner_class_index: i32,
    member_index: i32,
) {
    out.extend_from_slice(&name_offset.to_le_bytes());
    out.extend_from_slice(&prop_type.to_le_bytes());
    out.extend_from_slice(&raw_value.to_le_bytes());
    out.extend_from_slice(&owner_class_index.to_le_bytes());
    out.extend_from_slice(&member_index.to_le_bytes());
}

fn parse_first(bytes: &[u8]) -> Result<EntityPlacement<'_>, PlacementError> {
    let hunk = HunkFile::parse(bytes).unwrap();
    let res = hunk.resources().next().unwrap().unwrap();
    EntityPlacement::parse(&res)
}

#[test]
fn parses_stub_entity_placements_with_04xxxx_tags() {
    for tag in [0x041009_u32, 0x042009] {
        let name = b"SyntheticStubPlacement\0";
        let mut payload = vec![0_u8; 76 + name.len()];
        put_u32(&mut payload, 0x00, 1); // entity_count
        put_u32(&mut payload, 0x04, 60); // entities_offset
        put_u32(&mut payload, 0x10, 72); // entity_name_offsets_offset
        put_u32(&mut payload, 0x14, 76); // entity_names_offset
        put_u32(&mut payload, 0x18, name.len() as u32);
        put_u32(&mut payload, 60, 42); // class_index
        put_u32(&mut payload, 64, 0); // name_index
        put_u32(&mut payload, 68, 0); // prop_list_offset (empty)
        put_u32(&mut payload, 72, 0); // name_offsets[0]
        payload[76..].copy_from_slice(name);

        let bytes = hunk("EntityPlacement", "stub_test", &[(tag, &payload)]);
        let placement = parse_first(&bytes).unwrap();
        assert_eq!(placement.tag(), tag);
        assert!(!placement.has_relocation_chunk());
        assert_eq!(placement.entities().len(), 1);
        assert_eq!(placement.entities()[0].class_index, 42);
        assert_eq!(placement.entities()[0].name, Some("SyntheticStubPlacement"));
        assert!(placement.entities()[0].properties.is_empty());
        assert_eq!(placement.entities()[0].world_transform(), None);
        assert!(placement.links().is_empty());
    }
}

#[test]
fn parses_full_entity_placement_properties_models_and_links() {
    // Build a synthetic 0x102009 payload with 3 entities and 1 link.
    let mut buf = vec![0_u8; 60];

    // Entity names table
    let entity_names_offset = buf.len() as u32;
    let names_start = buf.len();
    buf.extend_from_slice(b"Crate_01\0");
    let destructible_name_rel = (buf.len() - names_start) as u32;
    buf.extend_from_slice(b"Barrel_01\0");
    let region_name_rel = (buf.len() - names_start) as u32;
    buf.extend_from_slice(b"Region_01\0");
    let entity_names_size = (buf.len() - names_start) as u32;

    let entity_name_offsets_offset = buf.len() as u32;
    buf.extend_from_slice(&0_u32.to_le_bytes());
    buf.extend_from_slice(&destructible_name_rel.to_le_bytes());
    buf.extend_from_slice(&region_name_rel.to_le_bytes());

    // Property strings table
    let prop_strings_offset = buf.len() as u32;
    let mut add_str = |s: &[u8]| -> i16 {
        let rel = (buf.len() - prop_strings_offset as usize) as i16;
        buf.extend_from_slice(s);
        buf.push(0);
        rel
    };
    let s_model = add_str(b"Model");
    let s_crate = add_str(b"models|Crate.scene");
    let s_parts = add_str(b"models|BarrelParts.scene");
    let s_intact = add_str(b"models|Barrel.SCENE");
    let s_region = add_str(b"E2_L1_LOAD_01");
    let s_alt = add_str(b"ExtraProp");
    let prop_strings_size = (buf.len() - prop_strings_offset as usize) as u32;

    // Matrices (1 matrix = 64 bytes)
    let matrices_offset = buf.len() as u32;
    let expected_matrix: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        10.5, 2.0, -3.5, 1.0,
    ];
    for f in expected_matrix {
        buf.extend_from_slice(&f.to_le_bytes());
    }

    // Vec2 / Vec3 / Vec4 tables
    let vec2_offset = buf.len() as u32;
    for f in [1.25_f32, -2.5] {
        buf.extend_from_slice(&f.to_le_bytes());
    }
    let vec3_offset = buf.len() as u32;
    for f in [3.0_f32, 4.0, 5.0] {
        buf.extend_from_slice(&f.to_le_bytes());
    }
    let vec4_offset = buf.len() as u32;
    for f in [0.1_f32, 0.2, 0.3, 1.0] {
        buf.extend_from_slice(&f.to_le_bytes());
    }

    // Nested sub-property list (prop_type == 1)
    let sub_props_array_off = buf.len() as u32;
    push_prop(&mut buf, 200, 11, s_region as u32, 9, 0); // String("E2_L1_LOAD_01")
    push_prop(&mut buf, 204, 8, 0, 9, 1); // Vec2([1.25, -2.5])

    let sub_prop_list_off = buf.len() as u32;
    buf.extend_from_slice(&2_u32.to_le_bytes());
    buf.extend_from_slice(&sub_props_array_off.to_le_bytes());

    let sub_props_offset = buf.len() as u32;
    buf.extend_from_slice(&sub_prop_list_off.to_le_bytes());
    buf.extend_from_slice(&71_u32.to_le_bytes()); // extra

    // Entity 0 properties (11 props)
    let e0_props_off = buf.len() as u32;
    let pair_crate = ((s_crate as u16 as u32) << 16) | (s_model as u16 as u32);
    push_prop(&mut buf, -2, 3, 0, 10, 0); // Transform
    push_prop(&mut buf, 100, 17, pair_crate, 10, 1); // StringPair("Model", "models|Crate.scene")
    push_prop(&mut buf, 101, 4, 1, 10, 2); // Bool(true)
    push_prop(&mut buf, 102, 5, 99, 10, 3); // U32(99)
    push_prop(&mut buf, 103, 6, (-7_i32) as u32, 10, 4); // I32(-7)
    push_prop(&mut buf, 104, 7, 3.5_f32.to_bits(), 10, 5); // F32(3.5)
    push_prop(&mut buf, 105, 9, 0, 10, 6); // Vec3([3.0, 4.0, 5.0])
    push_prop(&mut buf, 106, 10, 0, 10, 7); // Vec4([0.1, 0.2, 0.3, 1.0])
    push_prop(&mut buf, 107, 2, (-2_i16 as u16) as u32, 10, 8); // EntityRef::SelfRef
    push_prop(&mut buf, 108, 14, 0xdead_beef, 10, 9); // HashOrU32
    push_prop(&mut buf, 109, 1, 0, 10, 10); // SubProperties

    let e0_plist_off = buf.len() as u32;
    buf.extend_from_slice(&11_u32.to_le_bytes());
    buf.extend_from_slice(&e0_props_off.to_le_bytes());

    // Entity 1 properties (destructible: *Parts.scene listed before intact *.scene)
    let e1_props_off = buf.len() as u32;
    let pair_parts = ((s_parts as u16 as u32) << 16) | (s_model as u16 as u32);
    let pair_intact = ((s_model as u16 as u32) << 16) | (s_intact as u16 as u32);
    let pair_partial = (0xffff_u32 << 16) | (s_alt as u16 as u32);
    push_prop(&mut buf, 110, 17, pair_parts, 11, 0);
    push_prop(&mut buf, 111, 17, pair_intact, 11, 1);
    push_prop(&mut buf, 112, 17, pair_partial, 11, 2);
    push_prop(&mut buf, 113, 15, 4, 11, 3); // Enum(4)
    push_prop(&mut buf, 114, 2, 0, 11, 4); // EntityRef::Index(0)

    let e1_plist_off = buf.len() as u32;
    buf.extend_from_slice(&5_u32.to_le_bytes());
    buf.extend_from_slice(&e1_props_off.to_le_bytes());

    // Entity 2 properties (no name table match because name_index = 99 >= entity_count, null String & Vec3)
    let e2_props_off = buf.len() as u32;
    push_prop(&mut buf, 120, 11, (-1_i32) as u32, 12, 0); // String(None)
    push_prop(&mut buf, 121, 9, (-1_i32) as u32, 12, 1); // Vec3(None)
    push_prop(&mut buf, 122, 2, (-1_i16 as u16) as u32, 12, 2); // EntityRef::None

    let e2_plist_off = buf.len() as u32;
    buf.extend_from_slice(&3_u32.to_le_bytes());
    buf.extend_from_slice(&e2_props_off.to_le_bytes());

    // Entities table (3 * 12 bytes)
    let entities_offset = buf.len() as u32;
    for (cls, nidx, plist) in [
        (10_u32, 0_u32, e0_plist_off),
        (11, 1, e1_plist_off),
        (12, 99, e2_plist_off),
    ] {
        buf.extend_from_slice(&cls.to_le_bytes());
        buf.extend_from_slice(&nidx.to_le_bytes());
        buf.extend_from_slice(&plist.to_le_bytes());
    }

    // Links table (1 * 32 bytes)
    let links_offset = buf.len() as u32;
    for w in [0_u32, 0, 0x5273_92da, 1, 1, 0, 0x2d33_9847, 0x2f] {
        buf.extend_from_slice(&w.to_le_bytes());
    }

    // Patch 60-byte header
    put_u32(&mut buf, 0x00, 3);
    put_u32(&mut buf, 0x04, entities_offset);
    put_u32(&mut buf, 0x08, 1);
    put_u32(&mut buf, 0x0c, links_offset);
    put_u32(&mut buf, 0x10, entity_name_offsets_offset);
    put_u32(&mut buf, 0x14, entity_names_offset);
    put_u32(&mut buf, 0x18, entity_names_size);
    put_u32(&mut buf, 0x1c, matrices_offset);
    put_u32(&mut buf, 0x20, vec2_offset);
    put_u32(&mut buf, 0x24, vec3_offset);
    put_u32(&mut buf, 0x28, vec4_offset);
    put_u32(&mut buf, 0x30, sub_props_offset);
    put_u32(&mut buf, 0x34, prop_strings_offset);
    put_u32(&mut buf, 0x38, prop_strings_size);

    let bytes = hunk(
        "EntityPlacement",
        "synthetic_level",
        &[(0x102009, &buf), (0x040002, &[])],
    );
    let placement = parse_first(&bytes).unwrap();
    assert_eq!(placement.tag(), 0x102009);
    assert!(placement.has_relocation_chunk());
    assert_eq!(placement.entities().len(), 3);

    let e0 = &placement.entities()[0];
    assert_eq!(e0.name, Some("Crate_01"));
    assert_eq!(e0.world_transform(), Some(expected_matrix));
    assert_eq!(e0.model_stems(), vec!["Crate"]);
    assert_eq!(e0.primary_model_stem(), Some("Crate"));
    assert_eq!(e0.string_values(), vec!["E2_L1_LOAD_01"]);
    assert!(matches!(e0.properties[2].value, PropertyValue::Bool(true)));
    assert!(matches!(e0.properties[3].value, PropertyValue::U32(99)));
    assert!(matches!(e0.properties[4].value, PropertyValue::I32(-7)));
    assert!(matches!(e0.properties[5].value, PropertyValue::F32(v) if v == 3.5));
    assert!(matches!(
        e0.properties[6].value,
        PropertyValue::Vec3(Some([3.0, 4.0, 5.0]))
    ));
    assert!(
        matches!(e0.properties[7].value, PropertyValue::Vec4(Some(v)) if v == [0.1, 0.2, 0.3, 1.0])
    );
    assert!(matches!(
        e0.properties[8].value,
        PropertyValue::EntityRef(EntityRef::SelfRef)
    ));
    assert!(matches!(
        e0.properties[9].value,
        PropertyValue::HashOrU32(0xdead_beef)
    ));
    match &e0.properties[10].value {
        PropertyValue::SubProperties { extra, properties } => {
            assert_eq!(*extra, 71);
            assert_eq!(properties.len(), 2);
            assert_eq!(properties[1].value, PropertyValue::Vec2(Some([1.25, -2.5])));
        }
        other => panic!("expected SubProperties, got {other:?}"),
    }

    let e1 = &placement.entities()[1];
    assert_eq!(e1.name, Some("Barrel_01"));
    assert_eq!(e1.model_stems(), vec!["BarrelParts", "Barrel"]);
    assert_eq!(e1.primary_model_stem(), Some("Barrel"));
    assert_eq!(
        e1.properties[2].value,
        PropertyValue::StringPair(Some("ExtraProp"), None)
    );
    assert_eq!(e1.properties[3].value, PropertyValue::Enum(4));
    assert_eq!(
        e1.properties[4].value,
        PropertyValue::EntityRef(EntityRef::Index(0))
    );

    let e2 = &placement.entities()[2];
    assert_eq!(e2.name, None);
    assert_eq!(e2.properties[0].value, PropertyValue::String(None));
    assert_eq!(e2.properties[1].value, PropertyValue::Vec3(None));
    assert_eq!(
        e2.properties[2].value,
        PropertyValue::EntityRef(EntityRef::None)
    );

    assert_eq!(placement.links().len(), 1);
    let link = placement.links()[0];
    assert_eq!(
        (
            link.source_entity,
            link.source_pin,
            link.target_entity,
            link.target_pin
        ),
        (0, 0x5273_92da, 1, 0x2d33_9847)
    );
}

#[test]
fn rejects_malformed_entity_placement_inputs() {
    let wrong_class = hunk(
        "RenderModelTemplate",
        "not_placement",
        &[(0x102009, &[0; 60])],
    );
    assert_eq!(
        parse_first(&wrong_class).unwrap_err(),
        PlacementError::WrongClass
    );

    let bad_tag = hunk("EntityPlacement", "bad_tag", &[(0x049999, &[0; 60])]);
    assert_eq!(
        parse_first(&bad_tag).unwrap_err(),
        PlacementError::InvalidChunk
    );

    let bad_reloc = hunk(
        "EntityPlacement",
        "bad_reloc",
        &[(0x102009, &[0; 60]), (0x049999, &[])],
    );
    assert_eq!(
        parse_first(&bad_reloc).unwrap_err(),
        PlacementError::InvalidChunk
    );

    let short_hdr = hunk("EntityPlacement", "short", &[(0x102009, &[0; 59])]);
    assert_eq!(
        parse_first(&short_hdr).unwrap_err(),
        PlacementError::InvalidHeader
    );

    // SubProperties self-cycle exceeding recursion limit 8
    let mut cycle = vec![0_u8; 60];
    let entities_offset = 60_u32;
    let plist_offset = 72_u32;
    let props_offset = 80_u32;
    let sub_props_offset = 100_u32;
    cycle.extend_from_slice(&1_u32.to_le_bytes()); // class_index
    cycle.extend_from_slice(&0_u32.to_le_bytes()); // name_index
    cycle.extend_from_slice(&plist_offset.to_le_bytes());
    cycle.extend_from_slice(&1_u32.to_le_bytes()); // prop_count
    cycle.extend_from_slice(&props_offset.to_le_bytes());
    push_prop(&mut cycle, 0, 1, 0, 1, 0); // SubProperties[0]
    cycle.extend_from_slice(&plist_offset.to_le_bytes()); // points back to plist_offset!
    cycle.extend_from_slice(&0_u32.to_le_bytes());
    put_u32(&mut cycle, 0x00, 1);
    put_u32(&mut cycle, 0x04, entities_offset);
    put_u32(&mut cycle, 0x30, sub_props_offset);

    let cycle_bytes = hunk("EntityPlacement", "cycle", &[(0x102009, &cycle)]);
    assert_eq!(
        parse_first(&cycle_bytes).unwrap_err(),
        PlacementError::RecursionDepthExceeded { limit: 8 }
    );

    // Out-of-bounds property list
    let mut bad_plist = vec![0_u8; 72];
    put_u32(&mut bad_plist, 0x00, 1);
    put_u32(&mut bad_plist, 0x04, 60);
    put_u32(&mut bad_plist, 68, 999);
    assert_eq!(
        parse_first(&hunk(
            "EntityPlacement",
            "bad_plist",
            &[(0x102009, &bad_plist)]
        ))
        .unwrap_err(),
        PlacementError::InvalidPropertyList { offset: 999 }
    );

    // Unterminated entity name string
    let mut bad_str = vec![0_u8; 80];
    put_u32(&mut bad_str, 0x00, 1);
    put_u32(&mut bad_str, 0x04, 60);
    put_u32(&mut bad_str, 0x10, 72);
    put_u32(&mut bad_str, 0x14, 76);
    put_u32(&mut bad_str, 0x18, 4);
    bad_str[76..80].copy_from_slice(b"ABCD");
    assert!(matches!(
        parse_first(&hunk("EntityPlacement", "bad_str", &[(0x102009, &bad_str)])),
        Err(PlacementError::InvalidString { .. })
    ));

    // Out-of-bounds Transform matrix index
    let mut bad_mat = vec![0_u8; 100];
    put_u32(&mut bad_mat, 0x00, 1);
    put_u32(&mut bad_mat, 0x04, 60);
    put_u32(&mut bad_mat, 0x1c, 60);
    put_u32(&mut bad_mat, 68, 72); // plist_offset
    put_u32(&mut bad_mat, 72, 1); // prop_count
    put_u32(&mut bad_mat, 76, 80); // props_offset
    let mut prop_bytes = Vec::new();
    push_prop(&mut prop_bytes, -2, 3, 50, 1, 0);
    bad_mat[80..100].copy_from_slice(&prop_bytes);
    assert!(matches!(
        parse_first(&hunk("EntityPlacement", "bad_mat", &[(0x102009, &bad_mat)])),
        Err(PlacementError::InvalidValueOffset { .. })
    ));
}

#[test]
fn placement_matrix_to_d3d9_conjugates_x_axis_and_preserves_determinant() {
    use back2frights_packfile::assets::placement_matrix_to_d3d9;

    // 90-degree Y rotation + translation (-127.5, 0.25, 100.5) in RH space.
    let m = [
        0.0, 0.0, -1.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        1.0, 0.0, 0.0, 0.0, //
        -127.5, 0.25, 100.5, 1.0, //
    ];
    let lh = placement_matrix_to_d3d9(m);
    assert_eq!(
        lh,
        [
            0.0, 0.0, 1.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            -1.0, 0.0, 0.0, 0.0, //
            127.5, 0.25, 100.5, 1.0, //
        ]
    );
    let det = lh[0] * (lh[5] * lh[10] - lh[6] * lh[9]) - lh[1] * (lh[4] * lh[10] - lh[6] * lh[8])
        + lh[2] * (lh[4] * lh[9] - lh[5] * lh[8]);
    assert!((det - 1.0).abs() < 1e-6);
}
