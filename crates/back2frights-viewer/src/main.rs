#![forbid(unsafe_code)]

use std::path::PathBuf;

use back2frights_viewer::{
    CameraMode, CameraOptions, DEFAULT_HEIGHT, DEFAULT_PITCH_DEG, DEFAULT_WIDTH, DEFAULT_YAW_DEG,
    HunkSelector, LevelLoadOptions, SceneData, SceneSource, list_sources_from_packfile,
    render_offscreen_with_options, run_window_with_options, write_png,
};
use clap::{ArgGroup, Parser, ValueEnum};

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
enum CliCameraMode {
    Orbit,
    Fly,
}

impl From<CliCameraMode> for CameraMode {
    fn from(mode: CliCameraMode) -> Self {
        match mode {
            CliCameraMode::Orbit => Self::Orbit,
            CliCameraMode::Fly => Self::FreeFly,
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

    /// Name of the RenderModelTemplate to display in single-model mode
    #[arg(long)]
    model: Option<String>,

    /// List models and textures in the selected source(s) and exit
    #[arg(long)]
    list_models: bool,

    /// Render offscreen and write an RGBA8 PNG screenshot instead of opening a window
    #[arg(long)]
    screenshot: Option<PathBuf>,

    /// Viewport width in pixels
    #[arg(long, default_value_t = DEFAULT_WIDTH)]
    width: u32,

    /// Viewport height in pixels
    #[arg(long, default_value_t = DEFAULT_HEIGHT)]
    height: u32,

    /// Camera mode (`orbit` or `fly`)
    #[arg(long, value_enum)]
    camera: Option<CliCameraMode>,

    /// Initial free-fly eye position as `X,Y,Z` (implies `fly` mode unless `--camera` is set)
    #[arg(long, allow_hyphen_values = true, value_parser = parse_vec3)]
    eye: Option<[f32; 3]>,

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

fn main() {
    if let Err(err) = run() {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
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

    let scene = if cli.level {
        let (scene, stats) = SceneData::from_level_packfile(
            &cli.packfile,
            &LevelLoadOptions {
                primary,
                extra,
                locale: Some(cli.locale),
                all_regions: cli.all_regions,
            },
        )?;
        eprintln!(
            "Loaded level '{}' (hunks={}, region_models={}, placed_instances={}, unique_models={}, batches={}, textures={}, center={:?}, radius={:.3})",
            scene.model_name,
            stats.hunks_loaded,
            stats.static_region_models,
            stats.placed_instances,
            stats.unique_models_used,
            scene.batches.len(),
            scene.textures.len(),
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
        scene
    } else {
        let scene = SceneData::from_sources_packfile(
            &cli.packfile,
            &primary,
            &extra,
            locale,
            cli.model.as_deref(),
        )?;
        eprintln!(
            "Loaded model '{}' ({} batches, {} textures, center={:?}, radius={:.3})",
            scene.model_name,
            scene.batches.len(),
            scene.textures.len(),
            scene.center,
            scene.radius
        );
        scene
    };

    if !scene.missing_textures.is_empty() {
        eprintln!(
            "Warning: missing textures (using white fallback): {:?}",
            scene.missing_textures
        );
    }

    let mode = cli
        .camera
        .map(CameraMode::from)
        .unwrap_or(if cli.eye.is_some() {
            CameraMode::FreeFly
        } else {
            CameraMode::Orbit
        });
    let camera_options = CameraOptions {
        mode,
        yaw_deg: cli.yaw,
        pitch_deg: cli.pitch,
        eye: cli.eye,
        move_speed: cli.move_speed,
    };

    if let Some(screenshot_path) = cli.screenshot {
        let rgba = render_offscreen_with_options(&scene, cli.width, cli.height, &camera_options)?;
        write_png(&screenshot_path, cli.width, cli.height, &rgba)?;
        eprintln!(
            "Wrote {}x{} screenshot to {}",
            cli.width,
            cli.height,
            screenshot_path.display()
        );
    } else {
        run_window_with_options(
            scene,
            cli.width,
            cli.height,
            &camera_options,
            cli.max_frames,
        )?;
    }

    Ok(())
}
