# Back2Frights

> **An independent, open-source Rust + `wgpu` (Vulkan) compatibility engine for the PC release of *Scooby-Doo! First Frights*.**

![Rust](https://img.shields.io/badge/Rust-native-orange?logo=rust)
![wgpu](https://img.shields.io/badge/Renderer-wgpu%20%2F%20Vulkan-blue)
![Packfile](https://img.shields.io/badge/Packfile%20Audit-1%2C603%20%2F%201%2C603-brightgreen)
![Tests](https://img.shields.io/badge/Workspace%20Tests-89%20passing-brightgreen)
![License](https://img.shields.io/badge/License-GPL--3.0--or--later-lightgrey)

<p align="center">
  <img src="docs/screenshots/e2-l1-flythrough.gif" alt="E2_L1 Carnival Street live flythrough rendered natively in Back2Frights" width="100%" />
  <br />
  <em><code>E2_L1_LOAD_01</code> Carnival Street flythrough rendered natively on GNU/Linux via <code>back2frights-viewer</code> (<code>wgpu</code> + Vulkan on AMD Radeon RX 6650 XT) with original PC shaders, L2 SH + dynamic lights, view-Z fog, skybox, and <code>_Skewing</code> animated props.</em>
</p>

Back2Frights is a clean-room reimplementation aimed at running *Scooby-Doo! First Frights* natively on GNU/Linux and Windows—preserving the original presentation in **classic mode** while paving the way for **enhanced PBR/ray-traced graphics**, **Rhai scripting & mods**, and an **integrated 3D level and campaign editor**. Players supply their own copy of the original PC game; no proprietary game files, artwork, or original code are distributed in this repository.

---

## How Far In Are We?

Back2Frights has completed its **core classic 3D renderer, shader pipeline, and world systems**—including multi-region level assembly, decoded PC `.fxo` techniques, original L2 spherical harmonics + 3-dynamic-light lighting, view-Z distance fog, camera-following skyboxes, `_Skewing` animated props, skeletal animation playback, trigger-driven region visibility, 6-plane frustum culling, and `ClankBodyTemplate` collision & grounded walk physics—and is now moving into **Phase 4: Audio, Scripts & Gameplay**.

### Engine Milestone Progress

| Phase | Status | Progress | Highlights |
| :--- | :---: | :---: | :--- |
| **1. Archive & Asset Pipeline** | ✅ Done | `██████████` 100% | `Packfile.dat` reader, FNV-1a lookup, `.files` chains, `.hnk` containers, RGBA8 texture decoding, `RenderModelTemplate`, `EntityPlacement`, `EntityTemplate` |
| **2. Classic 3D Renderer & Shaders** | ✅ Done | `█████████░` 95% | Native `wgpu` Vulkan viewer, PC draw queues/blend/cull states, all 13 `.fxo` effects decoded, L2 SH + 3 dynamic lights, view-Z fog, skyboxes, `_Skewing` animated props, 6-plane frustum culling *(side-by-side frame parity & Windows build pending)* |
| **3. World Systems** | ✅ Done | `██████████` 100% | Skeletal animation (`18,233` clips), region visibility triggers (`32` levels / `418` triggers), level lighting/fog, and `ClankBodyTemplate` collision (`2,553` bodies / `35,273` shapes / grounded walk physics) |
| **4. Audio, Scripts & Gameplay** | 🚧 Active | `███░░░░░░░` 25% | `TSEDataTable` (`565` tables), `SqueakSample`/`SqueakStream` (`32,054` audio assets), and real-time in-engine cutscenes (`E1Wow_GangIntro`, `E2L1_GangIntro`) working; `LiteScript`, `NavNetwork`, UI/fonts, player controls, and saves next |
| **5. Enhanced Graphics (PBR / RT)** | 📋 Planned | `░░░░░░░░░░` 0% | Out of scope until classic renderer parity is established |
| **6. Modding & 3D Level Editor** | 📋 Planned | `░░░░░░░░░░` 0% | Rhai scripting API, mod loading workflow, and integrated 3D level & campaign editor |

### Architecture & Status Map

```mermaid
flowchart LR
    classDef done fill:#1b4332,stroke:#40916c,color:#ffffff
    classDef wip fill:#7f4f24,stroke:#ddb892,color:#ffffff
    classDef planned fill:#2b2d42,stroke:#8d99ae,color:#e0e1dd

    PF["Packfile.dat<br/>1,603 entries"]:::done --> MAN[".files Manifests<br/>628 chains"]:::done
    PF --> HNK[".hnk Containers<br/>624 archives"]:::done
    PF --> FXO[".fxo Shaders<br/>13 techniques"]:::done

    HNK --> TEX["Textures<br/>13,833 decoded"]:::done
    HNK --> MDL["Models & Animation<br/>6,604 models · 18,233 clips"]:::done
    HNK --> ENT["Placements, Regions &<br/>Lighting / Fog / Sky"]:::done

    TEX & MDL & ENT & FXO --> VIEW["Classic wgpu Vulkan Renderer<br/>SH Lights · Fog · Sky · Skew · Culling"]:::done

    HNK --> COL["Clank Collision<br/>2,553 bodies · 538k tris"]:::done

    VIEW & COL --> PLAY["Playable Classic Runtime<br/>Audio · Scripts · Input · Saves"]:::planned
    PLAY --> ENH["Enhanced PBR / RT<br/>Rhai Mods · 3D Editor"]:::planned
```

<details>
<summary><strong>Verified Corpus Audit Numbers (100% of fingerprinted PC <code>Packfile.dat</code>)</strong></summary>

| Asset Class | Audited Count | Status |
| :--- | ---: | :--- |
| Packfile directory entries | `1,603 / 1,603` (0 unknown) | Byte-verified via SHA-256 stream check |
| `.files` manifests / `.hnk` hunks / `.fxo` shaders | `628` / `624` / `351` (13 unique) | Parsed & verified |
| `RenderTextureSet` textures | `13,833` (`9,384` DXT1, `4,293` DXT5, `151` BGRA8, `5` RGB565) | Pure-Rust RGBA8 decode |
| `RenderModelTemplate` models | `6,604` (`70,606` batches, `17,153` materials, `18,233` anim clips) | Full draw/material/skin/skeleton parse |
| `EntityPlacement` resources | `290 / 290` (`22,805` entities, `22,702` transforms, `6,993` `.scene` refs) | RH-to-D3D9 world transform verified |
| `ClankBodyTemplate` collision | `2,553 / 2,553` (`35,273` shapes, `339,646` verts, `538,164` tris) | Full `0x043100`/`0x044100` parse + AABB check |
| `TSEDataTable` data tables | `565 / 565` (`83,617` rows, `4,907` columns) | Cutscene, actor & subtitle tables parsed |
| `SqueakSample` / `SqueakStream` audio | `32,054 / 32,054` (`12,564` PCM samples, `19,490` streams) | `WAVEFORMATEXTENSIBLE`, `SPEX`/`VORB`/`RAWI` |

</details>

---

## Screenshots

All renders below were captured natively on GNU/Linux using `back2frights-viewer` (`wgpu` + Vulkan on AMD Radeon RX 6650 XT / RADV) from a user-supplied PC `Packfile.dat`.

### 3D Levels & Shader Techniques

<table>
  <tr>
    <td width="50%">
      <img src="docs/screenshots/e2-l1-canal.png" alt="E2_L1 Sewer Canal with waterwii and diffuse_uvanim" />
      <br />
      <strong><code>E2_L1_LOAD_02</code> Sewer Canal</strong> — <code>waterwii</code> reflective canal water &amp; puddles + <code>diffuse_uvanim</code> animated waterfall.
    </td>
    <td width="50%">
      <img src="docs/screenshots/e1-l1-school.png" alt="E1_L1 High School Corridor" />
      <br />
      <strong><code>E1_L1_LOAD_09</code> High School</strong> — 84 placed entity instances, arched hallways, lockers, and translucent window shafts.
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/screenshots/e2-l1-all-regions.png" alt="E2_L1 Full Multi-Region Overview" />
      <br />
      <strong><code>E2_L1 --all-regions</code></strong> — Full multi-region level assembly: 15 hunks, 9 region models, 197 placed instances, and 640 textures.
    </td>
    <td width="50%">
      <img src="docs/screenshots/e2-l1-street-normals.png" alt="E2_L1 Street Normals Diagnostic View" />
      <br />
      <strong>Built-in Diagnostics (<code>--view normals</code>)</strong> — Real-time debug views (<code>normals</code>, <code>batches</code>, <code>uv</code>, <code>depth</code>, <code>blend</code>) plus center-ray batch inspection.
    </td>
  </tr>
</table>

### Character Models

<table>
  <tr>
    <td width="33%" align="center">
      <img src="docs/screenshots/scooby-3q.png" alt="CharacterScooby three-quarter view" />
      <br />
      <em><code>CharacterScooby</code> — 3/4 view</em>
    </td>
    <td width="33%" align="center">
      <img src="docs/screenshots/scooby-front.png" alt="CharacterScooby front view" />
      <br />
      <em><code>CharacterScooby</code> — front view</em>
    </td>
    <td width="33%" align="center">
      <img src="docs/screenshots/scooby-nunchucks.png" alt="CharacterScoobyNunchucks three-quarter view" />
      <br />
      <em><code>CharacterScoobyNunchucks</code></em>
    </td>
  </tr>
</table>

---

## Quick Start

Point the tools at your local PC `Packfile.dat` (kept read-only outside this repository):

```sh
# 1. Inspect the PC packfile directory as JSON
cargo run --locked --bin packfile -- list /path/to/pc/Packfile.dat --json

# 2. Fly through the E2_L1 Carnival Street in an interactive Vulkan window
cargo run --locked --release -p back2frights-viewer -- \
  --packfile /path/to/pc/Packfile.dat \
  --manifest E2_L1_LOAD_01 --extra-manifest E2_L1 --level --camera fly

# 3. Load an entire multi-region level at once
cargo run --locked --release -p back2frights-viewer -- \
  --packfile /path/to/pc/Packfile.dat \
  --manifest E2_L1 --level --all-regions

# 4. Inspect a single character model
cargo run --locked --release -p back2frights-viewer -- \
  --packfile /path/to/pc/Packfile.dat \
  --hunk ScoobyClassic --model CharacterScooby

# 5. Run the synthetic test suite (no original game files required)
cargo test --workspace --locked
```

> **Interactive controls:** `Tab` toggles Orbit / Free-Fly, `WASD` + mouse moves in Free-Fly, `V` cycles diagnostic views, `I` inspects the batch under the crosshair, `F3` toggles live stats, and `P` prints reproducible camera flags. See [docs/viewer.md](docs/viewer.md) for the full reference.

---

## Goals & Principles

- **Native Rust + Vulkan:** Run the PC release natively on GNU/Linux and Windows via `wgpu` with smooth, measurable frame pacing.
- **Classic & Enhanced Modes:** Reproduce the original presentation faithfully in classic mode, and offer an optional enhanced mode with physically based rendering and hardware ray tracing.
- **Modding & Creation:** First-class Rhai scripting and an integrated 3D level & campaign editor powered by the same runtime.
- **Clean-Room & Open Source:** Independently authored code tested with synthetic fixtures; original game assets stay strictly on the player's machine.

## Documentation

| Document | Purpose |
| :--- | :--- |
| [PROGRESS.md](PROGRESS.md) | Detailed milestone log, verification commands, and open questions |
| [ROADMAP.md](ROADMAP.md) | Long-term milestone order from first scene to 3D campaign editor |
| [ARCHITECTURE.md](ARCHITECTURE.md) | Engine boundaries, rendering direction, and modding design |
| [docs/viewer.md](docs/viewer.md) | Native 3D model & level viewer CLI flags, diagnostics, and controls |
| [docs/packfile-cli.md](docs/packfile-cli.md) | Packfile CLI & Rust library guide |
| [docs/formats/](docs/formats/README.md) | Binary format specifications (`.dat`, `.files`, `.hnk`, textures, models, placements) |
| [docs/research/](docs/research/README.md) | PC inventory, resource dispatch, and `.fxo` shader disassembly notes |
| [AGENTS.md](AGENTS.md) | Shared contributor & agent workflow rules |

## License

Back2Frights's independently authored work is licensed under the GNU General Public License, version 3 or any later version (`GPL-3.0-or-later`). See [LICENSE](LICENSE) for the full version 3 text.
