# Roadmap

See [PROGRESS.md](PROGRESS.md) for current work and verification. Start implementation milestones in the order confirmed by the user and the available evidence.

## Installation inventory and format research

The PC source archive is inventoried, and its outer packfile directory and compressed payloads are readable. A candidate next research task is to identify one non-shader entry by corroborating its stored hash and decoded structure. Use that evidence to select the next format investigation. The original game’s lookup precedence and retail edition remain open.

## First native scene

Build the smallest Rust application that can locate the supplied installation and load a representative scene. Run it on GNU/Linux and Windows. Verify the scene against the original game and turn confirmed parsing behavior into regression checks using independently created fixtures.

## Classic compatibility and performance

Extend coverage to the game flow, input, audio, save behavior, and scene transitions as each is understood. Establish repeatable frame-time and frame-pacing comparisons and use them to guide improvements. Preserve the original presentation in classic mode.

## Enhanced graphics

Add physically based rendering while preserving the choice of classic mode. Prototype hardware ray tracing once backend support and performance justify it. Verify enhanced graphics both with and without ray tracing on the supported hardware paths.

## Mods and Rhai scripting

Define an initial modding workflow around a concrete example. Document the supported data and script interfaces and verify that a player can install, run, and remove a mod.

## Integrated 3D level and campaign editor

Build a workflow to create, edit, save, and play a custom level. Extend it to link levels into a campaign and verify the authored result in the runtime.
