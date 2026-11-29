# Architecture

This document describes the project direction. Implementation decisions will be recorded as the relevant game data and runtime behavior are understood.

## Platform and game data

The target is a native Rust application for GNU/Linux and Windows. It will load supported versions of the PC game from an installation path supplied by the player. Identify the release before loading data and keep that installation read-only. Save Back2Frights settings, saves, and any generated files separately.

Keep file parsing separate from game behavior so that each format can be tested against independently authored fixtures. Document the source files, observed field layouts, and compatibility limits in [docs/formats](docs/formats/). Let the first playable scene establish which runtime interfaces are needed.

## Implemented archive access

The `back2frights-packfile` Rust library owns a seekable input and exposes entries in directory order. A caller can look up an entry by index or stored hash and decode it into a writer or a size-limited buffer. The CLI uses the same API. Future asset loading can keep the archive open and request individual entries directly. Hash-only lookups that match several entries return the candidate indices. Resolving those matches to logical assets will require evidence about paths and runtime lookup rules. [PC packfile format](docs/formats/pc-packfile.md) · [Reader guide](docs/packfile-cli.md)

## Runtime and rendering

Begin by reproducing the behavior and presentation of a small representative scene. Keep game simulation timing independent of renderer frame rate. Define repeatable scenes and conditions for measuring frame times and frame pacing.

Use wgpu with a Vulkan path on the supported platforms. The classic mode will reproduce the original look using the supplied data. The enhanced mode will add physically based rendering and allow hardware ray tracing where the selected graphics backend and device support it. The enhanced mode should remain usable with ray tracing disabled.

## Mods, scripting, and editor

Rhai is the planned scripting language. Define the script interface around demonstrated modding and editor use cases as those milestones approach. Keep campaign and level authoring data separate from the supplied installation.

The planned integrated 3D editor should use the runtime's scene loading and playback so authors can test levels and campaigns with the same engine that players use. Establish the original scene and campaign structure before choosing a public authoring format.
