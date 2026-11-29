# Contributing to Back2Frights

Thank you for your interest in contributing to **Back2Frights**, an independent open-source compatibility engine for *Scooby-Doo! First Frights* written in Rust and licensed under [`GPL-3.0-or-later`](LICENSE).

You do **not** need reverse-engineering experience or a copy of the original game to contribute. Many valuable tasks—such as `wgpu` rendering improvements, Windows testing, synthetic test fixtures, CLI ergonomics, and documentation—can be developed and tested entirely with the workspace's synthetic test suite.

## Ground Rules

- **License**: All contributions are licensed under the GNU General Public License, version 3 or any later version ([LICENSE](LICENSE)).
- **No proprietary assets or code**: Never commit original game files, extracted assets, proprietary binaries, or copies of original game code. Keep local game installations read-only and outside the repository checkout.
- **Clean-room tests**: Automated tests committed to the repository must use independently authored synthetic fixtures.
- **Evidence-driven reverse engineering**: Record verified findings (with source files, offsets, or executable addresses) separately from hypotheses in [docs/research/](docs/research/), [docs/formats/](docs/formats/), and [docs/decisions/](docs/decisions/).
- **Safe Rust**: Keep `#![forbid(unsafe_code)]` intact in `back2frights-packfile` and `back2frights-viewer` unless a clearly justified, isolated boundary requires otherwise.

For the full engineering workflow shared by human and AI contributors, see [AGENTS.md](AGENTS.md).

## Getting Started

### Prerequisites

- A recent Rust toolchain (`edition = "2024"`, `rustc`/`cargo`).
- For `back2frights-viewer`: a Vulkan-capable GPU/driver (or another `wgpu` primary backend) and windowing libraries on GNU/Linux or Windows.
- Optional: a local PC copy of *Scooby-Doo! First Frights* (`pc/Packfile.dat`) kept outside the repository for validating parsers and rendering models.

### Running Tests Without Game Files

All unit and integration tests run out of the box using synthetic fixtures (including an offscreen `wgpu` render test):

```sh
cargo test --workspace --locked
cargo test --locked --no-default-features
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
```

### Validating Against a Local `Packfile.dat` (Optional)

If you have a local PC copy of the game:

```sh
# Audit all packfile entries, textures, models, and animation clips
cargo run --locked --example audit_assets -- /path/to/pc/Packfile.dat

# List models and textures in a hunk
cargo run --locked -p back2frights-viewer -- --packfile /path/to/pc/Packfile.dat --entry 1384 --list-models

# Open a textured 3D model in the native viewer
cargo run --locked -p back2frights-viewer -- --packfile /path/to/pc/Packfile.dat --entry 1384 --model CharacterScooby
```

See [docs/packfile-cli.md](docs/packfile-cli.md) and [docs/viewer.md](docs/viewer.md) for more options.

## Where to Help

Check [ROADMAP.md](ROADMAP.md) and [PROGRESS.md](PROGRESS.md) for current priorities. Great areas for new contributors include:

- **Rendering (`wgpu`)**: Shader effects beyond basic `diffuse` (`diffuse_rim`, `diffuse_uvanim`, `diffuse_outline`, `waterwii`), camera/UI controls, and enhanced PBR prototyping.
- **Platform Support**: Verifying and fixing Windows builds and CI workflows.
- **Skeletal Animation**: Decoding embedded keyframe tracks and playback for `RenderModelTemplate` ([docs/formats/pc-model.md](docs/formats/pc-model.md)).
- **Levels & Entities**: Documenting and parsing `EntityPlacement`, `NavNetwork`, and `ClankBodyTemplate` collision data ([docs/research/pc-resources.md](docs/research/pc-resources.md)).
- **Audio**: Investigating and decoding `SqueakSample`, `SqueakStream`, and `.raw` sound assets.

## Submitting Changes

1. Fork or branch from `main` using a descriptive branch name (e.g., `feat/...`, `fix/...`, `docs/...`).
2. Keep commits focused and well-scoped.
3. Run `cargo test --workspace --locked`, `cargo test --locked --no-default-features`, `cargo fmt --all --check`, and `cargo clippy --workspace --all-targets --locked -- -D warnings`.
4. Update [PROGRESS.md](PROGRESS.md) and relevant files under `docs/` when adding format support or completing a milestone.
5. Open a pull request describing what you changed, what you tested, and any remaining open questions.
