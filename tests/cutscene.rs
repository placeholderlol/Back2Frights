use back2frights_packfile::assets::{
    AnimationClipData, AnimationKeyframe, AnimationTrack, CutsceneDescription, CutsceneTimeline,
    DataTable, HunkFile, TrackChannelMask, parse_cutscene_descriptions, sample_camera_fov_y_deg,
};

fn push_chunk(out: &mut Vec<u8>, tag: u32, payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&tag.to_le_bytes());
    out.extend_from_slice(payload);
}

fn build_synthetic_cutscene_table() -> Vec<u8> {
    let row_ptrs_off = 16u32;
    let col_hashes_off = 20u32;
    let row0_off = 24u32;
    let strings_off = row0_off + 104;

    let mut c0 = vec![0u8; strings_off as usize];
    c0[0..4].copy_from_slice(&1u32.to_le_bytes());
    c0[4..8].copy_from_slice(&row_ptrs_off.to_le_bytes());
    c0[8..12].copy_from_slice(&1u32.to_le_bytes());
    c0[12..16].copy_from_slice(&col_hashes_off.to_le_bytes());
    c0[16..20].copy_from_slice(&row0_off.to_le_bytes());
    c0[20..24].copy_from_slice(&0x1234_5678u32.to_le_bytes());

    let mut push_str = |s: &[u8]| -> u32 {
        let off = c0.len() as u32;
        c0.extend_from_slice(s);
        c0.push(0);
        off
    };

    let name_off = push_str(b"E2L1_GangIntro");
    let cam_off = push_str(b"E2GangIntroCamera");
    let actor0_off = push_str(b"E2GangIntroScooby");
    let actor1_off = push_str(b"E2GangIntroVan");

    let r = row0_off as usize;
    c0[r..r + 4].copy_from_slice(&name_off.to_le_bytes());
    c0[r + 0x0a] = 1;
    c0[r + 0x0b] = 1;
    c0[r + 0x10..r + 0x14].copy_from_slice(&1.0f32.to_le_bytes());
    c0[r + 0x14..r + 0x18].copy_from_slice(&1.0f32.to_le_bytes());
    c0[r + 0x1c..r + 0x20].copy_from_slice(&0xef0a_25feu32.to_le_bytes());
    c0[r + 0x28..r + 0x2c].copy_from_slice(&cam_off.to_le_bytes());
    c0[r + 0x2c..r + 0x30].copy_from_slice(&actor0_off.to_le_bytes());
    c0[r + 0x30..r + 0x34].copy_from_slice(&actor1_off.to_le_bytes());

    let mut hunk = Vec::new();
    push_chunk(&mut hunk, 0x04_0070, &[0u8; 0x250]);
    let cls = b"TSEDataTable";
    let name = b"CutSceneDescriptionTable";
    let mut open = Vec::new();
    open.extend_from_slice(&0u32.to_le_bytes());
    open.extend_from_slice(&1u16.to_le_bytes());
    open.extend_from_slice(&((cls.len() + 1) as u16).to_le_bytes());
    open.extend_from_slice(&((name.len() + 1) as u16).to_le_bytes());
    open.extend_from_slice(cls);
    open.push(0);
    open.extend_from_slice(name);
    open.push(0);
    push_chunk(&mut hunk, 0x04_0071, &open);
    push_chunk(&mut hunk, 0x04_2083, &c0);
    push_chunk(&mut hunk, 0x04_0072, &[]);
    hunk
}

