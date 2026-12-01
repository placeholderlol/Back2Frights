use back2frights_packfile::assets::{
    EntityPlacement, HunkFile, PIN_LEVEL_STARTUP, PIN_REGION_CREATE_DATA, PIN_REGION_CRITICAL_LOAD,
    PIN_REGION_LOAD, PIN_REGION_REF_LOAD, PIN_REGION_REF_UNLOAD, PIN_REGION_UNLOAD,
    PIN_TRIGGER_ENTER, PIN_TRIGGER_EXIT, RegionAction, RegionController, RegionError, RegionGraph,
    TriggerEvent, TriggerRegionLink,
};

fn chunk(out: &mut Vec<u8>, tag: u32, payload: &[u8]) {
    out.extend((payload.len() as u32).to_le_bytes());
    out.extend(tag.to_le_bytes());
    out.extend(payload);
}

fn hunk_placement(name: &str, payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    chunk(&mut bytes, 0x40070, &[0; 0x250]);
    let mut descriptor = vec![0; 4];
    descriptor.extend(1_u16.to_le_bytes());
    for s in ["EntityPlacement", name] {
        descriptor.extend(((s.len() + 1) as u16).to_le_bytes());
    }
    for s in ["EntityPlacement", name] {
        descriptor.extend(s.as_bytes());
        descriptor.push(0);
    }
    chunk(&mut bytes, 0x40071, &descriptor);
    chunk(&mut bytes, 0x102009, payload);
    chunk(&mut bytes, 0x40072, &[]);
    bytes
}

struct PlacementBuilder {
    buf: Vec<u8>,
    entity_names: Vec<u8>,
    entity_name_offsets: Vec<u32>,
    prop_strings: Vec<u8>,
    matrices: Vec<[f32; 16]>,
    vec4s: Vec<[f32; 4]>,
    entities: Vec<(u32, u32, u32)>,
    links: Vec<[u32; 8]>,
}

enum PropDef<'a> {
    EntityRef(i16),
    Transform([f32; 16]),
    Bool(bool),
    U32(u32),
    Vec4([f32; 4]),
    Str(&'a str),
    Enum(u32),
}

impl PlacementBuilder {
    fn new() -> Self {
        Self {
            buf: vec![0; 60],
            entity_names: Vec::new(),
            entity_name_offsets: Vec::new(),
            prop_strings: Vec::new(),
            matrices: Vec::new(),
            vec4s: Vec::new(),
            entities: Vec::new(),
            links: Vec::new(),
        }
    }

