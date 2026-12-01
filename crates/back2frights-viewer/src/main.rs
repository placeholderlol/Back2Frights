#![forbid(unsafe_code)]

use std::{path::PathBuf, time::Instant};

use back2frights_viewer::{
    CameraMode, CameraOptions, CollisionRenderMode, DEFAULT_HEIGHT, DEFAULT_PITCH_DEG,
    DEFAULT_WIDTH, DEFAULT_YAW_DEG, HunkSelector, LevelLoadOptions, SceneData, SceneSource,
    cutscene::{CutscenePlayer, list_available_cutscenes},
    list_sources_from_packfile,
    material::DiagnosticMode,
    regions::{RegionRenderOptions, RegionVisibility},
    renderer::{
        Camera, LightingOptions, OrbitOptions, SceneCounts, WindowOptions,
        print_center_inspection_with_regions, render_offscreen_with_all_options,
        run_window_with_render_options,
    },
    scene::SceneRenderData,
    write_png,
};
use clap::{ArgGroup, Parser, ValueEnum};

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
enum CliCameraMode {
    Orbit,
    Fly,
    Walk,
}

impl From<CliCameraMode> for CameraMode {
    fn from(mode: CliCameraMode) -> Self {
        match mode {
            CliCameraMode::Orbit => Self::Orbit,
            CliCameraMode::Fly => Self::FreeFly,
            CliCameraMode::Walk => Self::Walk,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
enum CliDiagnosticMode {
    Lit,
    Unlit,
    Normals,
    Batches,
    VertexColors,
    Uv,
    Depth,
    MissingTextures,
    Blend,
}

impl From<CliDiagnosticMode> for DiagnosticMode {
    fn from(mode: CliDiagnosticMode) -> Self {
        match mode {
            CliDiagnosticMode::Lit => Self::Lit,
            CliDiagnosticMode::Unlit => Self::Unlit,
            CliDiagnosticMode::Normals => Self::Normals,
            CliDiagnosticMode::Batches => Self::Batches,
            CliDiagnosticMode::VertexColors => Self::VertexColors,
            CliDiagnosticMode::Uv => Self::Uv,
            CliDiagnosticMode::Depth => Self::Depth,
            CliDiagnosticMode::MissingTextures => Self::MissingTextures,
            CliDiagnosticMode::Blend => Self::Blend,
        }
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "back2frights-viewer",
    about = "Native wgpu 3D textured model and level renderer for Back2Frights PC packfiles",
    group(
        ArgGroup::new("primary_source")
            .required(true)
            .args(["entry", "hunk", "manifest"])
    )
)]
struct Cli {
    /// Path to PC Packfile.dat
    #[arg(long)]
    packfile: PathBuf,

    /// Zero-based Packfile entry index of the primary .hnk archive
    #[arg(long)]
    entry: Option<usize>,

    /// Hunk stem of the primary .hnk (resolved as pc/hunkfiles/<stem>.hnk)
    #[arg(long)]
    hunk: Option<String>,

    /// Root .files manifest stem (resolved as pc/hunkfiles/<stem>.files)
    #[arg(long)]
    manifest: Option<String>,

    /// Additional Packfile entry indices to load models/textures from
    #[arg(long = "extra-entry")]
    extra_entries: Vec<usize>,

    /// Additional hunk stems to load models/textures from
    #[arg(long = "extra-hunk")]
    extra_hunks: Vec<String>,

    /// Additional .files manifest stems to load models/textures from
    #[arg(long = "extra-manifest")]
    extra_manifests: Vec<String>,

    /// Locale for `if_language` manifest directives
    #[arg(long, default_value = "en-GB")]
    locale: String,

    /// Load a full 3D level/region scene using static terrain and EntityPlacement transforms
    #[arg(long, conflicts_with = "model")]
    level: bool,

    /// With --level, also follow EntityLevelRegion references to load child region hunks
    #[arg(long, requires = "level")]
    all_regions: bool,

    /// With --level, load child regions and switch visibility via EntityAreaTrigger volumes
    #[arg(long, requires = "level")]
    trigger_regions: bool,

    /// With --level, load and show only the comma-separated region names or indices
    #[arg(
        long,
        requires = "level",
        value_delimiter = ',',
        conflicts_with = "trigger_regions"
    )]
    regions: Vec<String>,

    /// With --level, render color-coded EntityAreaTrigger OBB wireframes (toggle in window with T)
    #[arg(long, requires = "level")]
    show_triggers: bool,

    /// Name of the RenderModelTemplate to display in single-model mode
    #[arg(long)]
    model: Option<String>,

    /// List models and textures in the selected source(s) and exit
    #[arg(long)]
    list_models: bool,

    /// List embedded animation clips on the selected single model and exit
    #[arg(long, conflicts_with = "level")]
    list_clips: bool,

    /// Name of the skeletal animation clip to play on the selected single model
    #[arg(long, conflicts_with = "level")]
    clip: Option<String>,

    /// List cutscenes available in the loaded level's `CutSceneDescriptionTable` and exit
    #[arg(long, requires = "level")]
    list_cutscenes: bool,

    /// Play an in-engine cutscene by name (or pass `"auto"` for the first available cutscene in the level)
    #[arg(long, requires = "level")]
    cutscene: Option<String>,

    /// Directory containing loose `pc/sound/*.raw` audio streams for live cutscene playback
    #[arg(long)]
    sound_dir: Option<PathBuf>,

    /// Render offscreen and write an RGBA8 PNG screenshot instead of opening a window
    #[arg(long)]
    screenshot: Option<PathBuf>,

    /// Viewport width in pixels
    #[arg(long, default_value_t = DEFAULT_WIDTH)]
    width: u32,

    /// Viewport height in pixels
    #[arg(long, default_value_t = DEFAULT_HEIGHT)]
    height: u32,

    /// Camera mode (`orbit`, `fly`, or `walk`)
    #[arg(long, value_enum)]
    camera: Option<CliCameraMode>,

    /// Start in grounded collision-swept walk mode (shorthand for `--camera walk`)
    #[arg(long, conflicts_with = "camera")]
    walk: bool,

    /// Render `ClankBodyTemplate` collision geometry as a translucent overlay with wireframes
    #[arg(long, conflicts_with = "collision_only")]
    collision: bool,

    /// Render only `ClankBodyTemplate` collision geometry (hide visual meshes)
    #[arg(long, conflicts_with = "collision")]
    collision_only: bool,

    /// Initial free-fly eye position as `X,Y,Z` (implies `fly` mode unless `--camera` is set)
    #[arg(long, allow_hyphen_values = true, value_parser = parse_vec3)]
    eye: Option<[f32; 3]>,

    /// Orbit target as `X,Y,Z` (defaults to the center of the scene)
    #[arg(long, allow_hyphen_values = true, value_parser = parse_vec3)]
    orbit_target: Option<[f32; 3]>,

    /// Orbit distance multiplier relative to the default scene framing
    #[arg(long, default_value_t = 1.0, value_parser = parse_orbit_zoom)]
    orbit_zoom: f32,

    /// Base free-fly movement speed in world units/sec
    #[arg(long)]
    move_speed: Option<f32>,

    /// Initial camera yaw angle in degrees
    #[arg(long, allow_hyphen_values = true, default_value_t = DEFAULT_YAW_DEG)]
    yaw: f32,

    /// Initial camera pitch angle in degrees
    #[arg(long, allow_hyphen_values = true, default_value_t = DEFAULT_PITCH_DEG)]
    pitch: f32,

    /// Exit the interactive window automatically after N rendered frames
    #[arg(long)]
    max_frames: Option<u32>,

    /// Show measured FPS and render statistics, or report stats for an offscreen render
    #[arg(long)]
    diagnostics: bool,

    /// Disable VSync (use AutoNoVsync / Immediate present mode) for uncapped FPS benchmarks
    #[arg(long)]
    no_vsync: bool,

    /// Disable 6-plane AABB frustum culling
    #[arg(long)]
    no_cull: bool,

    /// Disable original PC distance fog
    #[arg(long)]
    no_fog: bool,

    /// Use preview studio hemisphere + rim lighting instead of original PC SH + dynamic lights
    #[arg(long)]
    studio_light: bool,

    /// Use the previous uniform material state and batching for visual comparison
    #[arg(long)]
    legacy_materials: bool,

    /// Initial render view
    #[arg(long, value_enum, default_value = "lit")]
    view: CliDiagnosticMode,

    /// Print the closest geometry hit along the initial camera's center ray
    #[arg(long)]
    inspect: bool,

    /// Shader animation time in seconds (also sets the starting time for live windows)
    #[arg(long, default_value_t = 0.0, value_parser = parse_finite_f32)]
    time: f32,
}

impl Cli {
    fn camera_settings(&self) -> (CameraOptions, OrbitOptions) {
        let mode = if self.walk {
            CameraMode::Walk
        } else {
            self.camera
                .map(CameraMode::from)
                .unwrap_or(if self.eye.is_some() {
                    CameraMode::FreeFly
                } else {
                    CameraMode::Orbit
                })
        };
        let camera = CameraOptions {
            mode,
            yaw_deg: self.yaw,
            pitch_deg: self.pitch,
            eye: self.eye,
            move_speed: self.move_speed,
        };
        let orbit = OrbitOptions {
            target: self.orbit_target,
            zoom: self.orbit_zoom,
        };
        (camera, orbit)
    }
}

fn parse_vec3(raw: &str) -> Result<[f32; 3], String> {
    let parts: Vec<&str> = raw.split(',').collect();
    if parts.len() != 3 {
        return Err(format!("expected `x,y,z`, got `{raw}`"));
    }
    let parse_one = |s: &str| -> Result<f32, String> {
        let val: f32 = s
            .trim()
            .parse()
            .map_err(|err| format!("invalid float `{s}`: {err}"))?;
        if !val.is_finite() {
            return Err(format!("non-finite coordinate `{s}`"));
        }
        Ok(val)
    };
    Ok([
        parse_one(parts[0])?,
        parse_one(parts[1])?,
        parse_one(parts[2])?,
    ])
}

fn parse_orbit_zoom(raw: &str) -> Result<f32, String> {
    let zoom = raw.parse().map_err(|err| format!("invalid float: {err}"))?;
    if !(0.15..=8.0).contains(&zoom) {
        return Err("orbit zoom must be between 0.15 and 8".into());
    }
    Ok(zoom)
}

fn parse_finite_f32(raw: &str) -> Result<f32, String> {
    let val: f32 = raw.parse().map_err(|err| format!("invalid float: {err}"))?;
    if !val.is_finite() {
        return Err(format!("non-finite time `{raw}`"));
    }
    Ok(val)
}

fn main() {
    if let Err(err) = run() {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let (camera_options, orbit) = cli.camera_settings();
    let primary = if let Some(index) = cli.entry {
        SceneSource::Hunk(HunkSelector::Entry(index))
    } else if let Some(stem) = cli.hunk {
        SceneSource::Hunk(HunkSelector::Hunk(stem))
    } else if let Some(manifest) = cli.manifest {
        SceneSource::Manifest(manifest)
    } else {
        unreachable!("clap enforces primary_source")
    };

    let mut extra = Vec::with_capacity(
        cli.extra_entries.len() + cli.extra_hunks.len() + cli.extra_manifests.len(),
    );
    for index in cli.extra_entries {
        extra.push(SceneSource::Hunk(HunkSelector::Entry(index)));
    }
    for stem in cli.extra_hunks {
        extra.push(SceneSource::Hunk(HunkSelector::Hunk(stem)));
    }
    for manifest in cli.extra_manifests {
        extra.push(SceneSource::Manifest(manifest));
    }

    let locale = Some(cli.locale.as_str());

    if cli.list_models {
        let listing = list_sources_from_packfile(&cli.packfile, &primary, &extra, locale)?;
        println!("Models ({}):", listing.models.len());
        for m in &listing.models {
            println!(
                "  {} — draws: {}, batches: {}, triangles: {}, materials: {}, skinned_draws: {}",
                m.name,
                m.draw_count,
                m.total_batches,
                m.total_triangles,
                m.material_count,
                m.skinned_draws
            );
        }
        println!("Textures ({}):", listing.textures.len());
        for t in &listing.textures {
            println!(
                "  resource='{}' tex='{}' {}x{} mips={} {:?}",
                t.resource_name, t.texture_name, t.width, t.height, t.mip_count, t.format
            );
        }
        return Ok(());
    }

    let (mut scene, mut render_data, level_stats, level_hunks) = if cli.level {
        let options = LevelLoadOptions {
            primary,
            extra,
            locale: Some(cli.locale),
            all_regions: cli.all_regions,
            trigger_regions: cli.trigger_regions,
            regions: cli.regions.clone(),
            hide_gameplay_characters: cli.cutscene.is_some(),
        };
        let (scene, stats, render_data, loaded_hunks) = if cli.legacy_materials {
            let (scene, stats) = SceneData::from_level_packfile(&cli.packfile, &options)?;
            (scene, stats, SceneRenderData::default(), Vec::new())
        } else {
            SceneData::from_level_packfile_with_states_and_hunks(&cli.packfile, &options)?
        };
        if cli.list_cutscenes {
            let cutscenes = list_available_cutscenes(&loaded_hunks)?;
            println!("Cutscenes in '{}' ({}):", scene.model_name, cutscenes.len());
            for cs in &cutscenes {
                println!(
                    "  {:28} camera={:24} shots={:2} dur={:6.2}s actors={} audio_hash=0x{:08x}",
                    cs.name,
                    cs.camera_model,
                    cs.shot_count,
                    cs.total_duration_sec,
                    cs.actor_count,
                    cs.audio_hash
                );
            }
            return Ok(());
        }
        eprintln!(
            "Loaded level '{}' (hunks={}, regions={}, region_models={}, placed_instances={}, unique_models={}, batches={}, textures={}, triggers={}, center={:?}, radius={:.3})",
            scene.model_name,
            stats.hunks_loaded,
            stats.regions_loaded,
            stats.static_region_models,
            stats.placed_instances,
            stats.unique_models_used,
            scene.batches.len(),
            scene.textures.len(),
            scene.region_graph.as_ref().map_or(0, |g| g.triggers.len()),
            scene.center,
            scene.radius
        );
        if !stats.missing_models.is_empty() {
            eprintln!(
                "Warning: missing placed models ({}): {:?}",
                stats.missing_models.len(),
                stats.missing_models
            );
        }
        (scene, render_data, Some(stats), loaded_hunks)
    } else {
        let model_name = cli.model.as_deref();
        let (scene, render_data) = SceneData::load_from_sources(
            &cli.packfile,
            &primary,
            &extra,
            locale,
            model_name,
            !cli.legacy_materials,
        )?;
        eprintln!(
            "Loaded model '{}' ({} batches, {} textures, {} clips, center={:?}, radius={:.3})",
            scene.model_name,
            scene.batches.len(),
            scene.textures.len(),
            render_data
                .animation
                .as_ref()
                .map_or(0, |anim| anim.clips().len()),
            scene.center,
            scene.radius
        );
        (scene, render_data, None, Vec::new())
    };

    let mut cutscene_player = if let Some(cs_arg) = cli.cutscene.as_deref() {
        let requested = (!cs_arg.eq_ignore_ascii_case("auto")).then_some(cs_arg);
        let player = CutscenePlayer::from_level_hunks(
            &level_hunks,
            requested,
            &mut scene,
            &mut render_data,
            !cli.legacy_materials,
        )?;
        eprintln!(
            "Loaded cutscene '{}' (shots={}, duration={:.2}s, actors={})",
            player.name(),
            player.shot_count(),
            player.total_duration_sec(),
            player.actor_count(),
        );
        Some(player)
    } else {
        None
    };

    if !scene.missing_textures.is_empty() {
        eprintln!(
            "Warning: missing textures (using white fallback): {:?}",
            scene.missing_textures
        );
    }

    let mut camera = Camera::from_options_with_orbit(&scene, &camera_options, &orbit);
    let diagnostic_mode = DiagnosticMode::from(cli.view);
    let SceneRenderData {
        materials,
        provenance,
        mut animation,
        skewing,
        ..
    } = render_data;
    let region_options = RegionRenderOptions {
        trigger_regions: cli.trigger_regions,
        explicit_regions: cli.regions,
        show_triggers: cli.show_triggers,
    };
    let initial_visibility =
        RegionVisibility::from_scene_and_options(&scene, &region_options, camera.eye().to_array())?;

    if cli.list_clips {
        let summaries = animation
            .as_ref()
            .map(|anim| anim.clip_summaries())
            .unwrap_or_default();
        println!("Clips for '{}' ({}):", scene.model_name, summaries.len());
        for clip in &summaries {
            println!(
                "  [{:2}] {:20} hash=0x{:08x} dur={:.4}s tracks={} events={}",
                clip.index,
                clip.name,
                clip.hash,
                clip.duration_sec,
                clip.track_count,
                clip.event_count
            );
        }
        return Ok(());
    }

    if let Some(anim) = &mut animation {
        anim.set_time_sec(cli.time);
        if let Some(clip_name) = cli.clip.as_deref() {
            anim.select_clip_by_name(clip_name)?;
            anim.set_playing(true);
            anim.apply_to_scene(&mut scene)?;
        }
    }

    if cli.inspect {
        print_center_inspection_with_regions(
            &camera,
            &scene,
            &materials,
            &provenance,
            &initial_visibility,
        );
    }

    let lighting_options = LightingOptions {
        no_fog: cli.no_fog,
        studio_light: cli.studio_light,
        no_cull: cli.no_cull,
    };

    if let Some(skewing) = &skewing {
        skewing.apply_at_time(&mut scene, cli.time);
    }
    if let Some(cutscene) = &mut cutscene_player {
        let (frame, cam_pose, _) = cutscene.apply_at_time(&mut scene, cli.time)?;
        camera.set_cutscene_pose(Some(cam_pose));
        camera.set_fade_alpha(frame.fade_alpha);
        eprintln!(
            "Cutscene '{}' at t={:.2}s -> shot {} ('{}', local_t={:.2}s, fov={:.1}deg, eye={:?}, fwd={:?}, fade={:.2})",
            cutscene.name(),
            cli.time,
            frame.shot_index + 1,
            frame.clip_name,
            frame.shot_time_sec,
            cam_pose.fov_y_deg,
            cam_pose.eye,
            cam_pose.forward,
            frame.fade_alpha,
        );
    }

    let collision_mode = if cli.collision_only {
        CollisionRenderMode::Only
    } else if cli.collision {
        CollisionRenderMode::Overlay
    } else {
        CollisionRenderMode::Off
    };

    if let Some(screenshot_path) = cli.screenshot {
        let started = cli.diagnostics.then(Instant::now);
        let (rgba, stats) = render_offscreen_with_all_options(
            &scene,
            cli.width,
            cli.height,
            &camera,
            &materials,
            diagnostic_mode,
            cli.time,
            &region_options,
            lighting_options,
            collision_mode,
        )?;
        if let Some(started) = started {
            let SceneCounts {
                draws,
                triangles,
                vertices,
                textures,
            } = SceneCounts::from_scene_with_visibility(&scene, &initial_visibility);
            let region_info = if !scene.region_names.is_empty()
                && initial_visibility.active_regions().is_some()
            {
                format!(
                    " active_regions={}/{}",
                    initial_visibility.active_region_count(scene.region_names.len()),
                    scene.region_names.len()
                )
            } else {
                String::new()
            };
            eprintln!(
                "Offscreen render_ms={:.2} view={} viewport={}x{} draws={draws} triangles={triangles} vertices={vertices} textures={textures} uploaded_textures={} texture_bytes={} pipelines={} material_bindings={}{region_info}",
                started.elapsed().as_secs_f64() * 1_000.0,
                diagnostic_mode.name(),
                cli.width,
                cli.height,
                stats.uploaded_textures,
                stats.texture_bytes,
                stats.pipeline_count,
                stats.material_binding_count,
            );
            let time_flag = if cli.time != 0.0 {
                format!(" --time={}", cli.time)
            } else {
                String::new()
            };
            eprintln!(
                "Camera arguments {} --width={} --height={} --view={}{time_flag}",
                camera.reproduction_args(),
                cli.width,
                cli.height,
                diagnostic_mode.name(),
            );
        }
        write_png(&screenshot_path, cli.width, cli.height, &rgba)?;
        eprintln!(
            "Wrote {}x{} screenshot to {}",
            cli.width,
            cli.height,
            screenshot_path.display()
        );
    } else {
        run_window_with_render_options(
            scene,
            cli.width,
            cli.height,
            &WindowOptions {
                camera: camera_options,
                orbit,
                max_frames: cli.max_frames,
                diagnostics: cli.diagnostics,
                materials,
                provenance,
                diagnostic_mode,
                level_stats,
                time_sec: cli.time,
                animation,
                skewing,
                cutscene: cutscene_player,
                sound_dir: cli.sound_dir.clone(),
                regions: region_options,
                lighting: lighting_options,
                collision_mode,
                no_vsync: cli.no_vsync,
            },
        )?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printed_camera_arguments_recreate_orbit_and_fly_views() {
        let scene = SceneData {
            model_name: "Camera CLI fixture".to_owned(),
            batches: Vec::new(),
            textures: Vec::new(),
            bounds_min: [-10.0; 3],
            bounds_max: [10.0; 3],
            center: [0.0; 3],
            radius: 10.0,
            missing_textures: Vec::new(),
            region_graph: None,
            region_names: Vec::new(),
            scene_lighting: None,
            collision_world: None,
        };
        let mut original = Camera::from_options_with_orbit(
            &scene,
            &CameraOptions::default(),
            &OrbitOptions {
                target: Some([-2.5, 3.25, 7.0]),
                zoom: 0.83,
            },
        );

        for mode in [CameraMode::Orbit, CameraMode::FreeFly] {
            original.apply_mouse_drag(37.0, -79.0);
            original.apply_mouse_wheel(1.25);
            let args = original.reproduction_args();
            let cli = Cli::try_parse_from(
                ["viewer", "--packfile", "fixture.dat", "--entry", "1"]
                    .into_iter()
                    .chain(args.split_whitespace()),
            )
            .unwrap();
            let (camera_options, orbit) = cli.camera_settings();
            let recreated = Camera::from_options_with_orbit(&scene, &camera_options, &orbit);
            assert_eq!(mode, recreated.mode());
            assert_eq!(original.view_matrix(), recreated.view_matrix());
            assert_eq!(
                original.proj_matrix(1280, 720),
                recreated.proj_matrix(1280, 720)
            );
            original.toggle_mode();
        }
    }
}
