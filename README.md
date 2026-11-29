# Back2Frights

Back2Frights is an independent open-source compatibility engine project for the PC release of *Scooby-Doo! First Frights*. Players will supply their own copy of the original game. The project will distribute its independently authored work and keep original game files, artwork, and code outside the repository and releases.

The first implemented component is a Rust library and command-line reader for the original PC packfile. To enumerate entries from a local install:

```sh
cargo run --locked --bin packfile -- list /path/to/pc/Packfile.dat --json
```

The [reader guide](docs/packfile-cli.md) covers inspection, extraction and use from Rust, and [the native model viewer guide](docs/viewer.md) covers inspecting and rendering 3D models. The [format specification](docs/formats/pc-packfile.md) explains the underlying evidence. Track current work and open questions in [PROGRESS.md](PROGRESS.md).

The model and level viewer now uses the PC archive's draw queues for cutout, transparency, additive effects, culling, and depth writes. Use its live diagnostics and the same camera flags for before-and-after captures. [Viewer controls and comparison commands](docs/viewer.md)

## Screenshots

These renders were captured natively on GNU/Linux using `back2frights-viewer` (`wgpu` + Vulkan on AMD Radeon RX 6650 XT / RADV) from a user-supplied PC `Packfile.dat`, while original game files remain outside the repository. See [the native model viewer guide](docs/viewer.md) for usage details.

![CharacterScooby three-quarter view](docs/screenshots/scooby-3q.png)
*`CharacterScooby` — three-quarter view (`--yaw 35 --pitch 15`)*

![CharacterScooby front view](docs/screenshots/scooby-front.png)
*`CharacterScooby` — front view (`--yaw 0 --pitch 10`)*

![CharacterScoobyNunchucks three-quarter view](docs/screenshots/scooby-nunchucks.png)
*`CharacterScoobyNunchucks` — three-quarter view (`--yaw 35 --pitch 15`)*

## Goals

- Run the PC game natively on GNU/Linux and Windows with an engine written in Rust.
- Use wgpu with a Vulkan rendering path and improve frame times and frame pacing.
- Provide a classic graphics mode that preserves the original presentation and an enhanced mode with physically based rendering and optional hardware ray tracing.
- Support mods and Rhai scripting, with an integrated 3D editor for creating levels and campaigns.

Use the [architecture notes](ARCHITECTURE.md) for technical direction, the [roadmap](ROADMAP.md) for milestone order, and [AGENTS.md](AGENTS.md) for the shared Codex and Google Antigravity workflow.

## License

Back2Frights's independently authored work is licensed under the GNU General Public License, version 3 or any later version (`GPL-3.0-or-later`). See [LICENSE](LICENSE) for the full version 3 text.
