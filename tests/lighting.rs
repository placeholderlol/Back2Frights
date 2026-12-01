use back2frights_packfile::assets::{
    AngleFalloff, DirectionalLightZone, DistanceFalloff, EntityPlacement, FogMode, FogState,
    HunkFile, LevelLightingDefaults, LightPulseFunc, PointLight, SceneLighting, ShCoefficients,
    SpotLight,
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

fn approx_eq(a: f32, b: f32, eps: f32) {
    assert!(
        (a - b).abs() <= eps,
        "expected {a} ≈ {b} (diff {}, eps {eps})",
        (a - b).abs()
    );
}

#[test]
fn sh_directional_response_and_axes() {
    for dir in [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]] {
        let mut sh = ShCoefficients::zero();
        sh.add_directional([1.0, 0.5, 0.25], dir);

        let aligned = sh.evaluate(dir);
        approx_eq(aligned[0], 1.0, 1e-5);
        approx_eq(aligned[1], 0.5, 1e-5);
        approx_eq(aligned[2], 0.25, 1e-5);

        let opposite = sh.evaluate([-dir[0], -dir[1], -dir[2]]);
        approx_eq(opposite[0], 1.0 / 17.0, 1e-5);

        let ortho = [dir[1], dir[2], dir[0]];
        let sideways = sh.evaluate(ortho);
        approx_eq(sideways[0], 6.0 / 68.0, 1e-5);
    }
}

#[test]
fn distance_attenuation_hits_reference_brightness() {
    let ref_d = 6.0;
    let ref_b = 0.35;
    for func in [
        DistanceFalloff::Gentle,
        DistanceFalloff::Medium,
        DistanceFalloff::Steep,
    ] {
        let c = func.coefficients(ref_d, ref_b);
        let at_zero = 1.0 / c[0];
        approx_eq(at_zero, 1.0, 1e-6);

        let at_ref = 1.0 / (c[0] + c[1] * ref_d + c[2] * ref_d * ref_d);
        approx_eq(at_ref, ref_b, 1e-5);

        let far_d = ref_d * 2.0;
        let at_far = 1.0 / (c[0] + c[1] * far_d + c[2] * far_d * far_d);
        assert!(at_far < at_ref && at_far > 0.0);
    }

    assert_eq!(
        DistanceFalloff::Medium.coefficients(0.0, 0.5),
        [1.0, 0.0, 0.0]
    );
}

#[test]
fn angle_attenuation_polynomials_match_cone_boundaries() {
    let cutoff_deg = 30.0_f32;
    let c = (cutoff_deg * std::f32::consts::PI / 180.0).cos();
    let eval = |coeffs: [f32; 3], u: f32| -> f32 {
        (coeffs[0] + coeffs[1] * u + coeffs[2] * u * u).max(0.0)
    };

    for func in [AngleFalloff::Cos, AngleFalloff::Cos2, AngleFalloff::Sharp] {
        let coeffs = func.coefficients(cutoff_deg);
        approx_eq(eval(coeffs, 1.0), 1.0, 1e-5);
        approx_eq(eval(coeffs, c), 0.0, 1e-5);
    }

    let flat = AngleFalloff::Flat.coefficients(cutoff_deg);
    approx_eq(eval(flat, c - 0.01), 0.0, 1e-5);
    assert!(eval(flat, c + 0.01) >= 1.0);

    let ring = AngleFalloff::Ring.coefficients(cutoff_deg);
    approx_eq(eval(ring, 1.0), 0.0, 2e-5);
    approx_eq(eval(ring, c), 0.0, 2e-5);
    approx_eq(eval(ring, 0.5 * (1.0 + c)), 1.0, 2e-5);

    let ring2 = AngleFalloff::Ring2.coefficients(cutoff_deg);
    approx_eq(eval(ring2, c), 1.0, 2e-5);
    approx_eq(eval(ring2, 1.0), 0.0, 2e-5);

    assert_eq!(AngleFalloff::Cos.coefficients(90.0), [1.0, 0.0, 0.0]);
}

