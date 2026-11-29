#![forbid(unsafe_code)]

use std::path::PathBuf;

use back2frights_viewer::{
    DEFAULT_HEIGHT, DEFAULT_PITCH_DEG, DEFAULT_WIDTH, DEFAULT_YAW_DEG, HunkSelector, SceneData,
    SceneLoadOptions, list_hunks_from_packfile, render_offscreen, run_window, write_png,
};
use clap::Parser;

#[derive(Debug, Parser)]
#[command(
    name = "back2frights-viewer",
    about = "Native wgpu 3D textured model renderer for Back2Frights PC packfiles"
)]
struct Cli {
    /// Path to PC Packfile.dat
    #[arg(long)]
    packfile: PathBuf,

    /// Zero-based Packfile entry index of the primary .hnk archive
    #[arg(long, conflicts_with = "hunk", required_unless_present = "hunk")]
    entry: Option<usize>,

    /// Hunk stem of the primary .hnk (resolved as pc/hunkfiles/<stem>.hnk)
    #[arg(long, conflicts_with = "entry", required_unless_present = "entry")]
    hunk: Option<String>,

    /// Additional Packfile entry indices to load textures from
    #[arg(long = "extra-entry")]
    extra_entries: Vec<usize>,

    /// Additional hunk stems to load textures from
    #[arg(long = "extra-hunk")]
    extra_hunks: Vec<String>,

    /// Name of the RenderModelTemplate to display (defaults to first non-empty model)
    #[arg(long)]
    model: Option<String>,

    /// List models and textures in the selected hunk(s) and exit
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

    /// Initial camera yaw angle in degrees
    #[arg(long, default_value_t = DEFAULT_YAW_DEG)]
    yaw: f32,

    /// Initial camera pitch angle in degrees
    #[arg(long, default_value_t = DEFAULT_PITCH_DEG)]
    pitch: f32,

    /// Exit the interactive window automatically after N rendered frames
    #[arg(long)]
    max_frames: Option<u32>,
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
        HunkSelector::Entry(index)
    } else if let Some(stem) = cli.hunk {
        HunkSelector::Hunk(stem)
    } else {
        unreachable!("clap enforces --entry or --hunk")
    };

    let mut extra = Vec::with_capacity(cli.extra_entries.len() + cli.extra_hunks.len());
    for index in cli.extra_entries {
        extra.push(HunkSelector::Entry(index));
    }
    for stem in cli.extra_hunks {
        extra.push(HunkSelector::Hunk(stem));
    }

    if cli.list_models {
        let listing = list_hunks_from_packfile(&cli.packfile, &primary, &extra)?;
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

    let scene = SceneData::from_packfile(
        &cli.packfile,
        &SceneLoadOptions {
            primary,
            extra,
            model_name: cli.model,
        },
    )?;

    eprintln!(
        "Loaded model '{}' ({} batches, {} textures, center={:?}, radius={:.3})",
        scene.model_name,
        scene.batches.len(),
        scene.textures.len(),
        scene.center,
        scene.radius
    );
    if !scene.missing_textures.is_empty() {
        eprintln!(
            "Warning: missing textures (using white fallback): {:?}",
            scene.missing_textures
        );
    }

    if let Some(screenshot_path) = cli.screenshot {
        let rgba = render_offscreen(&scene, cli.width, cli.height, cli.yaw, cli.pitch)?;
        write_png(&screenshot_path, cli.width, cli.height, &rgba)?;
        eprintln!(
            "Wrote {}x{} screenshot to {}",
            cli.width,
            cli.height,
            screenshot_path.display()
        );
    } else {
        run_window(
            scene,
            cli.width,
            cli.height,
            cli.yaw,
            cli.pitch,
            cli.max_frames,
        )?;
    }

    Ok(())
}
