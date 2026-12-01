use back2frights_packfile::assets::{
    AnimationClips, AnimationError, AnimationEvaluator, DefaultAnimationEvaluator, GraphicsError,
    HunkFile, Model, NodeHashEntry, PlaybackMode, TrackChannelMask, evaluate_skeleton_pose,
    parse_all_animation_clips, parse_animation_clip, skin_batch_vertices,
};

fn chunk(out: &mut Vec<u8>, tag: u32, payload: &[u8]) {
    out.extend((payload.len() as u32).to_le_bytes());
    out.extend(tag.to_le_bytes());
    out.extend(payload);
}

fn model_hunk(name: &str, children: &[(u32, &[u8])]) -> Vec<u8> {
    let mut bytes = Vec::new();
    chunk(&mut bytes, 0x40070, &[0; 0x250]);
    let mut header = vec![0; 4];
    header.extend((children.len() as u16).to_le_bytes());
    let class = "RenderModelTemplate";
    for string in [class, name] {
        header.extend(((string.len() + 1) as u16).to_le_bytes());
    }
    for string in [class, name] {
        header.extend(string.as_bytes());
        header.push(0);
    }
    chunk(&mut bytes, 0x40071, &header);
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

fn identity() -> [f32; 16] {
    [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ]
}

fn translation(x: f32, y: f32, z: f32) -> [f32; 16] {
    [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        x, y, z, 1.0,
    ]
}

fn assert_vec3_close(actual: [f32; 3], expected: [f32; 3], eps: f32) {
    for i in 0..3 {
        assert!(
            (actual[i] - expected[i]).abs() <= eps,
            "axis {i}: got {}, expected {}",
            actual[i],
            expected[i]
        );
    }
}

fn assert_mat4_close(actual: &[f32; 16], expected: &[f32; 16], eps: f32) {
    for i in 0..16 {
        assert!(
            (actual[i] - expected[i]).abs() <= eps,
            "element {i}: got {}, expected {}",
            actual[i],
            expected[i]
        );
    }
}

struct TrackSpec<'a> {
    node_hash: u32,
    mask: u32,
    keyframes: &'a [(f32, &'a [u8])],
}

fn q14(q: [i16; 4]) -> [u8; 8] {
    let mut out = [0_u8; 8];
    for i in 0..4 {
        out[i * 2..i * 2 + 2].copy_from_slice(&q[i].to_le_bytes());
    }
    out
}