#[test]
fn pulse_and_flicker_vary_with_time() {
    let mut point = PointLight {
        entity_index: 3,
        aabb_center_d3d9: [0.0; 3],
        aabb_half_extents: [10.0; 3],
        position_d3d9: [0.0; 3],
        colour_rgb: [0.2, 0.3, 0.4],
        func_colour_0: [1.0, 0.0, 0.0],
        func_colour_1: [0.0, 0.0, 1.0],
        reference_brightness: 0.5,
        reference_distance: 5.0,
        distance_func: DistanceFalloff::Medium,
        pulse_func: LightPulseFunc::None,
        func_frequency: 2.0,
        lights_level: true,
        enabled: true,
    };

    assert_eq!(point.evaluate_colour(0.25), [0.2, 0.3, 0.4]);

    point.pulse_func = LightPulseFunc::Pulse;
    assert_eq!(point.evaluate_colour(0.0), [1.0, 0.0, 0.0]);
    approx_eq(point.evaluate_colour(0.25)[0], 0.5, 1e-5);
    approx_eq(point.evaluate_colour(0.25)[2], 0.5, 1e-5);
    approx_eq(point.evaluate_colour(0.5)[2], 1.0, 1e-5);
    approx_eq(point.evaluate_colour(1.0)[0], 1.0, 1e-5);

    point.pulse_func = LightPulseFunc::Flicker;
    point.func_frequency = 0.1;
    let colors: Vec<[f32; 3]> = (0..16)
        .map(|step| point.evaluate_colour(step as f32 * 0.1 + 0.01))
        .collect();
    assert!(colors.contains(&point.func_colour_0));
    assert!(colors.contains(&point.func_colour_1));
}

#[test]
fn fog_uniform_packing_and_argb_unpack() {
    let fog = FogState::from_argb(FogMode::Linear, 10.0, 210.0, [0.5, 0.3, 0.2, 0.1]);
    assert_eq!(fog.colour_rgba, [0.3, 0.2, 0.1, 0.5]);
    assert_eq!(fog.to_shader_params(), [10.0, 210.0, 0.005, 1.0]);

    let disabled = FogState::from_argb(FogMode::None, 10.0, 210.0, [1.0; 4]);
    assert_eq!(disabled.to_shader_params(), [10.0, 210.0, 0.0, 0.0]);
}

