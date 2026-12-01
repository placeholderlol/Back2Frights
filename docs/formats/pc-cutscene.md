# PC In-Engine Cutscene System (`EntityCutSceneManager`)

Verified against the fingerprinted PC `Packfile.dat` and static Ghidra analysis of `Scooby.exe` (`a6bfd3adbe6bf6cac124f5c1d5b858592849d0090afd973abd05ae48075a56d6`). [TSEDataTable](pc-datatable.md) · [RenderModelTemplate](pc-model.md) · [Squeak Audio](pc-audio.md)

## Overview

All story and episode intro cutscenes in PC *Scooby-Doo! First Frights* (such as `E1Wow_GangIntro` in `E1_L1_LOAD_01` and `E2L1_GangIntro` in `E2_L1_LOAD_01`) are rendered in real time by `EntityCutSceneManager` (`0x6253d8`) and `EntityCutSceneActor` (`0x628b34`) using three `TSEDataTable` resources embedded in level hunks:
- `CutSceneDescriptionTable` (`0x62551c`) — `82` rows, `104` bytes (`0x68`) per row
- `CutSceneActorDescriptionTable` (`0x6254fc`) — `16` bytes per row
- `SubtitleDisplayDescriptionTable` — `20` bytes per row (resolved in `FUN_004e51fe`, `ev_cf89065469cc6495c54c4118e70fbe0fc03cc53755db1546157ee3ce1c72e386`)

## `CutSceneDescriptionTable` row layout (`0x68` bytes)

Verified directly via `FUN_004e6a6c` (`ev_fb2b925738d05bba6c687cecaf3013ec55019310ba55603ba38c7c54e0ca4493`), `FUN_004e5e42` (`ev_67b2268338b6cf684f144ca78a85e61cf97fa7482d22c4817c9e53a98f886d3e`), and `FUN_004e6e89` (`ev_b470c71b679f719a24a65f88552a757e7086a5d65ba8ee1bda53c3750310cea0`):

| Offset | Type | Meaning |
|---:|---|---|
| `0x00` | `char *` | Cutscene name (hashed with case-sensitive FNV-1a `0x460070` in `FUN_004e5dce`) |
| `0x0a` / `0x0b` | `u8` / `u8` | Fade-in / fade-out mode (`0` or `1`) |
| `0x0c` / `0x10` | `f32` / `f32` | Pre-fade-out and fade-in durations (seconds) |
| `0x14` / `0x18` | `f32` / `f32` | Fade-out and post-fade-in durations (seconds) |
| `0x1c` | `u32` | Synced cutscene `SqueakStream`/`SqueakSample` audio hash (played via `FUN_00483f40` in `FUN_004e6e89`) |
| `0x20` / `0x24` | `char *` / `char *` | Start and end script/music hooks (e.g., `"e2l1/music_stop"`, `"e2l1/music_select"`) |
| `0x28` | `char *` | Camera `RenderModelTemplate` name (e.g., `"E1L1GangIntroCamera"`, `"E2GangIntroCamera"`) |
| `0x2c..0x68` | `char *[15]` | Up to `15` actor `RenderModelTemplate` names (returned by `FUN_004e5e42(row, 0..15)`) |

## Shot sequencing and camera evaluation

Verified via `FUN_004e56f6` (`ev_aed81bea4da292cdffaedba1a73d2d862ff41d5bf1c920ba12efc16a3323262e`), `FUN_004e6121` (`ev_d59f520a110003a985c2f95be135d27158e523e645f892df85aa2eacd2ff93b9`), `FUN_004e6465` (`ev_742e8260c4ca536c8ab8f70d0b4b3f350782c2e77a4a36dbfcff57073b5dbe57`), and `FUN_004e7289` (`ev_da1227442f2b1c6f2d0adb26d9c9c95fb0e78481551f861d0d292ac732eb64e6`):
- Shots advance sequentially as `"shot%02d"` (`"shot01"`, `"shot02"`, ..., up to `34` shots).
- Each shot's duration is `camera_clip.duration_sec + 1.0 / 30.0` (`0.033333335`s).
- On shot `i`, each actor whose `RenderModelTemplate` contains a clip named `"shot%02d"` is shown and plays that clip in sync; actors without a clip for shot `i` are hidden.
- The 0-vertex `*Camera` model is evaluated via the standard skeleton evaluator (`FUN_004a4a10` -> `evaluate_skeleton_pose`); its evaluated D3D9 bone world matrix supplies `eye` (row 3), `up` (row 1), and `forward` (row 2).
- Authored per-keyframe vertical FOV (degrees) is stored in the camera track's `extra_channel[3]` (`channel_mask & 0x08`, `FUN_004e6465`), interpolated per frame (e.g. `70.0°` -> `35.0°` in `E2L1_GangIntro`, `55.0°` in `ClubhouseIntro`, `65.0°` / `25.0°` / `17.22°..25.0°` / `15.0°` in `E1EstabMystery`), falling back to `45.0°` when absent.
- Fullscreen black fade-in/fade-out (`CutsceneFrameState::fade_alpha`) modulates both clear color and fragment output in `back2frights-viewer`, and live gameplay `EntityPlacement` characters (`Boss*`, `Enemy*`, `Character*`, `NPC*`, `Player*`) are hidden while a cutscene is active so static stage props remain without T-posing gameplay actors photobombing.

## Verification

- **Synthetic tests:** `tests/cutscene.rs` validates `CutSceneDescriptionTable` parsing, `"shot%02d"` ordering, shot duration padding, fade-in/fade-out alpha curves, and `extra_channel[3]` camera FOV interpolation/fallback.
- **Visual verification:** Rendered multiple shots of `E1Wow_GangIntro`, `E2L1_GangIntro` (including `t=0.0s` solid-black fade-in, `t=0.5s` half fade-in, and authored `70°`/`35°` FOV), `ClubhouseIntro` (31 shots, 89.27s, authored `55°` FOV with natural PC lighting), and `E1EstabMystery` (13 shots, 38.73s, authored `25°`/`45°` FOV with gameplay `BossPhantom`/`EnemyBlackSkeleton` placements hidden) in `back2frights-viewer`.
