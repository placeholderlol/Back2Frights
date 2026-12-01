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

### Rendering, lighting, animation, and diagnostics

The default viewer maps each model draw's PC queue, cull selector, dynamic lighting flag (`0x0400`), and `.fxo` shader technique (`Standard`, `UvAnim`, `Sky`, `Specular`, `WaterWii`) to cached `wgpu` states and WGSL shader paths. Level scenes automatically load `EntityStaticLevelDescriptor` defaults (L2 spherical harmonics lighting, up to 3 dynamic lights, view-Z distance fog, camera-following skyboxes, and `_Skewing` animated prop parameters), apply 6-plane AABB frustum culling, and support trigger-driven region visibility.

- `--clip <NAME_OR_INDEX>` / `--list-clips`: play back or list embedded `RenderModelTemplate` skeletal animation clips on single models (use **Space** to pause/resume and **[** / **]** to cycle clips in a live window).
- `--trigger-regions` / `--regions <A,B,...>` / `--show-triggers`: switch visible regions via `EntityAreaTrigger` volumes, isolate named regions, or toggle OBB trigger wireframes (**T** in a live window).
- `--no-fog` / `--studio-light` / `--no-cull`: disable original PC distance fog, switch to the former studio preview light, or disable 6-plane AABB frustum culling for before/after comparisons.
- `--legacy-materials` selects the former uniform cutout state and batching for comparisons.
- `--time <SECONDS>` sets the shader animation timestamp (used directly for offscreen captures, or as the starting time for live windows where animated water and scrolling UVs advance continuously).
- `--view` selects `lit`, `unlit`, `normals`, `batches`, `vertex-colors`, `uv`, `depth`, `missing-textures`, or `blend`. Diagnostic colors retain the selected material's coverage and compositing.
- `--diagnostics` or **F3** show live frame intervals, CPU render time, submitted draws and triangles, loaded region and placement counts, cached pipelines and material bindings, camera pose, and uploaded RGBA8 mip bytes. The texture byte estimate excludes driver allocation overhead.
- **V** cycles the diagnostic views. **I** or `--inspect` picks the geometry along the center ray and reports its original draw, effect, technique, flags and queue when available. The CPU ray includes geometry the GPU may cull or discard.
- **P** prints camera, viewport and view flags for reuse with the same scene selectors and optional `--screenshot`. Include `--legacy-materials` in the replay command when comparing the earlier renderer. Use `--orbit-target` and `--orbit-zoom` to reproduce custom Orbit framing.

### E2_L1 comparison

With the same archive and viewport, run each view twice and append `--legacy-materials` to the first invocation. Write the two captures to different paths.

```sh
cargo run --locked --release -p back2frights-viewer -- \
  --packfile /path/to/pc/Packfile.dat \
  --manifest E2_L1_LOAD_01 --extra-manifest E2_L1 --level \
  --camera fly --eye 135.4,5.2,116.7 --yaw=-146 --pitch=-12 \
  --width 1024 --height 768 --inspect --diagnostics --screenshot /tmp/street.png

cargo run --locked --release -p back2frights-viewer -- \
  --packfile /path/to/pc/Packfile.dat \
  --manifest E2_L1_LOAD_02 --extra-manifest E2_L1 --level \
  --camera fly --eye=-9,3.1,131.7 --yaw=90 --pitch=-10 \
  --width 1024 --height 768 --inspect --diagnostics --screenshot /tmp/sewer.png
```

At the street viewpoint, the queue-5 lamp cone becomes translucent and the black rectangles around the pink glow sprites disappear. The all-regions preview can expose geometry across region boundaries. The comparison captures use the same viewer camera against the previous and current renderer. Original-game frame parity remains unverified.

### Controls

- **`Tab`**: Toggle between `Orbit` and `FreeFly` camera modes without jumping the view
- **`G`**: Toggle grounded collision-swept `Walk` mode (snaps to `ClankBodyTemplate` floor beneath camera; `WASD` walks with step-up and wall slide, `Space` jumps)
- **`C`**: Toggle `ClankBodyTemplate` collision wireframe/fill overlay (`Off` / `Overlay`)
- **`T`**: Toggle `EntityAreaTrigger` wireframe boxes
- **`R`**: Reset camera mode, position, and orientation
- **`Esc`**: Quit

CLI flags for collision and walk mode:
- `--collision`: Render `ClankBodyTemplate` collision meshes as a translucent surface-ID-colored overlay with wireframes
- `--collision-only`: Render only `ClankBodyTemplate` collision meshes (hide visual geometry)
- `--walk` (or `--camera walk`): Start in grounded collision-swept walk mode

CLI flags for in-engine cutscenes and audio:
- `--list-cutscenes`: List cutscenes available in the loaded level's `CutSceneDescriptionTable` (with shot count, duration, actor count, and audio hash)
- `--cutscene <NAME>`: Play the named in-engine cutscene (or `"auto"` for the first available cutscene) with synchronized multi-actor skeletal animation and skeleton-driven camera; combine with `--time <SEC>` and `--screenshot <PNG>` for deterministic shot captures
- `--sound-dir <PATH>`: Directory containing loose `pc/sound/*.raw` audio streams for live cutscene playback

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
