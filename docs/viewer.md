# Textured 3D Model Viewer

`back2frights-viewer` is a native Rust `wgpu` (Vulkan-first, falling back to `Backends::PRIMARY`) 3D textured model renderer for PC `Packfile.dat` archives.

## Building

Run from the workspace root:

```sh
cargo build --locked -p back2frights-viewer
```

## Listing models and textures

Inspect all `RenderModelTemplate` and `RenderTextureSet` resources inside a `.hnk` entry (selected either by zero-based `--entry` index or by `--hunk` stem resolved as `pc/hunkfiles/<stem>.hnk`):

```sh
cargo run --locked -p back2frights-viewer -- \
  --packfile /path/to/pc/Packfile.dat \
  --hunk ScoobyClassic \
  --list-models
```

Use `--extra-entry <INDEX>` or `--extra-hunk <STEM>` (repeatable) to include additional `.hnk` archives when textures live in another hunk.

## Offscreen PNG rendering

Render a model offscreen (`Rgba8UnormSrgb` color + `Depth32Float` depth) and write an RGBA8 PNG:

```sh
cargo run --locked -p back2frights-viewer -- \
  --packfile /path/to/pc/Packfile.dat \
  --hunk ScoobyClassic \
  --model CharacterScooby \
  --screenshot /tmp/scooby.png \
  --width 1024 --height 768 \
  --yaw 35 --pitch 15
```

- `--model <NAME>` is optional; when omitted, the first `RenderModelTemplate` with at least one draw batch is selected.
- Default camera orientation (`--yaw 35 --pitch 15`) frames the front three-quarter view (`+Y` up, model facing `+Z`).

## Interactive window

Omit `--screenshot` to open a native `winit` window on Linux (X11/Wayland) backed by `wgpu`:

```sh
cargo run --locked -p back2frights-viewer -- \
  --packfile /path/to/pc/Packfile.dat \
  --hunk ScoobyClassic \
  --model CharacterScooby
```

Pass `--max-frames <N>` to exit automatically after `N` rendered frames (useful for smoke tests).

### Controls

- **Left-mouse drag**: Orbit camera yaw and pitch
- **Mouse wheel**: Zoom in / out
- **`R`**: Reset camera orientation and zoom
- **`Space`**: Toggle turntable auto-rotation
- **`Esc`**: Quit
