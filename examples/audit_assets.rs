use std::{collections::BTreeMap, error::Error, io};

use back2frights_packfile::{
    Packfile,
    assets::{
        AnimationClips, ClankBody, ClankChunkVersion, EntityPlacement, HunkFile, Manifest,
        MeshBuffers, Model, Texture2d,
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
    let mut clank_bodies_043100 = 0;
    let mut clank_bodies_044100 = 0;
    let mut clank_shapes = 0;
    let mut clank_vertices = 0;
    let mut clank_triangles = 0;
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
                                    for axis in 0..3 {
                                        let delta = (v[axis] - shape.aabb_center[axis]).abs();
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
    println!(
        "clank bodies\t{}\t(0x043100: {clank_bodies_043100}, 0x044100: {clank_bodies_044100})",
        clank_bodies_043100 + clank_bodies_044100
    );
    println!("clank shapes\t{clank_shapes}");
    println!("clank vertices\t{clank_vertices}");
    println!("clank triangles\t{clank_triangles}");
    Ok(())
}