#[test]
fn parses_cutscene_table_and_evaluates_shot_timeline_and_fades() {
    let bytes = build_synthetic_cutscene_table();
    let hunk = HunkFile::parse(&bytes).unwrap();
    let res = hunk.resources().next().unwrap().unwrap();
    let table = DataTable::parse(&res).unwrap();
    let descs = parse_cutscene_descriptions(&table).unwrap();

    assert_eq!(descs.len(), 1);
    let desc = &descs[0];
    assert_eq!(desc.name, "E2L1_GangIntro");
    assert_eq!(desc.camera_model, "E2GangIntroCamera");
    assert_eq!(
        desc.actor_models,
        vec!["E2GangIntroScooby", "E2GangIntroVan"]
    );
    assert_eq!(desc.audio_hash, 0xef0a_25fe);

    let clips = vec![
        AnimationClipData {
            name: "shot02".to_owned(),
            hash: 2,
            duration_sec: 3.0,
            tracks: Vec::new(),
            events: Vec::new(),
        },
        AnimationClipData {
            name: "shot01".to_owned(),
            hash: 1,
            duration_sec: 2.0,
            tracks: Vec::new(),
            events: Vec::new(),
        },
    ];
    let timeline = CutsceneTimeline::new(desc.clone(), &clips).unwrap();
    assert_eq!(timeline.shots.len(), 2);
    assert_eq!(timeline.shots[0].clip_name, "shot01");
    assert_eq!(timeline.shots[0].camera_clip_index, 1);
    assert_eq!(timeline.shots[1].clip_name, "shot02");
    assert_eq!(timeline.shots[1].camera_clip_index, 0);

    // At t=0.0, fade_in is 1.0 (black)
    let f0 = timeline.evaluate(0.0);
    assert_eq!(f0.shot_index, 0);
    assert!((f0.fade_alpha - 1.0).abs() < 1e-4);
    assert!(!f0.finished);

    // At t=1.5, fully visible inside shot01
    let f1 = timeline.evaluate(1.5);
    assert_eq!(f1.shot_index, 0);
    assert_eq!(f1.fade_alpha, 0.0);

    // At t=2.5, inside shot02
    let f2 = timeline.evaluate(2.5);
    assert_eq!(f2.shot_index, 1);
    assert_eq!(f2.clip_name, "shot02");

    // Past end -> finished + black fade
    let f_end = timeline.evaluate(99.0);
    assert!(f_end.finished);
    assert_eq!(f_end.fade_alpha, 1.0);

    // Verify CutsceneDescription struct equality
    assert_eq!(
        CutsceneDescription {
            name: "E2L1_GangIntro".to_owned(),
            ..desc.clone()
        },
        *desc
    );
}

#[test]
fn samples_authored_camera_fov_from_extra_channel_with_interpolation_and_fallback() {
    let zoom_clip = AnimationClipData {
        name: "shot03".to_owned(),
        hash: 3,
        duration_sec: 4.0,
        tracks: vec![AnimationTrack {
            node_hash: 1,
            node_index: Some(0),
            channel_mask: TrackChannelMask(0x0e),
            keyframes: vec![
                AnimationKeyframe {
                    time_sec: 0.0,
                    rotation: None,
                    translation: None,
                    scale: None,
                    extra_channel: Some([0.0, 0.0, 0.0, 20.0]),
                },
                AnimationKeyframe {
                    time_sec: 4.0,
                    rotation: None,
                    translation: None,
                    scale: None,
                    extra_channel: Some([0.0, 0.0, 0.0, 60.0]),
                },
            ],
        }],
        events: Vec::new(),
    };
    assert!((sample_camera_fov_y_deg(&zoom_clip, 0.0) - 20.0).abs() < 1e-4);
    assert!((sample_camera_fov_y_deg(&zoom_clip, 2.0) - 40.0).abs() < 1e-4);
    assert!((sample_camera_fov_y_deg(&zoom_clip, 4.0) - 60.0).abs() < 1e-4);
    assert!((sample_camera_fov_y_deg(&zoom_clip, 10.0) - 60.0).abs() < 1e-4);

    let fallback_clip = AnimationClipData {
        name: "shot01".to_owned(),
        hash: 1,
        duration_sec: 1.0,
        tracks: Vec::new(),
        events: Vec::new(),
    };
    assert!((sample_camera_fov_y_deg(&fallback_clip, 0.5) - 45.0).abs() < 1e-4);
}