    fn add_entity(
        &mut self,
        class_index: u32,
        name: &str,
        props: &[(i32, i32, PropDef<'_>)],
    ) -> usize {
        let name_off = self.entity_names.len() as u32;
        self.entity_names.extend_from_slice(name.as_bytes());
        self.entity_names.push(0);
        let name_idx = self.entity_name_offsets.len() as u32;
        self.entity_name_offsets.push(name_off);

        let prop_list_off = if props.is_empty() {
            0
        } else {
            let list_off = self.buf.len() as u32;
            let entries_off = list_off + 8;
            self.buf
                .extend_from_slice(&(props.len() as u32).to_le_bytes());
            self.buf.extend_from_slice(&entries_off.to_le_bytes());
            for &(owner_cls, midx, ref val) in props {
                let (name_offset, prop_type, raw_value): (i32, u32, u32) = match val {
                    PropDef::EntityRef(idx) => (0, 2, u32::from(*idx as u16)),
                    PropDef::Transform(m) => {
                        let pool_idx = self.matrices.len() as u32;
                        self.matrices.push(*m);
                        (-2, 3, pool_idx)
                    }
                    PropDef::Bool(b) => (0, 4, u32::from(*b)),
                    PropDef::U32(u) => (0, 5, *u),
                    PropDef::Vec4(v) => {
                        let off = (self.vec4s.len() * 16) as u32;
                        self.vec4s.push(*v);
                        (0, 10, off)
                    }
                    PropDef::Str(s) => {
                        let off = self.prop_strings.len() as u32;
                        self.prop_strings.extend_from_slice(s.as_bytes());
                        self.prop_strings.push(0);
                        (0, 11, off)
                    }
                    PropDef::Enum(e) => (0, 15, *e),
                };
                self.buf.extend_from_slice(&name_offset.to_le_bytes());
                self.buf.extend_from_slice(&prop_type.to_le_bytes());
                self.buf.extend_from_slice(&raw_value.to_le_bytes());
                self.buf.extend_from_slice(&owner_cls.to_le_bytes());
                self.buf.extend_from_slice(&midx.to_le_bytes());
            }
            list_off
        };

        let idx = self.entities.len();
        self.entities.push((class_index, name_idx, prop_list_off));
        idx
    }

    fn add_link(&mut self, src: u32, src_pin: u32, dst: u32, dst_pin: u32) {
        self.links.push([src, 0, src_pin, 0, dst, 0, dst_pin, 0]);
    }

    fn build(mut self) -> Vec<u8> {
        let entities_off = self.buf.len() as u32;
        for (cls, nidx, poff) in &self.entities {
            self.buf.extend_from_slice(&cls.to_le_bytes());
            self.buf.extend_from_slice(&nidx.to_le_bytes());
            self.buf.extend_from_slice(&poff.to_le_bytes());
        }

        let links_off = self.buf.len() as u32;
        for words in &self.links {
            for w in words {
                self.buf.extend_from_slice(&w.to_le_bytes());
            }
        }

        let name_offs_off = self.buf.len() as u32;
        for off in &self.entity_name_offsets {
            self.buf.extend_from_slice(&off.to_le_bytes());
        }

        let names_off = self.buf.len() as u32;
        let names_size = self.entity_names.len() as u32;
        self.buf.extend_from_slice(&self.entity_names);

        let pstr_off = self.buf.len() as u32;
        let pstr_size = self.prop_strings.len() as u32;
        self.buf.extend_from_slice(&self.prop_strings);

        while !self.buf.len().is_multiple_of(16) {
            self.buf.push(0);
        }
        let matrices_off = self.buf.len() as u32;
        for m in &self.matrices {
            for f in m {
                self.buf.extend_from_slice(&f.to_le_bytes());
            }
        }

        let vec4_off = self.buf.len() as u32;
        for v in &self.vec4s {
            for f in v {
                self.buf.extend_from_slice(&f.to_le_bytes());
            }
        }

        let put = |buf: &mut [u8], at: usize, v: u32| {
            buf[at..at + 4].copy_from_slice(&v.to_le_bytes());
        };
        put(&mut self.buf, 0x00, self.entities.len() as u32);
        put(&mut self.buf, 0x04, entities_off);
        put(&mut self.buf, 0x08, self.links.len() as u32);
        put(&mut self.buf, 0x0c, links_off);
        put(&mut self.buf, 0x10, name_offs_off);
        put(&mut self.buf, 0x14, names_off);
        put(&mut self.buf, 0x18, names_size);
        put(&mut self.buf, 0x1c, matrices_off);
        put(&mut self.buf, 0x28, vec4_off);
        put(&mut self.buf, 0x34, pstr_off);
        put(&mut self.buf, 0x38, pstr_size);

        hunk_placement("synthetic_level", &self.buf)
    }
}

fn rh_translation(x: f32, y: f32, z: f32) -> [f32; 16] {
    [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        x, y, z, 1.0, //
    ]
}

fn rh_rot_y_translation(angle_rad: f32, x: f32, y: f32, z: f32) -> [f32; 16] {
    let (s, c) = angle_rad.sin_cos();
    [
        c, 0.0, -s, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        s, 0.0, c, 0.0, //
        x, y, z, 1.0, //
    ]
}

fn parse_graph(bytes: &[u8]) -> Result<RegionGraph, RegionError> {
    let hunk = HunkFile::parse(bytes).unwrap();
    let res = hunk.resources().next().unwrap().unwrap();
    let placement = EntityPlacement::parse(&res).unwrap();
    RegionGraph::from_placement(&placement)
}

#[test]
fn parses_region_graph_and_initial_active_regions() {
    let mut b = PlacementBuilder::new();
    let r0 = b.add_entity(
        110,
        "Region0",
        &[
            (110, 0, PropDef::Str("Zone_A")),
            (110, 1, PropDef::Str("Zone_A_Set")),
            (110, 2, PropDef::Bool(false)),
            (110, 3, PropDef::Bool(true)),
        ],
    );
    let _r1 = b.add_entity(
        110,
        "Region1",
        &[
            (110, 0, PropDef::Str("Zone_B")),
            (110, 3, PropDef::Bool(false)),
            (110, 10, PropDef::Bool(true)),
        ],
    );
    let r2 = b.add_entity(110, "Region2", &[(110, 0, PropDef::Str("Zone_C"))]);
    let _lvl = b.add_entity(125, "Level", &[(111, 0, PropDef::EntityRef(r0 as i16))]);
    let trig = b.add_entity(
        1,
        "TriggerLoadC",
        &[
            (1, -1, PropDef::Transform(rh_translation(-10.0, 0.0, 20.0))),
            (1, 2, PropDef::Vec4([2.0, 3.0, 4.0, 0.0])),
        ],
    );
    b.add_link(
        trig as u32,
        PIN_TRIGGER_ENTER,
        r2 as u32,
        PIN_REGION_CRITICAL_LOAD,
    );
    b.add_link(trig as u32, PIN_TRIGGER_EXIT, r2 as u32, PIN_REGION_UNLOAD);

    let bytes = b.build();
    let graph = parse_graph(&bytes).unwrap();
    assert_eq!(graph.first_region, Some(0));
    assert_eq!(graph.regions.len(), 3);
    assert_eq!(graph.regions[0].filename, "Zone_A");
    assert_eq!(
        graph.regions[0].placement_set_filename.as_deref(),
        Some("Zone_A_Set")
    );
    assert!(!graph.regions[0].create_physics);
    assert!(graph.regions[0].can_start_in);
    assert!(!graph.regions[0].first_load_region);
    assert!(graph.regions[1].first_load_region);
    assert!(!graph.regions[1].can_start_in);
    assert!(graph.regions[2].create_physics);
    assert_eq!(graph.find_region_index("zone_a_set"), Some(0));
    assert_eq!(graph.find_region_index("ZONE_B"), Some(1));
    assert_eq!(graph.find_region_index("missing"), None);

    assert_eq!(graph.triggers.len(), 1);
    assert_eq!(
        graph.triggers[0].links,
        vec![
            TriggerRegionLink {
                event: TriggerEvent::Enter,
                region_index: 2,
                action: RegionAction::CriticalLoad,
            },
            TriggerRegionLink {
                event: TriggerEvent::Exit,
                region_index: 2,
                action: RegionAction::Unload,
            },
        ]
    );

    let mut ctrl = RegionController::new(graph);
    assert_eq!(ctrl.active_regions(), &[true, true, false]);

    // RH translation X=-10 maps to D3D9 X=+10.
    let enter = ctrl.update_position([10.5, 1.0, 21.0]);
    assert_eq!(enter.len(), 1);
    assert_eq!(enter[0].event, TriggerEvent::Enter);
    assert_eq!(enter[0].action, RegionAction::CriticalLoad);
    assert!(enter[0].now_active);
    assert_eq!(ctrl.active_regions(), &[true, true, true]);

    // Stay inside -> no duplicate transitions.
    assert!(ctrl.update_position([11.0, 0.0, 19.0]).is_empty());

    // Exit -> unloads Zone_C.
    let exit = ctrl.update_position([15.0, 0.0, 20.0]);
    assert_eq!(exit.len(), 1);
    assert_eq!(exit[0].event, TriggerEvent::Exit);
    assert_eq!(exit[0].action, RegionAction::Unload);
    assert!(!exit[0].now_active);
    assert_eq!(ctrl.active_regions(), &[true, true, false]);
}

#[test]
fn handles_startup_links_refcounts_and_loop_counts() {
    let mut b = PlacementBuilder::new();
    let r0 = b.add_entity(110, "R0", &[(110, 0, PropDef::Str("Start"))]);
    let r1 = b.add_entity(110, "R1", &[(110, 0, PropDef::Str("Backdrop"))]);
    let r2 = b.add_entity(110, "R2", &[(110, 0, PropDef::Str("Hall"))]);
    let lvl = b.add_entity(125, "Lvl", &[(111, 0, PropDef::EntityRef(r0 as i16))]);
    b.add_link(lvl as u32, PIN_LEVEL_STARTUP, r1 as u32, PIN_REGION_LOAD);

    // Two overlapping ref-counted triggers for R2.
    let t_a = b.add_entity(
        1,
        "T_A",
        &[
            (1, -1, PropDef::Transform(rh_translation(0.0, 0.0, 0.0))),
            (1, 2, PropDef::Vec4([4.0, 2.0, 2.0, 0.0])),
        ],
    );
    let t_b = b.add_entity(
        1,
        "T_B",
        &[
            (1, -1, PropDef::Transform(rh_translation(-5.0, 0.0, 0.0))),
            (1, 2, PropDef::Vec4([4.0, 2.0, 2.0, 0.0])),
        ],
    );
    // One-shot Enter unload trigger for R0 (`m_uLoop = 1`, `m_eLoopCountType = 1`).
    let t_once = b.add_entity(
        1,
        "T_Once",
        &[
            (1, -1, PropDef::Transform(rh_translation(-20.0, 0.0, 0.0))),
            (1, 1, PropDef::U32(1)),
            (1, 2, PropDef::Vec4([1.0, 1.0, 1.0, 0.0])),
            (1, 4, PropDef::Enum(1)),
        ],
    );
    // Inactive trigger should never fire.
    let t_off = b.add_entity(
        1,
        "T_Off",
        &[
            (1, -1, PropDef::Transform(rh_translation(-30.0, 0.0, 0.0))),
            (1, 0, PropDef::Bool(false)),
            (1, 2, PropDef::Vec4([2.0, 2.0, 2.0, 0.0])),
        ],
    );

    b.add_link(
        t_a as u32,
        PIN_TRIGGER_ENTER,
        r2 as u32,
        PIN_REGION_REF_LOAD,
    );
    b.add_link(
        t_a as u32,
        PIN_TRIGGER_EXIT,
        r2 as u32,
        PIN_REGION_REF_UNLOAD,
    );
    b.add_link(
        t_b as u32,
        PIN_TRIGGER_ENTER,
        r2 as u32,
        PIN_REGION_REF_LOAD,
    );
    b.add_link(
        t_b as u32,
        PIN_TRIGGER_EXIT,
        r2 as u32,
        PIN_REGION_REF_UNLOAD,
    );
    b.add_link(
        t_once as u32,
        PIN_TRIGGER_ENTER,
        r0 as u32,
        PIN_REGION_UNLOAD,
    );
    b.add_link(
        t_off as u32,
        PIN_TRIGGER_ENTER,
        r1 as u32,
        PIN_REGION_UNLOAD,
    );

    let graph = parse_graph(&b.build()).unwrap();
    let mut ctrl = RegionController::new(graph);
    assert_eq!(ctrl.active_regions(), &[true, true, false]);

    // Enter A only: ref_count[2] = 1
    ctrl.update_position([0.0, 0.0, 0.0]);
    assert_eq!(ctrl.active_regions(), &[true, true, true]);
    assert_eq!(ctrl.region_ref_counts(), &[0, 0, 1]);

    // Move into overlap A & B at D3D9 X=3: ref_count[2] = 2
    ctrl.update_position([3.0, 0.0, 0.0]);
    assert_eq!(ctrl.region_ref_counts(), &[0, 0, 2]);
    assert!(ctrl.active_regions()[2]);

    // Exit A into B only at D3D9 X=6: ref_count[2] = 1 -> stays active!
    ctrl.update_position([6.0, 0.0, 0.0]);
    assert_eq!(ctrl.region_ref_counts(), &[0, 0, 1]);
    assert!(ctrl.active_regions()[2]);

    // Exit B at D3D9 X=12: ref_count[2] = 0 -> unloads!
    ctrl.update_position([12.0, 0.0, 0.0]);
    assert_eq!(ctrl.region_ref_counts(), &[0, 0, 0]);
    assert!(!ctrl.active_regions()[2]);

    // Enter one-shot unload trigger at D3D9 X=20 -> unloads R0 and deactivates trigger.
    let ev = ctrl.update_position([20.0, 0.0, 0.0]);
    assert_eq!(ev.len(), 1);
    assert!(!ctrl.active_regions()[0]);
    assert!(!ctrl.active_triggers()[2]);
    assert_eq!(ctrl.remaining_loops()[2], 0);

    // Inactive trigger at D3D9 X=30 does not unload R1.
    let ev_off = ctrl.update_position([30.0, 0.0, 0.0]);
    assert!(ev_off.is_empty());
    assert!(ctrl.active_regions()[1]);
}

#[test]
fn tests_rotated_obb_containment_sphere_and_corners() {
    let mut b = PlacementBuilder::new();
    // 45-degree Y rotation around D3D9 position (10, 2, -5), half-extents (4, 1, 1).
    let angle = std::f32::consts::FRAC_PI_4;
    b.add_entity(
        1,
        "RotatedTrigger",
        &[
            (
                1,
                -1,
                PropDef::Transform(rh_rot_y_translation(angle, -10.0, 2.0, -5.0)),
            ),
            (1, 2, PropDef::Vec4([4.0, 1.0, 1.0, 0.0])),
        ],
    );
    let graph = parse_graph(&b.build()).unwrap();
    let trig = &graph.triggers[0];

    // Along the rotated local X axis (`d = 3.5` from center `(10, 2, -5)`):
    // In D3D9 space, X-conjugation negates m[2] and m[8], flipping rotation direction cleanly.
    // Test a point 3.5 units along the trigger's own X axis (first row of transform_d3d9):
    let ux = [
        trig.transform_d3d9[0],
        trig.transform_d3d9[1],
        trig.transform_d3d9[2],
    ];
    let p_inside = [10.0 + ux[0] * 3.5, 2.0 + ux[1] * 3.5, -5.0 + ux[2] * 3.5];
    assert!(trig.contains_point(p_inside));

    // Point 3.5 units along world X from center is outside the narrow local Z axis (|3.5 * sin(45)| = 2.47 > 1.0).
    assert!(!trig.contains_point([13.5, 2.0, -5.0]));

    // Sphere test near face boundary.
    let uz = [
        trig.transform_d3d9[8],
        trig.transform_d3d9[9],
        trig.transform_d3d9[10],
    ];
    let outside_by_half = [10.0 + uz[0] * 1.5, 2.0 + uz[1] * 1.5, -5.0 + uz[2] * 1.5];
    assert!(!trig.contains_point(outside_by_half));
    assert!(!trig.intersects_sphere(outside_by_half, 0.4));
    assert!(trig.intersects_sphere(outside_by_half, 0.6));

    // All 8 world corners lie right on the OBB boundary and have positive centroid at (10, 2, -5).
    let corners = trig.world_corners();
    let sum = corners.iter().fold([0.0_f32; 3], |acc, c| {
        [acc[0] + c[0], acc[1] + c[1], acc[2] + c[2]]
    });
    assert!((sum[0] / 8.0 - 10.0).abs() < 1e-4);
    assert!((sum[1] / 8.0 - 2.0).abs() < 1e-4);
    assert!((sum[2] / 8.0 - (-5.0)).abs() < 1e-4);

    // Pin round-trips.
    assert_eq!(
        RegionAction::from_pin(PIN_REGION_CREATE_DATA),
        Some(RegionAction::CreateData)
    );
    assert_eq!(RegionAction::CreateData.pin(), PIN_REGION_CREATE_DATA);
    assert_eq!(TriggerEvent::Enter.pin(), PIN_TRIGGER_ENTER);
    assert_eq!(TriggerEvent::Exit.pin(), PIN_TRIGGER_EXIT);
}

#[test]
fn rejects_invalid_region_and_trigger_definitions() {
    // Missing region filename.
    let mut b1 = PlacementBuilder::new();
    b1.add_entity(110, "NamelessRegion", &[]);
    assert_eq!(
        parse_graph(&b1.build()),
        Err(RegionError::MissingRegionFilename { entity_index: 0 })
    );

    // Missing trigger transform.
    let mut b2 = PlacementBuilder::new();
    b2.add_entity(1, "NoXform", &[(1, 2, PropDef::Vec4([1.0, 1.0, 1.0, 0.0]))]);
    assert_eq!(
        parse_graph(&b2.build()),
        Err(RegionError::MissingTriggerTransform { entity_index: 0 })
    );

    // Singular trigger transform.
    let mut b3 = PlacementBuilder::new();
    b3.add_entity(1, "ZeroXform", &[(1, -1, PropDef::Transform([0.0; 16]))]);
    assert_eq!(
        parse_graph(&b3.build()),
        Err(RegionError::SingularTriggerTransform { entity_index: 0 })
    );

    // Out-of-range entity link.
    let mut b4 = PlacementBuilder::new();
    b4.add_entity(110, "R0", &[(110, 0, PropDef::Str("Zone_A"))]);
    b4.add_link(0, PIN_TRIGGER_ENTER, 99, PIN_REGION_LOAD);
    assert_eq!(
        parse_graph(&b4.build()),
        Err(RegionError::InvalidEntityReference { entity_index: 99 })
    );

    // Out-of-range m_pFirstLevelRegion.
    let mut b5 = PlacementBuilder::new();
    b5.add_entity(111, "Level", &[(111, 0, PropDef::EntityRef(7))]);
    assert_eq!(
        parse_graph(&b5.build()),
        Err(RegionError::InvalidEntityReference { entity_index: 7 })
    );
}

#[test]
fn handles_scaled_obb_and_exit_loop_counts() {
    let mut b = PlacementBuilder::new();
    let r0 = b.add_entity(110, "R0", &[(110, 0, PropDef::Str("Zone_0"))]);
    // Scaled transform (2x in X, 3x in Z) with default [1, 1, 1] half-extents -> effective [2, 1, 3].
    let scaled_m = [
        2.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 3.0, 0.0, //
        0.0, 0.0, 0.0, 1.0, //
    ];
    // m_uLoop = 1, m_eLoopCountType = 0 (default: count exits).
    let trig = b.add_entity(
        1,
        "ExitOnce",
        &[
            (1, -1, PropDef::Transform(scaled_m)),
            (1, 1, PropDef::U32(1)),
        ],
    );
    b.add_link(trig as u32, PIN_TRIGGER_ENTER, r0 as u32, PIN_REGION_LOAD);
    b.add_link(trig as u32, PIN_TRIGGER_EXIT, r0 as u32, PIN_REGION_UNLOAD);

    let graph = parse_graph(&b.build()).unwrap();
    assert!(graph.triggers[0].contains_point([1.9, 0.5, 2.9]));
    assert!(!graph.triggers[0].contains_point([2.1, 0.0, 0.0]));
    assert!(graph.triggers[0].intersects_sphere([2.4, 0.0, 0.0], 0.5));
    assert!(!graph.triggers[0].intersects_sphere([2.6, 0.0, 0.0], 0.5));

    let mut ctrl = RegionController::new(graph);
    // Enter does NOT decrement loop count when loop_count_type == 0.
    ctrl.update_position([0.0, 0.0, 0.0]);
    assert!(ctrl.active_regions()[0]);
    assert!(ctrl.active_triggers()[0]);
    assert_eq!(ctrl.remaining_loops()[0], 1);

    // Exit decrements loop count to 0 and deactivates trigger after firing Exit.
    ctrl.update_position([5.0, 0.0, 0.0]);
    assert!(!ctrl.active_regions()[0]);
    assert!(!ctrl.active_triggers()[0]);
    assert_eq!(ctrl.remaining_loops()[0], 0);
}