#[test]
fn extracts_lights_from_synthetic_placements_and_evaluates_ranking() {
    // Construct a synthetic EntityPlacement with 1 DirectionalLightZone, 2 PointLights, 1 SpotLight.
    // Tables layout:
    //   0x00..0x3c: header (60 bytes)
    //   0x3c..: 3 entities (36 bytes) -> end 0x60
    //   0x60..: name_offs (12 bytes) -> end 0x6c
    //   0x6c..: names ("dir\0pt\0spot\0") -> 13 bytes -> pad to 0x80
    //   0x80..: 3 matrices (192 bytes) -> end 0x140
    //   0x140..: vec3 table (8 vec3s = 96 bytes) -> end 0x1a0
    //   0x1a0..: prop lists
    let mut vec3s: Vec<[f32; 3]> = Vec::new();
    let mut add_v3 = |v: [f32; 3]| -> u32 {
        let byte_off = (vec3s.len() * 12) as u32;
        vec3s.push(v);
        byte_off
    };

    // Dir zone (class 5)
    let dir_aabb = add_v3([20.0, 20.0, 20.0]);
    let dir_vec = add_v3([1.0, 0.0, 0.0]); // RH +X -> D3D9 -X, toward_light = +X
    let dir_amb = add_v3([0.1, 0.2, 0.3]);
    let dir_col = add_v3([0.8, 0.6, 0.4]);

    // Point light (class 6)
    let pt_aabb = add_v3([15.0, 15.0, 15.0]);
    let pt_col = add_v3([1.0, 0.5, 0.0]);
    let pt_pos = add_v3([4.0, 2.0, -3.0]); // RH -> D3D9 [-4, 2, -3]

    // Spot light (class 7)
    let sp_col = add_v3([0.2, 0.8, 1.0]);
    let sp_aabb = add_v3([15.0, 15.0, 15.0]);
    let sp_dir = add_v3([0.0, -1.0, 0.0]);
    let sp_pos = add_v3([-2.0, 5.0, 1.0]); // RH -> D3D9 [2, 5, 1]

    let vec3_byte_len = vec3s.len() * 12;
    let prop_base = (0x140 + vec3_byte_len + 15) & !15;
    let mut prop_bytes = Vec::new();
    let mut write_list = |props: &[(u32, u32, i32, i32)]| -> u32 {
        let list_off = (prop_base + prop_bytes.len()) as u32;
        prop_bytes.extend_from_slice(&(props.len() as u32).to_le_bytes());
        prop_bytes.extend_from_slice(&(list_off + 8).to_le_bytes());
        for &(pt, rv, ow, mm) in props {
            push_prop(&mut prop_bytes, -1, pt, rv, ow, mm);
        }
        list_off
    };

    let dir_plist = write_list(&[
        (3, 0, 5, -1),
        (9, dir_aabb, 5, 0),
        (9, dir_vec, 5, 1),
        (9, dir_amb, 5, 2),
        (9, dir_col, 5, 3),
    ]);
    let pt_plist = write_list(&[
        (3, 1, 6, -1),
        (9, pt_aabb, 6, 0),
        (9, pt_col, 6, 1),
        (9, pt_pos, 6, 2),
        (7, 0.5_f32.to_bits(), 6, 6),
        (7, 4.0_f32.to_bits(), 6, 7),
        (15, 2, 6, 8), // Steep
    ]);
    let sp_plist = write_list(&[
        (3, 2, 7, -1),
        (9, sp_col, 7, 0),
        (9, sp_aabb, 7, 1),
        (9, sp_dir, 7, 2),
        (9, sp_pos, 7, 3),
        (7, 30.0_f32.to_bits(), 7, 6),
        (15, 1, 7, 7), // Cos
    ]);

    let total_len = prop_base + prop_bytes.len();
    let mut payload = vec![0_u8; total_len];
    put_u32(&mut payload, 0x00, 3);
    put_u32(&mut payload, 0x04, 0x3c);
    put_u32(&mut payload, 0x10, 0x60);
    put_u32(&mut payload, 0x14, 0x6c);
    put_u32(&mut payload, 0x18, 13);
    put_u32(&mut payload, 0x1c, 0x80);
    put_u32(&mut payload, 0x24, 0x140);

    // Entities
    put_u32(&mut payload, 0x3c, 5);
    put_u32(&mut payload, 0x40, 0);
    put_u32(&mut payload, 0x44, dir_plist);
    put_u32(&mut payload, 0x48, 6);
    put_u32(&mut payload, 0x4c, 1);
    put_u32(&mut payload, 0x50, pt_plist);
    put_u32(&mut payload, 0x54, 7);
    put_u32(&mut payload, 0x58, 2);
    put_u32(&mut payload, 0x5c, sp_plist);

    put_u32(&mut payload, 0x60, 0);
    put_u32(&mut payload, 0x64, 4);
    put_u32(&mut payload, 0x68, 7);
    payload[0x6c..0x79].copy_from_slice(b"dir\0pt\0spot\0\0");

    // 3 identity matrices with RH translations at [10,0,0], [4,2,-3], [-2,5,1]
    for (idx, pos) in [[10.0_f32, 0.0, 0.0], [4.0, 2.0, -3.0], [-2.0, 5.0, 1.0]]
        .iter()
        .enumerate()
    {
        let moff = 0x80 + idx * 64;
        for d in 0..4 {
            payload[moff + d * 20..moff + d * 20 + 4].copy_from_slice(&1.0_f32.to_le_bytes());
        }
        for (c, v) in pos.iter().enumerate() {
            payload[moff + 48 + c * 4..moff + 48 + c * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
    }
    for (i, v) in vec3s.iter().enumerate() {
        let off = 0x140 + i * 12;
        for c in 0..3 {
            payload[off + c * 4..off + c * 4 + 4].copy_from_slice(&v[c].to_le_bytes());
        }
    }
    assert!(0x140 + vec3_byte_len <= prop_base);
    payload[prop_base..].copy_from_slice(&prop_bytes);

    let bytes = hunk("EntityPlacement", "synth_lights", &[(0x101009, &payload)]);
    let hf = HunkFile::parse(&bytes).unwrap();
    let res = hf.resources().next().unwrap().unwrap();
    let placement = EntityPlacement::parse(&res).unwrap();

    let defaults = LevelLightingDefaults {
        fog: FogState::from_argb(FogMode::Linear, 5.0, 55.0, [1.0, 0.2, 0.4, 0.6]),
        ambient_rgb: [0.05, 0.05, 0.05],
        directional_dir_d3d9: [0.0, -1.0, 0.0],
        directional_rgb: [0.2, 0.2, 0.2],
    };
    let scene = SceneLighting::from_placements(&placement, defaults).unwrap();
    assert_eq!(scene.directional_zones.len(), 1);
    assert_eq!(scene.point_lights.len(), 1);
    assert_eq!(scene.spot_lights.len(), 1);

    // RH [1,0,0] -> D3D9 [-1,0,0]; RH [4,2,-3] -> D3D9 [-4,2,-3]; RH [-2,5,1] -> D3D9 [2,5,1]
    assert_eq!(scene.directional_zones[0].direction_d3d9, [-1.0, 0.0, 0.0]);
    assert_eq!(scene.point_lights[0].position_d3d9, [-4.0, 2.0, -3.0]);
    assert_eq!(scene.spot_lights[0].position_d3d9, [2.0, 5.0, 1.0]);

    // Evaluate inside the directional zone (center D3D9 [-10,0,0], extent 20 -> covers [-4, 0, 0])
    let eval_inside = scene.evaluate_at([-4.0, 0.0, 0.0], 0.0);
    assert_eq!(eval_inside.ambient_rgb, [0.1, 0.2, 0.3]);
    assert_eq!(eval_inside.directional_toward_light, [1.0, 0.0, 0.0]);
    approx_eq(eval_inside.sh.evaluate([1.0, 0.0, 0.0])[0], 0.8, 1e-5);
    assert_eq!(eval_inside.fog, defaults.fog);
    // Point light at [-4, 2, -3] is closer/stronger than spot at [2, 5, 1]
    assert_eq!(eval_inside.dynamic_lights[0].position, [-4.0, 2.0, -3.0]);
    assert_eq!(eval_inside.dynamic_lights[1].position, [2.0, 5.0, 1.0]);

    // Evaluate outside all zones -> falls back to level defaults and excludes out-of-AABB dynamic lights
    let eval_outside = scene.evaluate_at([100.0, 0.0, 0.0], 0.0);
    assert_eq!(eval_outside.ambient_rgb, defaults.ambient_rgb);
    assert_eq!(eval_outside.directional_toward_light, [0.0, 1.0, 0.0]);
    assert_eq!(eval_outside.dynamic_lights[0].colour, [0.0, 0.0, 0.0]);
    assert_eq!(eval_outside.dynamic_lights[1].colour, [0.0, 0.0, 0.0]);
}

#[test]
fn parses_synthetic_entity_template_level_descriptor() {
    // Synthetic EntityTemplate with class_count = 167, class 166 default props + 1 level instance.
    let strings = b"E2_L1\0hunkfiles|E2_L1.files\0";
    let vec3s = [
        [-0.6_f32, -0.8, 0.0], // idx 0: default dir (RH)
        [0.3, 0.3, 0.3],       // idx 12: default ambient
        [0.65, 0.84, 1.0],     // idx 24: default light color
    ];
    let vec4s = [
        [0.0_f32, 0.1, 0.1, 0.1],  // idx 0: default fog argb
        [1.0_f32, 0.3, 0.2, 0.09], // idx 16: E2_L1 fog argb
    ];

    let classes_off = 0x50usize;
    let class_table_size = 167 * 32;
    let strings_off = classes_off + class_table_size;
    let vec3_off = strings_off + strings.len();
    let vec4_off = vec3_off + vec3s.len() * 12;
    let default_props_off = vec4_off + vec4s.len() * 16;
    let mut prop_blob = Vec::new();
    let def_arr_off = default_props_off + 8;
    prop_blob.extend_from_slice(&6_u32.to_le_bytes());
    prop_blob.extend_from_slice(&(def_arr_off as u32).to_le_bytes());
    push_prop(&mut prop_blob, 0, 15, 1, 166, 0); // fog = Linear
    push_prop(&mut prop_blob, 0, 9, 12, 166, 23); // ambient
    push_prop(&mut prop_blob, 0, 9, 0, 166, 24); // light dir
    push_prop(&mut prop_blob, 0, 9, 24, 166, 25); // light col
    push_prop(&mut prop_blob, 0, 7, 100.0_f32.to_bits(), 166, 26); // fog start
    push_prop(&mut prop_blob, 0, 7, 800.0_f32.to_bits(), 166, 27); // fog end

    let templates_off = default_props_off + prop_blob.len();
    let inst_props_off = templates_off + 16; // 1 slot (8 bytes) + padding/next
    let mut inst_blob = Vec::new();
    let inst_arr_off = inst_props_off + 8;
    inst_blob.extend_from_slice(&5_u32.to_le_bytes());
    inst_blob.extend_from_slice(&(inst_arr_off as u32).to_le_bytes());
    push_prop(&mut inst_blob, 0, 11, 6, 166, 5); // hunk_filename
    push_prop(&mut inst_blob, 0, 11, 0, 166, 6); // placement_filename = E2_L1
    push_prop(&mut inst_blob, 0, 7, 0.2_f32.to_bits(), 166, 26); // fog start
    push_prop(&mut inst_blob, 0, 7, 450.0_f32.to_bits(), 166, 27); // fog end
    push_prop(&mut inst_blob, 0, 10, 16, 166, 28); // fog argb

    let mut payload = vec![0_u8; inst_props_off + inst_blob.len()];
    put_u32(&mut payload, 0x00, 167);
    put_u32(&mut payload, 0x04, classes_off as u32);
    put_u32(&mut payload, 0x38, vec3_off as u32);
    put_u32(&mut payload, 0x3c, vec4_off as u32);
    put_u32(&mut payload, 0x44, templates_off as u32);
    put_u32(&mut payload, 0x48, strings_off as u32);
    put_u32(
        &mut payload,
        classes_off + 166 * 32 + 4,
        default_props_off as u32,
    );

    payload[strings_off..strings_off + strings.len()].copy_from_slice(strings);
    for (i, v) in vec3s.iter().enumerate() {
        for (c, val) in v.iter().enumerate() {
            let o = vec3_off + i * 12 + c * 4;
            payload[o..o + 4].copy_from_slice(&val.to_le_bytes());
        }
    }
    for (i, v) in vec4s.iter().enumerate() {
        for (c, val) in v.iter().enumerate() {
            let o = vec4_off + i * 16 + c * 4;
            payload[o..o + 4].copy_from_slice(&val.to_le_bytes());
        }
    }
    payload[default_props_off..default_props_off + prop_blob.len()].copy_from_slice(&prop_blob);
    put_u32(&mut payload, templates_off, inst_props_off as u32);
    put_u32(&mut payload, templates_off + 4, 166);
    payload[inst_props_off..inst_props_off + inst_blob.len()].copy_from_slice(&inst_blob);

    let bytes = hunk("EntityTemplate", "template", &[(0x041008, &payload)]);
    let hf = HunkFile::parse(&bytes).unwrap();
    let res = hf.resources().next().unwrap().unwrap();

    let found = LevelLightingDefaults::from_entity_template(&res, "e2_l1_load_01")
        .unwrap()
        .expect("should match E2_L1");
    assert_eq!(found.fog.mode, FogMode::Linear);
    approx_eq(found.fog.start, 0.2, 1e-6);
    approx_eq(found.fog.end, 450.0, 1e-6);
    assert_eq!(found.fog.colour_rgba, [0.3, 0.2, 0.09, 1.0]);
    assert_eq!(found.ambient_rgb, [0.3, 0.3, 0.3]);
    approx_eq(found.directional_dir_d3d9[0], 0.6, 1e-5);
    approx_eq(found.directional_dir_d3d9[1], -0.8, 1e-5);
}

#[test]
fn blends_two_overlapping_directional_zones_and_ranks_three_lights() {
    let scene = SceneLighting {
        defaults: LevelLightingDefaults::default(),
        directional_zones: vec![
            DirectionalLightZone {
                entity_index: 0,
                aabb_center_d3d9: [0.0; 3],
                aabb_half_extents: [10.0; 3],
                direction_d3d9: [0.0, -1.0, 0.0],
                ambient_rgb: [0.2, 0.2, 0.2],
                directional_rgb: [1.0, 0.0, 0.0],
                lights_level: true,
                enabled: true,
            },
            DirectionalLightZone {
                entity_index: 1,
                aabb_center_d3d9: [1.0, 0.0, 0.0],
                aabb_half_extents: [10.0; 3],
                direction_d3d9: [1.0, 0.0, 0.0],
                ambient_rgb: [0.4, 0.4, 0.4],
                directional_rgb: [0.0, 1.0, 0.0],
                lights_level: true,
                enabled: true,
            },
        ],
        point_lights: (0..4)
            .map(|idx| PointLight {
                entity_index: 10 + idx,
                aabb_center_d3d9: [0.0; 3],
                aabb_half_extents: [50.0; 3],
                position_d3d9: [(idx as f32 + 1.0) * 3.0, 0.0, 0.0],
                colour_rgb: [1.0; 3],
                func_colour_0: [1.0; 3],
                func_colour_1: [1.0; 3],
                reference_brightness: 0.5,
                reference_distance: 4.0,
                distance_func: DistanceFalloff::Medium,
                pulse_func: LightPulseFunc::None,
                func_frequency: 0.2,
                lights_level: true,
                enabled: true,
            })
            .collect(),
        spot_lights: vec![SpotLight {
            entity_index: 99,
            aabb_center_d3d9: [0.0; 3],
            aabb_half_extents: [50.0; 3],
            position_d3d9: [0.5, 0.0, 0.0],
            direction_d3d9: [-1.0, 0.0, 0.0],
            colour_rgb: [0.9, 0.9, 0.9],
            cutoff_angle_deg: 45.0,
            angle_func: AngleFalloff::Cos,
            reference_brightness: 0.5,
            reference_distance: 4.0,
            distance_func: DistanceFalloff::Medium,
            lights_level: true,
            enabled: false, // disabled should be excluded
        }],
    };

    let eval = scene.evaluate_at([0.0; 3], 0.0);
    approx_eq(eval.ambient_rgb[0], 0.3, 1e-5);
    assert_eq!(eval.dynamic_lights[0].position, [3.0, 0.0, 0.0]);
    assert_eq!(eval.dynamic_lights[1].position, [6.0, 0.0, 0.0]);
    assert_eq!(eval.dynamic_lights[2].position, [9.0, 0.0, 0.0]);
}
