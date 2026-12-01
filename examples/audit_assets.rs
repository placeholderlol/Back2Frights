use std::{collections::BTreeMap, error::Error, io};

use back2frights_packfile::{
    Packfile,
    assets::{
        AnimationClips, ClankBody, ClankChunkVersion, DataTable, DataTableVersion, EntityPlacement,
        HunkFile, Manifest, MeshBuffers, Model, PlaybackMode, RegionController, RegionGraph,
        SqueakSample, SqueakStream, StreamSource, Texture2d, evaluate_skeleton_pose,
        parse_animation_clip, skin_batch_vertices,
    },
};

fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("usage: audit_assets PATH_TO_PACKFILE")?;
    let mut pack = Packfile::open(path)?;
    let mut entries = pack.entries().to_vec();
    entries.sort_by_key(|entry| entry.offset);
    let mut formats = BTreeMap::new();
    let mut resources = BTreeMap::new();
    let mut textures = BTreeMap::new();
    let mut mesh_buffers = 0;
    let mut animation_clips = 0;
    let mut animation_tracks = 0;
    let mut animation_events = 0;
    let mut unresolved_tracks = 0;
    let mut channel_mask_counts = BTreeMap::<u32, usize>::new();
    let mut evaluated_masks = BTreeMap::<u32, usize>::new();
    let mut models = 0;
    let mut rigid_draws = 0;
    let mut skinned_draws = 0;
    let mut model_batches = 0;
    let mut model_materials = 0;
    let mut draw_queues = BTreeMap::new();
    let mut draw_cull_modes = BTreeMap::new();
    let mut placements = 0;
    let mut placed_entities = 0;
    let mut entity_transforms = 0;
    let mut entity_model_refs = 0;
    let mut entity_links = 0;
    let mut region_levels = 0;
    let mut level_regions = 0;
    let mut level_triggers = 0;
    let mut trigger_region_links = 0;
    let mut clank_bodies_043100 = 0;
    let mut clank_bodies_044100 = 0;
    let mut clank_shapes = 0;
    let mut clank_vertices = 0;
    let mut clank_triangles = 0;
    let mut datatables_041083 = 0;
    let mut datatables_042083 = 0;
    let mut datatable_rows = 0;
    let mut datatable_cols = 0;
    let mut squeak_samples = 0;
    let mut squeak_sample_bytes = 0usize;
    let mut squeak_streams_external = 0;
    let mut squeak_streams_inline = 0;
    let mut squeak_stream_codecs = BTreeMap::<String, usize>::new();
    for entry in entries {
        let bytes = pack.read_entry(entry.index, 32 * 1024 * 1024)?;
        let format = match bytes.as_slice() {
            [0x50, 2, 0, 0, 0x70, 0, 4, 0, ..] => {
                let hunk = HunkFile::parse(&bytes)?;
                for resource in hunk.resources() {
                    let resource = resource.map_err(|error| {
                        io::Error::other(format!("entry {}: {error}", entry.index))
                    })?;
                    let class = String::from_utf8_lossy(resource.class);
                    let first_tag = resource.chunks().next().map(|chunk| chunk.tag);
                    *resources
                        .entry((class.into_owned(), first_tag))
                        .or_insert(0) += 1;
                    let graphics_error = |error| {
                        let name = String::from_utf8_lossy(resource.name);
                        io::Error::other(format!("entry {} {name}: {error}", entry.index))
                    };
                    match resource.class {
                        b"RenderTextureSet" => {
                            let texture = Texture2d::parse(&resource).map_err(graphics_error)?;
                            *textures
                                .entry(format!("{:?}", texture.format()))
                                .or_insert(0) += 1;
                        }
                        b"RenderModelTemplate" => {
                            let mesh = MeshBuffers::parse(&resource).map_err(graphics_error)?;
                            mesh_buffers += mesh.buffers().len();
                            let clips = AnimationClips::parse(&resource).map_err(graphics_error)?;
                            animation_clips += clips.clips().len();
                            let model = Model::parse(&resource).map_err(graphics_error)?;
                            models += 1;
                            for clip_index in 0..clips.clips().len() {
                                let clip = parse_animation_clip(&resource, clip_index).map_err(
                                    |error| {
                                        let name = String::from_utf8_lossy(resource.name);
                                        io::Error::other(format!(
                                            "entry {} {name} clip {clip_index}: {error}",
                                            entry.index
                                        ))
                                    },
                                )?;
                                animation_tracks += clip.tracks.len();
                                animation_events += clip.events.len();
                                let mut need_eval = false;
                                for track in &clip.tracks {
                                    if track.node_index.is_none() {
                                        unresolved_tracks += 1;
                                    }
                                    let mask = track.channel_mask.raw();
                                    let count = channel_mask_counts.entry(mask).or_insert(0);
                                    *count += 1;
                                    if !evaluated_masks.contains_key(&mask) {
                                        need_eval = true;
                                    }
                                }
                                let pose_mid = evaluate_skeleton_pose(
                                    &model,
                                    &clip,
                                    clip.duration_sec * 0.5,
                                    PlaybackMode::Loop,
                                )
                                .map_err(|error| {
                                    let name = String::from_utf8_lossy(resource.name);
                                    io::Error::other(format!(
                                        "entry {} {name} clip {clip_index} eval: {error}",
                                        entry.index
                                    ))
                                })?;
                                assert_eq!(
                                    pose_mid.node_world.len(),
                                    model.node_local_matrices().len()
                                );
                                if need_eval {
                                    for (t, mode) in [
                                        (0.0, PlaybackMode::Clamp),
                                        (clip.duration_sec, PlaybackMode::Clamp),
                                        (clip.duration_sec * 1.25, PlaybackMode::Loop),
                                    ] {
                                        let pose = evaluate_skeleton_pose(&model, &clip, t, mode)
                                            .map_err(|error| {
                                            let name = String::from_utf8_lossy(resource.name);
                                            io::Error::other(format!(
                                                "entry {} {name} clip {clip_index} sample: {error}",
                                                entry.index
                                            ))
                                        })?;
                                        if let Some((draw_idx, draw)) = model
                                            .draws()
                                            .iter()
                                            .enumerate()
                                            .find(|(_, d)| !d.batches.is_empty())
                                        {
                                            skin_batch_vertices(&model, draw_idx, 0, &pose).map_err(
                                                |error| {
                                                    let name =
                                                        String::from_utf8_lossy(resource.name);
                                                    io::Error::other(format!(
                                                        "entry {} {name} draw {draw_idx} skin: {error}",
                                                        entry.index
                                                    ))
                                                },
                                            )?;
                                            let _ = draw;
                                        }
                                    }
                                    for track in &clip.tracks {
                                        *evaluated_masks
                                            .entry(track.channel_mask.raw())
                                            .or_insert(0) += 1;
                                    }
                                }
                            }
                            for draw in model.draws() {
                                if draw.is_skinned() {
                                    skinned_draws += 1;
                                } else {
                                    rigid_draws += 1;
                                }
                                model_batches += draw.batches.len();
                                *draw_queues.entry(draw.render_queue).or_insert(0) += 1;
                                *draw_cull_modes.entry(draw.cull_selector()).or_insert(0) += 1;
                            }
                            model_materials += model.materials().len();
                        }
                        b"EntityPlacement" => {
                            let placement = EntityPlacement::parse(&resource).map_err(|error| {
                                let name = String::from_utf8_lossy(resource.name);
                                io::Error::other(format!("entry {} {name}: {error}", entry.index))
                            })?;
                            placements += 1;
                            placed_entities += placement.entities().len();
                            entity_links += placement.links().len();
                            for entity in placement.entities() {
                                if entity.world_transform().is_some() {
                                    entity_transforms += 1;
                                }
                                entity_model_refs += entity.model_stems().len();
                            }
                            if placement
                                .entities()
                                .iter()
                                .any(|e| matches!(e.class_index, 111 | 125))
                            {
                                let graph =
                                    RegionGraph::from_placement(&placement).map_err(|error| {
                                        let name = String::from_utf8_lossy(resource.name);
                                        io::Error::other(format!(
                                            "entry {} {name}: {error}",
                                            entry.index
                                        ))
                                    })?;
                                region_levels += 1;
                                level_regions += graph.regions.len();
                                level_triggers += graph.triggers.len();
                                trigger_region_links +=
                                    graph.triggers.iter().map(|t| t.links.len()).sum::<usize>();
                                let _ctrl = RegionController::new(graph);
                            }
                        }
                        b"ClankBodyTemplate" => {
                            let body = ClankBody::parse(&resource).map_err(|error| {
                                let name = String::from_utf8_lossy(resource.name);
                                io::Error::other(format!("entry {} {name}: {error}", entry.index))
                            })?;
                            match body.version {
                                ClankChunkVersion::V043100 => clank_bodies_043100 += 1,
                                ClankChunkVersion::V044100 => clank_bodies_044100 += 1,
                            }
                            clank_shapes += body.shapes.len();
                            for shape in &body.shapes {
                                clank_vertices += shape.vertices.len();
                                clank_triangles += shape.indices.len();
                                for v in &shape.vertices {
                                    if !v.iter().all(|c| c.is_finite()) {
                                        return Err(io::Error::other(format!(
                                            "entry {} {}: non-finite collision vertex",
                                            entry.index, body.name
                                        ))
                                        .into());
                                    }
                                    for (axis, &coord) in v.iter().enumerate() {
                                        let delta = (coord - shape.aabb_center[axis]).abs();
                                        if delta > shape.aabb_half_extents[axis] + 0.05 {
                                            return Err(io::Error::other(format!(
                                                "entry {} {}: vertex outside shape AABB",
                                                entry.index, body.name
                                            ))
                                            .into());
                                        }
                                    }
                                }
                            }
                        }
                        b"TSEDataTable" => {
                            let table = DataTable::parse(&resource).map_err(|error| {
                                let name = String::from_utf8_lossy(resource.name);
                                io::Error::other(format!("entry {} {name}: {error}", entry.index))
                            })?;
                            match table.version {
                                DataTableVersion::V041083 => datatables_041083 += 1,
                                DataTableVersion::V042083 => datatables_042083 += 1,
                            }
                            datatable_rows += table.row_count();
                            datatable_cols += table.column_count();
                        }
                        b"SqueakSample" => {
                            let sample = SqueakSample::parse(&resource).map_err(|error| {
                                let name = String::from_utf8_lossy(resource.name);
                                io::Error::other(format!("entry {} {name}: {error}", entry.index))
                            })?;
                            squeak_samples += 1;
                            squeak_sample_bytes += sample.pcm_bytes.len();
                        }
                        b"SqueakStream" => {
                            let stream = SqueakStream::parse(&resource).map_err(|error| {
                                let name = String::from_utf8_lossy(resource.name);
                                io::Error::other(format!("entry {} {name}: {error}", entry.index))
                            })?;
                            match stream.source {
                                StreamSource::ExternalFile { .. } => squeak_streams_external += 1,
                                StreamSource::InlineBytes(_) => squeak_streams_inline += 1,
                            }
                            let codec = stream.codec_str().unwrap_or("????").to_owned();
                            *squeak_stream_codecs.entry(codec).or_default() += 1;
                        }
                        _ => (),
                    }
                }
                ".hnk"
            }
            [0x01, 0x09, 0xff, 0xfe, ..] => "shader effect",
            _ if bytes.starts_with(b"maxassetcount ") => {
                Manifest::parse(&bytes)
                    .map_err(|error| io::Error::other(format!("entry {}: {error}", entry.index)))?;
                ".files"
            }
            _ => "unknown",
        };
        *formats.entry(format).or_insert(0) += 1;
    }
    for (format, count) in formats {
        println!("archive\t{count}\t{format}");
    }
    for ((class, first_tag), count) in resources {
        match first_tag {
            Some(tag) => println!("resource\t{count}\t{class}\t0x{tag:06x}"),
            None => println!("resource\t{count}\t{class}\tempty"),
        }
    }
    for (format, count) in textures {
        println!("texture\t{count}\t{format}");
    }
    println!("mesh buffer pairs\t{mesh_buffers}");
    println!("animation clips\t{animation_clips}");
    println!("animation tracks\t{animation_tracks}");
    println!("animation events\t{animation_events}");
    println!("unresolved animation tracks\t{unresolved_tracks}");
    for (mask, count) in &channel_mask_counts {
        println!("animation channel mask\t{count}\t{mask:#x}");
    }
    assert_eq!(
        unresolved_tracks, 0,
        "expected all animation tracks to resolve to a skeleton node"
    );
    assert_eq!(
        evaluated_masks.keys().copied().collect::<Vec<_>>(),
        vec![1, 3, 6, 7, 8, 10, 14],
        "expected sample pose evaluation across all 7 channel masks"
    );
    println!("models\t{models}");
    println!("rigid draws\t{rigid_draws}");
    println!("skinned draws\t{skinned_draws}");
    println!("model batches\t{model_batches}");
    println!("model materials\t{model_materials}");
    for (queue, count) in draw_queues {
        println!("model draw queue\t{count}\t{queue}");
    }
    for (selector, count) in draw_cull_modes {
        println!("model draw cull selector\t{count}\t{selector}");
    }
    println!("entity placements\t{placements}");
    println!("placed entities\t{placed_entities}");
    println!("entity transforms\t{entity_transforms}");
    println!("entity model refs\t{entity_model_refs}");
    println!("entity links\t{entity_links}");
    println!("region levels\t{region_levels}");
    println!("level regions\t{level_regions}");
    println!("level triggers\t{level_triggers}");
    println!("trigger-region links\t{trigger_region_links}");
    println!(
        "clank bodies\t{}\t(0x043100: {clank_bodies_043100}, 0x044100: {clank_bodies_044100})",
        clank_bodies_043100 + clank_bodies_044100
    );
    println!("clank shapes\t{clank_shapes}");
    println!("clank vertices\t{clank_vertices}");
    println!("clank triangles\t{clank_triangles}");
    println!(
        "data tables\t{}\t(0x041083: {datatables_041083}, 0x042083: {datatables_042083})",
        datatables_041083 + datatables_042083
    );
    println!("data table rows\t{datatable_rows}");
    println!("data table cols\t{datatable_cols}");
    println!("squeak samples\t{squeak_samples}\t(pcm bytes: {squeak_sample_bytes})");
    println!(
        "squeak streams\t{}\t(external: {squeak_streams_external}, inline: {squeak_streams_inline})",
        squeak_streams_external + squeak_streams_inline
    );
    for (codec, count) in &squeak_stream_codecs {
        println!("squeak stream codec\t{count}\t{codec}");
    }
    Ok(())
}
