# Project state · 2026-11-29

Back2Frights can enumerate, inspect, and extract assets from the fingerprinted PC packfile, parse its `.files` manifests, `.hnk` resource containers, 2D `RenderTextureSet` mip chains (with pure-Rust RGBA8 decoding), and full `RenderModelTemplate` draw/material/skin/skeleton/clip data, and render textured 3D models natively via `wgpu` (Vulkan). [Reader guide](docs/packfile-cli.md) · [Viewer guide](docs/viewer.md)

| Completed | Evidence |
|---|---|
| Project goals, license and shared agent handoff | [Overview](README.md), [engineering instructions](AGENTS.md), [Antigravity entry point](GEMINI.md) |
| Located and hashed all 5,691 source archive files, compared 15 loose copies | [Source identity and search limits](docs/research/README.md), [manifest](docs/research/pc-files.tsv) |
| Checked the community format description against all 1,603 packfile records | [Layout, independent audit, compression and hash matches](docs/formats/pc-packfile.md) |
| Implemented native Rust library and CLI with synthetic automated tests | [Reader and CLI usage](docs/packfile-cli.md) |
| Configured REA's Ghidra provider for the fingerprinted PC executable | [Local configuration and saved program](docs/research/tools.md#ghidra-provider-on-void-linux) |
| Recovered PC path hashing, archive lookup, `.files` manifests, `.hnk` containers, textures, model buffers, and native handler dispatch | [Resource lookup, inventory and handlers](docs/research/pc-resources.md), [format notes](docs/formats/README.md) |
| Implemented borrowed Rust parsers (`Manifest`, `HunkFile`, `Texture2d`, `MeshBuffers`, `AnimationClips`), `packfile_name_hash`, synthetic tests, and full-packfile audit example | `src/lib.rs`, `src/assets.rs`, `src/assets/{files,hunk,graphics}.rs`, `tests/assets.rs`, `examples/audit_assets.rs` |
| Pure-Rust RGBA8 texture decoding (`Dxt1`, `Dxt5`, `Bgra8`, `Rgb565`) and descriptor name extraction | [Texture notes](docs/formats/pc-texture.md), `src/assets/texture_decode.rs`, `tests/texture_decode.rs` |
| Full `RenderModelTemplate` draw/material/skin/skeleton parser and left-handed D3D9 coordinate convention | [Model notes](docs/formats/pc-model.md), `src/assets/model.rs`, `tests/model_parser.rs` |
| `wgpu` Vulkan 3D textured model viewer (`crates/back2frights-viewer`) with offscreen PNG and interactive X11/Wayland window | [Viewer guide](docs/viewer.md), `crates/back2frights-viewer/`, `crates/back2frights-viewer/tests/render_synthetic.rs` |
| Updated shared and platform-specific agent handoff instructions | [AGENTS.md](AGENTS.md), [GEMINI.md](GEMINI.md) |

## Verification

The Python audit verified all wrapper signatures, ranges, checksums, stream boundaries and decoded sizes. Each of the 13 repeated hashes resolves to 27 records with identical decoded data on this copy. All 13 groups match known loose shaders by both SHA-256 of the decoded content and FNV-1a of the relative path.

On GNU/Linux, an independent consumer of the Rust library opened the original archive once, sorted the entries by physical offset, and streamed them through `copy_entry` to SHA-256. The resulting 2,137,621,461 bytes matched the Python digest in the format notes. Every row in the CLI JSON listing matched the reference directory and wrapper. Individual extraction by index and unique hash produced the same reference digest, ambiguous extraction reported the matching indices, and an existing output file retained its contents.

Using Ghidra against `Scooby.exe` (via REA checkpoint restore, where the preserved pre-rename Ghidra checkpoint retains `ReFrighted_*` function symbol names alongside verified virtual addresses), static analysis verified `ReFrighted_JoinPackfilePath` (`0x50e9ea`), `ReFrighted_HashFoldedString` (`0x4600a0`), `ReFrighted_PackfileLookup` (`0x50ea56`), `ReFrighted_ReadPackfileDirectory` (`0x50eee8`), `ReFrighted_ReadZlsStream` (`0x50dfa0`), and resource-class dispatch handlers. Applying `packfile_name_hash` resolved a concrete non-shader manifest-to-resource chain: entries `450` (`0x57ccb638`, `pc/hunkfiles/GUIAssets.files`), `780` (`0x7f63d892`, `pc/hunkfiles/GUIAssets_en_GB.files`), `9` (`0x022e73aa`, `pc/hunkfiles/GUIAssets_en_GB.hnk` with `StringTable` `PCGUI_en_GB`), and `1384` (`0xdfca6391`, `pc/hunkfiles/ScoobyClassic.hnk` with `CharacterScooby`, `CharacterScoobyNunchucks`, and `Player_ScoobyDoo`).

Running `cargo run --example audit_assets` against the fingerprinted PC `Packfile.dat` validated all 1,603 entries (628 `.files`, 624 `.hnk`, 351 shader effects, 0 unknown), every `RenderTextureSet` (13,833 textures: 9,384 `Dxt1`, 4,293 `Dxt5`, 151 `Bgra8`, 5 `Rgb565`), and every `RenderModelTemplate` (6,604 models containing 7,171 mesh buffer pairs, 49,485 rigid draws, 1,600 skinned draws, 70,606 batches, 17,153 materials, and 18,233 animation clips), matching `~/.local/share/back2frights/asset-phase/audit.tsv`.

On AMD Radeon RX 6650 XT (RADV NAVI23, Vulkan), `crates/back2frights-viewer` was verified both offscreen (synthetic textured cube, `CharacterScooby` with corrected left-handed D3D9 camera projection showing non-mirrored `"SD"` collar tag in `/tmp/` screenshots, and `CharacterScoobyNunchucks`) and in an interactive X11 window (`--max-frames 3`).

All 27 workspace tests (`9` in `tests/assets.rs`, `3` in `tests/model_parser.rs`, `9` in `tests/packfile.rs`, `5` in `tests/texture_decode.rs`, and `1` in `crates/back2frights-viewer/tests/render_synthetic.rs`) passed with `cargo test --workspace --locked`. All 23 root-crate library tests (`9` in `tests/assets.rs`, `3` in `tests/model_parser.rs`, `6` in `tests/packfile.rs`, and `5` in `tests/texture_decode.rs`) also passed with CLI dependencies disabled (`--no-default-features`). Formatting and lint checks passed with `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`. The Windows build remains unverified.

REA enumerated 9,154 procedures in `Scooby.exe`, decompiled the entry point and returned a cross-reference corroborated by GNU objdump. Fresh MCP processes restored the saved Ghidra Program without rerunning auto-analysis. [Smoke-test evidence and reuse instructions](docs/research/tools.md#smoke-test-against-the-pc-executable)

## Next decision

Select the next subsystem under user direction (such as `RenderModelTemplate` keyframe animation playback, remaining `.hnk` resource classes like `StringTable`/`TSEDataTable`/`TSEFontDescriptor`/`EntityPlacement`/`LiteScript`/`ClankBodyTemplate`/`NavNetwork`/`RenderSprite`/`SqueakSample`/`SqueakStream`, or project rename). Retail edition and non-PC layouts remain open.
