# Textured 3D Model & Level Viewer

`back2frights-viewer` is a native Rust `wgpu` (Vulkan-first, falling back to `Backends::PRIMARY`) 3D textured model and level renderer for PC `Packfile.dat` archives.

## Building

Run from the workspace root:

```sh
cargo build --locked -p back2frights-viewer
```

## Listing models and textures

Inspect all `RenderModelTemplate` and `RenderTextureSet` resources inside one or more `.hnk` entries or `.files` manifest chains (selected by `--entry <INDEX>`, `--hunk <STEM>`, or `--manifest <STEM>` with `--locale <LOCALE>`, defaulting to `en-GB`):

```sh
cargo run --locked -p back2frights-viewer -- \
  --packfile /path/to/pc/Packfile.dat \
  --hunk ScoobyClassic \
  --list-models
```

Use `--extra-entry <INDEX>`, `--extra-hunk <STEM>`, or `--extra-manifest <STEM>` (repeatable) to include additional `.hnk` archives or manifest chains when models or textures live in another hunk.

## Rendering a single model

Render a single `RenderModelTemplate` offscreen to an RGBA8 PNG (`--screenshot`) or interactively:

```sh
cargo run --locked -p back2frights-viewer -- \
  --packfile /path/to/pc/Packfile.dat \
  --hunk ScoobyClassic \
  --model CharacterScooby \
  --screenshot /tmp/scooby.png \
  --width 1024 --height 768 \
  --yaw 35 --pitch 15
```

- `--model <NAME>` is optional in single-model mode; when omitted, the first `RenderModelTemplate` with at least one draw batch is selected.
- Default camera orientation (`--yaw 35 --pitch 15`) frames the front three-quarter view (`+Y` up, model facing `+Z`).

## Rendering a 3D level or region scene

Pass `--level` to assemble static region terrain (`<region>` and `<region>_Skewing`), resolve `.files` manifest chains and aliases, and instantiate all `EntityPlacement` model references (`EntityRecord::d3d9_world_transform`) in D3D9 left-handed 3D space:

```sh
# Single region with base level assets and a street-level free-fly camera:
cargo run --locked --release -p back2frights-viewer -- \
  --packfile /path/to/pc/Packfile.dat \
  --manifest E2_L1_LOAD_01 \
  --extra-manifest E2_L1 \
  --level \
  --camera fly \
  --eye 135.4,5.2,116.7 \
  --yaw -146 --pitch -12 \
  --screenshot /tmp/e2-l1-street.png

# Full multi-region level following EntityLevelRegion references automatically:
cargo run --locked --release -p back2frights-viewer -- \
  --packfile /path/to/pc/Packfile.dat \
  --manifest E2_L1 \
  --level --all-regions
```

- `--camera <orbit|fly>` selects the initial camera mode (`orbit` by default, or `fly` automatically whenever `--eye <X,Y,Z>` is supplied).
- `--move-speed <UNITS_PER_SEC>` overrides the default free-fly base speed.

## Interactive window

Omit `--screenshot` to open a native `winit` window on Linux (X11/Wayland) backed by `wgpu`:

```sh
cargo run --locked -p back2frights-viewer -- \
  --packfile /path/to/pc/Packfile.dat \
  --manifest E2_L1_LOAD_01 \
  --extra-manifest E2_L1 \
  --level \
  --camera fly
```

Pass `--max-frames <N>` to exit automatically after `N` rendered frames (useful for smoke tests).

### Controls

- **`Tab`**: Toggle between `Orbit` and `FreeFly` camera modes without jumping the view
- **`R`**: Reset camera mode, position, and orientation
- **`Esc`**: Quit

#### Orbit mode
- **Left-mouse drag**: Orbit camera yaw and pitch
- **Mouse wheel**: Zoom in / out
- **`Space`**: Toggle turntable auto-rotation

#### Free-Fly mode
- **Left- or right-mouse drag**: Look around (yaw / pitch)
- **`W` / `S`**: Move forward / backward
- **`A` / `D`**: Strafe left / right
- **`E` / `Space`** and **`Q` / `Ctrl`**: Move up / down
- **`Shift`**: Hold for 3× movement speed boost
- **Mouse wheel**: Adjust base fly speed