fn f32s<const N: usize>(vals: [f32; N]) -> Vec<u8> {
    let mut out = Vec::with_capacity(N * 4);
    for v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn build_animated_rig(
    tracks: &[TrackSpec<'_>],
    extra_names: &[&str],
    events: &[(f32, u32)],
    duration_sec: f32,
) -> Vec<u8> {
    // Skeleton with 9 nodes:
    //   node 0: root
    //   node 1..=7: children of node 0 (or chain for hierarchy test)
    //   node 8: untracked child of node 0 with bind translation (0, 5, 0)
    // Draw 0: skinned (1 bone -> node 2, 1 triangle)
    // Draw 1: rigid attached to node 8 (1 triangle)
    let node_count = 9usize;
    let mut d = vec![0_u8; 0x4c];

    // Buffer rows: 2 pairs (rigid 24-byte stride, skinned 32-byte stride)
    let buf_off = d.len();
    d.resize(buf_off + 40, 0);
    write_u32(&mut d, buf_off, 6); // pair 0: 3 indices * 2
    write_u32(&mut d, buf_off + 4, 72); // 3 vertices * 24
    write_u32(&mut d, buf_off + 8, 24);
    write_u32(&mut d, buf_off + 20, 6); // pair 1: 3 indices * 2
    write_u32(&mut d, buf_off + 24, 96); // 3 vertices * 32
    write_u32(&mut d, buf_off + 28, 32);

    // Node hashes (+0x2c): map hashes 0x1000 + i -> node i
    let hash_off = d.len();
    d.resize(hash_off + node_count * 8, 0);
    for i in 0..node_count {
        write_u32(&mut d, hash_off + i * 8, 0x1000 + i as u32);
        write_u32(&mut d, hash_off + i * 8 + 4, i as u32);
    }

    // Node parents (+0x34): node 0 is root (-1), node 2 has parent 1, others have parent 0
    let parents_off = d.len();
    d.resize(parents_off + node_count * 2, 0);
    write_i16(&mut d, parents_off, -1);
    for i in 1..node_count {
        let parent = if i == 2 { 1 } else { 0 };
        write_i16(&mut d, parents_off + i * 2, parent);
    }

    // Node local matrices (+0x38)
    let locals_off = d.len();
    d.resize(locals_off + node_count * 64, 0);
    for i in 0..node_count {
        let m = if i == 8 {
            translation(0.0, 5.0, 0.0)
        } else {
            identity()
        };
        write_mat4(&mut d, locals_off + i * 64, &m);
    }

    // Attachment (+0x28): draw 1 -> node 8
    let att_off = d.len();
    d.resize(att_off + 8, 0);
    write_u16(&mut d, att_off, 8);
    write_u16(&mut d, att_off + 2, 1);

    // 1 material (+0x44)
    let mat_off = d.len();
    d.resize(mat_off + 28, 0);
    let shader_str = push_cstr(&mut d, "diffuse");
    write_u32(&mut d, mat_off, shader_str);

    // 2 draw records (+0x24)
    let draw_off = d.len();
    d.resize(draw_off + 2 * 0x50, 0);
    let ptrs_off = d.len();
    d.resize(ptrs_off + 8, 0);
    write_u32(&mut d, ptrs_off, mat_off as u32);
    write_u32(&mut d, ptrs_off + 4, mat_off as u32);

    // Draw 0: skinned
    let skin_off = d.len();
    d.resize(skin_off + 24, 0);
    let pal_off = d.len();
    d.extend_from_slice(&[1, 0]); // palette [len=1, bone=0]
    let b2n_off = d.len();
    d.resize(b2n_off + 2, 0);
    write_u16(&mut d, b2n_off, 2); // bone 0 -> node 2
    let inv_bind_off = d.len();
    d.resize(inv_bind_off + 64, 0);
    write_mat4(&mut d, inv_bind_off, &identity());
    let skin_batch_off = d.len();
    d.resize(skin_batch_off + 28, 0);
    write_u32(&mut d, skin_batch_off + 4, 4); // TriangleList
    write_u32(&mut d, skin_batch_off + 8, 1); // 1 tri
    write_u32(&mut d, skin_batch_off + 24, 3);

    write_u16(&mut d, skin_off, 1); // bone_count
    write_u16(&mut d, skin_off + 2, 1); // max_weights
    write_u32(&mut d, skin_off + 4, pal_off as u32);
    write_u32(&mut d, skin_off + 8, b2n_off as u32);
    write_u32(&mut d, skin_off + 16, inv_bind_off as u32);
    write_u32(&mut d, skin_off + 20, skin_batch_off as u32);

    let d0_name = push_cstr(&mut d, "skinned_draw");
    write_u32(&mut d, draw_off + 0x20, 1); // flags & 1 (skinned)
    write_u16(&mut d, draw_off + 0x26, 1);
    write_u32(&mut d, draw_off + 0x3c, 1); // decl 1
    write_u32(&mut d, draw_off + 0x40, 1); // buf 1
    write_u32(&mut d, draw_off + 0x44, skin_off as u32);
    write_u32(&mut d, draw_off + 0x48, d0_name);
    write_u32(&mut d, draw_off + 0x4c, ptrs_off as u32);

    // Draw 1: rigid attached to node 8
    let rigid_batch_off = d.len();
    d.resize(rigid_batch_off + 28, 0);
    write_u32(&mut d, rigid_batch_off + 4, 4);
    write_u32(&mut d, rigid_batch_off + 8, 1);
    write_u32(&mut d, rigid_batch_off + 24, 3);
    let d1_name = push_cstr(&mut d, "rigid_draw");
    let d1 = draw_off + 0x50;
    write_u16(&mut d, d1 + 0x26, 1);
    write_u32(&mut d, d1 + 0x3c, 0);
    write_u32(&mut d, d1 + 0x40, 0);
    write_u32(&mut d, d1 + 0x44, rigid_batch_off as u32);
    write_u32(&mut d, d1 + 0x48, d1_name);
    write_u32(&mut d, d1 + 0x4c, (ptrs_off + 4) as u32);

    // Clip directory (+0x48): 1 clip
    let clip_off = d.len();
    d.resize(clip_off + 56, 0);

    // Extra channel string table (clip-relative)
    let extra_names_abs = d.len();
    for s in extra_names {
        push_cstr(&mut d, s);
    }
    let extra_names_rel = if extra_names.is_empty() {
        0
    } else {
        (extra_names_abs - clip_off) as u32
    };

    // Payloads
    let data_off = d.len();
    let mut track_key_offs = Vec::with_capacity(tracks.len());
    let mut track_payload_rels = Vec::with_capacity(tracks.len());
    for track in tracks {
        let mut rels = Vec::with_capacity(track.keyframes.len());
        for (_, payload) in track.keyframes {
            rels.push((d.len() - data_off) as u32);
            d.extend_from_slice(payload);
        }
        track_payload_rels.push(rels);
    }

    // Keyframe entry tables
    for (ti, track) in tracks.iter().enumerate() {
        track_key_offs.push(d.len() as u32);
        for (ki, (time_sec, _)) in track.keyframes.iter().enumerate() {
            d.extend_from_slice(&time_sec.to_le_bytes());
            d.extend_from_slice(&track_payload_rels[ti][ki].to_le_bytes());
        }
    }

    // Track headers
    let tracks_off = d.len();
    d.resize(tracks_off + tracks.len() * 16, 0);
    for (ti, track) in tracks.iter().enumerate() {
        let row = tracks_off + ti * 16;
        write_u32(&mut d, row, track.node_hash);
        write_u32(&mut d, row + 4, track.keyframes.len() as u32);
        write_u32(&mut d, row + 8, track.mask);
        write_u32(&mut d, row + 12, track_key_offs[ti]);
    }

    // Events (`o20`)
    let events_off = if events.is_empty() {
        0
    } else {
        let off = d.len();
        for &(t, id) in events {
            d.extend_from_slice(&t.to_le_bytes());
            d.extend_from_slice(&id.to_le_bytes());
        }
        off
    };

    // Populate clip header
    write_u32(&mut d, clip_off, 0xdead_beef);
    write_u32(&mut d, clip_off + 4, tracks.len() as u32);
    write_f32(&mut d, clip_off + 8, duration_sec);
    write_u32(&mut d, clip_off + 0x0c, 1);
    write_u32(&mut d, clip_off + 0x10, extra_names.len() as u32);
    write_u32(&mut d, clip_off + 0x14, extra_names_rel);
    write_u16(&mut d, clip_off + 0x18, 1);
    write_u16(&mut d, clip_off + 0x1a, events.len() as u16);
    write_u32(&mut d, clip_off + 0x1c, tracks_off as u32);
    write_u32(&mut d, clip_off + 0x20, events_off as u32);
    write_u32(&mut d, clip_off + 0x24, data_off as u32);
    d[clip_off + 0x28..clip_off + 0x28 + 9].copy_from_slice(b"test_clip");

    // Descriptor header
    write_u16(&mut d, 0x04, 2); // draw_count
    write_u16(&mut d, 0x06, node_count as u16);
    write_u16(&mut d, 0x08, 1); // attachment_count
    write_u16(&mut d, 0x0c, node_count as u16); // node_hash_count
    write_u16(&mut d, 0x10, 1); // clip_count
    write_u16(&mut d, 0x16, 2); // decl_count
    write_u16(&mut d, 0x18, 2); // buf_count
    write_u16(&mut d, 0x1a, 1); // mat_count
    write_u32(&mut d, 0x20, buf_off as u32);
    write_u32(&mut d, 0x24, draw_off as u32);
    write_u32(&mut d, 0x28, att_off as u32);
    write_u32(&mut d, 0x2c, hash_off as u32);
    write_u32(&mut d, 0x34, parents_off as u32);
    write_u32(&mut d, 0x38, locals_off as u32);
    write_u32(&mut d, 0x44, mat_off as u32);
    write_u32(&mut d, 0x48, clip_off as u32);

    // Vertex declarations (0x40052)
    let mut decls = Vec::new();
    for elem in [
        decl_elem(0, 0, 2, 0, 0),
        decl_elem(0, 12, 2, 3, 0),
        decl_end(),
        decl_elem(0, 0, 2, 0, 0),
        decl_elem(0, 12, 2, 3, 0),
        decl_elem(0, 24, 5, 2, 0), // BLENDINDICES
        decl_end(),
    ] {
        decls.extend_from_slice(&elem);
    }

    // Pair 0 (rigid): pos + normal (24 bytes)
    let mut vb0 = Vec::new();
    for pos in [[1.0_f32, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] {
        vb0.extend_from_slice(&f32s(pos));
        vb0.extend_from_slice(&f32s([0.0, 1.0, 0.0]));
    }
    let ib0: Vec<u8> = [0_u16, 1, 2]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();

    // Pair 1 (skinned): pos + normal + blend_indices (32 bytes)
    let mut vb1 = Vec::new();
    for pos in [[1.0_f32, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] {
        vb1.extend_from_slice(&f32s(pos));
        vb1.extend_from_slice(&f32s([0.0, 0.0, 1.0]));
        vb1.extend_from_slice(&[0_u8, 0, 0, 0, 0, 0, 0, 0]);
    }
    let ib1 = ib0.clone();

    model_hunk(
        "AnimFixture",
        &[
            (0x101050, &d),
            (0x040052, &decls),
            (0x040054, &vb0),
            (0x020055, &ib0),
            (0x040054, &vb1),
            (0x020055, &ib1),
        ],
    )
}

#[test]
fn parses_all_seven_channel_masks_and_events_deterministically() {
    let sin45_q14 = 11585_i16; // round(sin(45 deg) * 16384)
    let mut k_mask3_0 = f32s([1.0, 2.0, 3.0]);
    k_mask3_0.extend_from_slice(&f32s([2.0]));
    let mut k_mask3_1 = f32s([5.0, 6.0, 7.0]);
    k_mask3_1.extend_from_slice(&f32s([4.0]));

    let mut k_mask6_0 = q14([0, 0, 0, 16384]).to_vec();
    k_mask6_0.extend_from_slice(&f32s([2.0, 0.0, 0.0]));
    let mut k_mask6_1 = q14([0, 0, -sin45_q14, -sin45_q14]).to_vec(); // negative hemisphere of +90Z
    k_mask6_1.extend_from_slice(&f32s([6.0, 0.0, 0.0]));

    let mut k_mask7_0 = q14([0, 0, 0, 16384]).to_vec();
    k_mask7_0.extend_from_slice(&f32s([1.0, 2.0, 3.0, 1.0]));
    let mut k_mask7_1 = q14([0, 0, sin45_q14, sin45_q14]).to_vec();
    k_mask7_1.extend_from_slice(&f32s([3.0, 4.0, 5.0, 3.0]));

    let mut k_mask10_0 = f32s([0.0, 1.0, 0.0]);
    k_mask10_0.extend_from_slice(&f32s([1.0, 2.0, 3.0, 0.5]));
    let mut k_mask10_1 = f32s([0.0, 3.0, 0.0]);
    k_mask10_1.extend_from_slice(&f32s([5.0, 6.0, 7.0, 1.5]));

    let mut k_mask14_0 = q14([0, 0, 0, 16384]).to_vec();
    k_mask14_0.extend_from_slice(&f32s([0.0, 0.0, 4.0, 0.1, 0.2, 0.3, 0.4]));
    let mut k_mask14_1 = q14([0, 0, sin45_q14, sin45_q14]).to_vec();
    k_mask14_1.extend_from_slice(&f32s([0.0, 0.0, 8.0, 0.5, 0.6, 0.7, 0.8]));

    let k_mask1_0 = f32s([2.0]);
    let k_mask1_1 = f32s([6.0]);
    let k_mask8_0 = f32s([10.0, 20.0, 30.0, 40.0]);
    let k_mask8_1 = f32s([20.0, 30.0, 40.0, 50.0]);

    let tracks = [
        // Node 1 (mask 6): rotates 0 -> +90Z (with negative-hemisphere qb to test shortest-arc!)
        // and translates (2,0,0) -> (6,0,0) across t = 0.0 -> 0.5 -> 1.0
        TrackSpec {
            node_hash: 0x1001,
            mask: 6,
            keyframes: &[(0.0, &k_mask6_0), (0.5, &k_mask6_1), (1.0, &k_mask6_1)],
        },
        // Node 2 (mask 3): child of node 1! T + S only.
        TrackSpec {
            node_hash: 0x1002,
            mask: 3,
            keyframes: &[(0.0, &k_mask3_0), (1.0, &k_mask3_1)],
        },
        // Node 3 (mask 1): uniform scale only
        TrackSpec {
            node_hash: 0x1003,
            mask: 1,
            keyframes: &[(0.0, &k_mask1_0), (1.0, &k_mask1_1)],
        },
        // Node 4 (mask 7): R + T + S
        TrackSpec {
            node_hash: 0x1004,
            mask: 7,
            keyframes: &[(0.0, &k_mask7_0), (1.0, &k_mask7_1)],
        },
        // Node 5 (mask 8): extra only -> local matrix becomes identity
        TrackSpec {
            node_hash: 0x1005,
            mask: 8,
            keyframes: &[(0.0, &k_mask8_0), (1.0, &k_mask8_1)],
        },
        // Node 6 (mask 10): T + extra
        TrackSpec {
            node_hash: 0x1006,
            mask: 10,
            keyframes: &[(0.0, &k_mask10_0), (1.0, &k_mask10_1)],
        },
        // Node 7 (mask 14): R + T + extra
        TrackSpec {
            node_hash: 0x1007,
            mask: 14,
            keyframes: &[(0.0, &k_mask14_0), (1.0, &k_mask14_1)],
        },
    ];

    let bytes = build_animated_rig(
        &tracks,
        &["extra_cam", "extra_t", "extra_rt"],
        &[(0.25, 0x11), (0.75, 0x22)],
        1.0,
    );
    let hunk = HunkFile::parse(&bytes).unwrap();
    let res = hunk.resources().next().unwrap().unwrap();
    let model = Model::parse(&res).unwrap();

    assert_eq!(model.node_hashes().len(), 9);
    assert_eq!(
        model.node_hashes()[2],
        NodeHashEntry {
            node_hash: 0x1002,
            node_index: 2
        }
    );
    assert_eq!(model.find_node_by_hash(0x1007), Some(7));
    assert_eq!(model.find_node_by_hash(0x9999), None);

    let dir = AnimationClips::parse(&res).unwrap();
    assert_eq!(dir.clips().len(), 1);
    let clip = parse_animation_clip(&res, 0).unwrap();
    assert_eq!(clip.name, "test_clip");
    assert_eq!(clip.hash, 0xdead_beef);
    assert_eq!(clip.duration_sec, 1.0);
    assert_eq!(clip.events.len(), 2);
    assert_eq!(clip.events[0].time_sec, 0.25);
    assert_eq!(clip.events[0].event_id, 0x11);
    assert_eq!(clip.events[1].time_sec, 0.75);
    assert_eq!(clip.events[1].event_id, 0x22);
    assert_eq!(clip.tracks.len(), 7);
    for (ti, expected_mask) in [6, 3, 1, 7, 8, 10, 14].into_iter().enumerate() {
        assert_eq!(
            clip.tracks[ti].channel_mask,
            TrackChannelMask(expected_mask)
        );
        assert_eq!(clip.tracks[ti].node_index, Some(ti + 1));
    }
    assert_eq!(
        clip.tracks[4].keyframes[0].extra_channel,
        Some([10.0, 20.0, 30.0, 40.0])
    );

    // Also verify parse_all_animation_clips
    assert_eq!(parse_all_animation_clips(&res).unwrap(), vec![clip.clone()]);

    // Timestamp t = 0.0:
    //   node 1: I, T=(2, 0, 0)
    //   node 2 (mask 3): diag(2,2,2), T=(1, 2, 3) -> world T = (3, 2, 3)
    //   node 3 (mask 1): diag(2,2,2), T=(0, 0, 0)
    //   node 8 (untracked): retains bind pose (0, 5, 0)
    let evaluator = DefaultAnimationEvaluator;
    let pose_0 = evaluator
        .evaluate_pose(&model, &clip, 0.0, PlaybackMode::Loop)
        .unwrap();
    assert_mat4_close(&pose_0.node_world[8], &translation(0.0, 5.0, 0.0), 1e-5);
    assert_mat4_close(
        &pose_0.node_local[3],
        &[
            2.0, 0.0, 0.0, 0.0, //
            0.0, 2.0, 0.0, 0.0, //
            0.0, 0.0, 2.0, 0.0, //
            0.0, 0.0, 0.0, 1.0,
        ],
        1e-5,
    );
    assert_vec3_close(
        [
            pose_0.node_world[2][12],
            pose_0.node_world[2][13],
            pose_0.node_world[2][14],
        ],
        [3.0, 2.0, 3.0],
        1e-4,
    );

    // Timestamp t = 0.25 (mid-segment):
    //   node 1: rotated +45 deg around Z (shortest arc from 0 to -q(+90Z)!), T=(4, 0, 0)
    //   node 2: local scale=2.5, local T=(2, 3, 4)
    //   node 3: local scale=3.0
    //   node 5 (mask 8): identity
    //   node 6 (mask 10): T=(0, 1.5, 0)
    let pose_025 = evaluate_skeleton_pose(&model, &clip, 0.25, PlaybackMode::Loop).unwrap();
    let s45 = std::f32::consts::FRAC_1_SQRT_2;
    assert_mat4_close(
        &pose_025.node_local[1],
        &[
            s45, s45, 0.0, 0.0, //
            -s45, s45, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            4.0, 0.0, 0.0, 1.0,
        ],
        1e-4,
    );
    assert_mat4_close(&pose_025.node_local[5], &identity(), 1e-5);
    assert_mat4_close(&pose_025.node_local[6], &translation(0.0, 1.5, 0.0), 1e-5);

    // Timestamp t = 0.5 (boundary):
    //   node 1: +90Z, T=(6, 0, 0)
    //   node 2: scale=3.0, T=(3, 4, 5) -> world T = (3,4,5) * R_z(90) + (6,0,0) = (-4+6, 3, 5) = (2, 3, 5)
    let pose_05 = evaluate_skeleton_pose(&model, &clip, 0.5, PlaybackMode::Clamp).unwrap();
    assert_vec3_close(
        [
            pose_05.node_world[2][12],
            pose_05.node_world[2][13],
            pose_05.node_world[2][14],
        ],
        [2.0, 3.0, 5.0],
        1e-3,
    );

    // Skinned vertex deformation at t = 0.5:
    // vertex 0 = (1, 0, 0) -> local scaled by 3 -> (3, 0, 0) -> translated (3,4,5) -> (6,4,5)
    // -> parent +90Z & +(6,0,0) -> (-4+6, 6, 5) = (2, 6, 5)!
    let skinned = skin_batch_vertices(&model, 0, 0, &pose_05).unwrap();
    assert_vec3_close(skinned[0].position, [2.0, 6.0, 5.0], 1e-3);
    assert_vec3_close(skinned[0].normal, [0.0, 0.0, 1.0], 1e-3);

    // Rigid attached draw 1 (node 8, bind pose (0,5,0)) via decode_batch_vertices_with_world
    let rigid = model
        .decode_batch_vertices_with_world(1, 0, &pose_05.node_world)
        .unwrap();
    assert_vec3_close(rigid[0].position, [1.0, 5.0, 0.0], 1e-5);

    // Loop wrap: t = 1.25 wraps to 0.25; t = -0.75 wraps to 0.25
    let pose_wrap = evaluate_skeleton_pose(&model, &clip, 1.25, PlaybackMode::Loop).unwrap();
    assert_mat4_close(&pose_wrap.node_world[2], &pose_025.node_world[2], 1e-5);
    let pose_neg_wrap = evaluate_skeleton_pose(&model, &clip, -0.75, PlaybackMode::Loop).unwrap();
    assert_mat4_close(&pose_neg_wrap.node_world[2], &pose_025.node_world[2], 1e-5);

    // Clamp: t = 1.25 clamps to 1.0; t = -0.5 clamps to 0.0
    let pose_clamp_end = evaluate_skeleton_pose(&model, &clip, 1.25, PlaybackMode::Clamp).unwrap();
    let pose_end = evaluate_skeleton_pose(&model, &clip, 1.0, PlaybackMode::Clamp).unwrap();
    assert_mat4_close(&pose_clamp_end.node_world[2], &pose_end.node_world[2], 1e-5);
    let pose_clamp_start =
        evaluate_skeleton_pose(&model, &clip, -0.5, PlaybackMode::Clamp).unwrap();
    assert_mat4_close(&pose_clamp_start.node_world[2], &pose_0.node_world[2], 1e-5);
}

#[test]
fn handles_zero_duration_clip_and_error_conditions() {
    let k0 = f32s([2.0]);
    let tracks = [TrackSpec {
        node_hash: 0x1003,
        mask: 1,
        keyframes: &[(0.0, &k0)],
    }];
    let bytes = build_animated_rig(&tracks, &[], &[], 0.0);
    let hunk = HunkFile::parse(&bytes).unwrap();
    let res = hunk.resources().next().unwrap().unwrap();
    let model = Model::parse(&res).unwrap();
    let clip = parse_animation_clip(&res, 0).unwrap();

    let pose = evaluate_skeleton_pose(&model, &clip, 1.5, PlaybackMode::Loop).unwrap();
    assert_eq!(pose.node_local[3][0], 2.0);
    assert!(pose.node_world[3].iter().all(|v| v.is_finite()));

    assert_eq!(
        parse_animation_clip(&res, 1).unwrap_err(),
        AnimationError::ClipOutOfBounds { clip_index: 1 }
    );
    assert_eq!(
        model
            .decode_batch_vertices_with_world(0, 0, &[])
            .unwrap_err(),
        GraphicsError::MeshDescriptor
    );

    let bad_tracks = [TrackSpec {
        node_hash: 0x1003,
        mask: 0x05, // unsupported mask
        keyframes: &[(0.0, &k0)],
    }];
    let bad_bytes = build_animated_rig(&bad_tracks, &[], &[], 1.0);
    let bad_hunk = HunkFile::parse(&bad_bytes).unwrap();
    let bad_res = bad_hunk.resources().next().unwrap().unwrap();
    assert_eq!(
        parse_animation_clip(&bad_res, 0).unwrap_err(),
        AnimationError::UnsupportedChannelMask {
            track_index: 0,
            mask: 0x05
        }
    );
}
