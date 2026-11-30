# Handover: world-systems workstreams (paused by quota, 2026-11-30)

Housekeeping only: no merges, fixes or new features were made. All work is committed on branches. Nothing is merged except `main` = `d56d755` (shader branch, fast-forwarded).

## Baseline
- `main` = `d56d755` (PC `.fxo` shader techniques; 58/58 tests passed when merged).
- `feat/world-systems` = `1ac25c8`: shared viewer-independent interfaces (stubs) in `src/assets/{regions,lighting,animation,collision}.rs`, plus new `SceneBatch::region_index` and `SceneData::{region_graph,region_names,scene_lighting,collision_world}` fields. fmt/clippy/tests passed.
- All four worker branches fork from `1ac25c8`.

## Branch status

| Branch | Commit | State | Last recorded checks |
|---|---|---|---|
| `feat/skeletal-animation` | `a408658` | **Complete, self-reported verified** (core, all 7 channel masks, audit, tests, viewer `--clip/--list-clips/--time`, docs) | Re-run here: fmt OK, `cargo test --workspace` all pass. Worker reported audit: 0 errors, 18,233 clips, 385,008 tracks. Audit not re-run here. |
| `feat/region-triggers` | `7de33f6` | **WIP, unverified.** Core regions, `tests/regions.rs`, viewer `regions.rs` written. No docs, no renders, no pin-semantics confirmation in `Scooby.exe`. | `cargo test --workspace` passes; `cargo fmt --check` FAILS (formatting only). Clippy not run. |
| `feat/clank-collision` | `2ea2445` | **WIP, does not build.** Core collision, `tests/collision.rs`, viewer `collision.rs` partly wired; also touches `src/assets/placement.rs`. | Viewer fails to compile: `E0063` missing `collision_mode` in `WindowOptions`; `E0425` `render_offscreen_with_stats_at_time` not in scope (main.rs). fmt FAILS. Core tests not confirmed separately. |
| `feat/lighting-fog` | `3360df0` | **WIP, core only.** `src/assets/lighting.rs` (+946 lines) and `tests/lighting.rs`. No viewer, shader, GPU uniforms, docs, or renders. Worker killed mid-test-run. | Not run. |

Worktrees (at `~/.gemini/antigravity/worktrees/272b3207-.../subagent-*`) are kept for animation, regions and collision. The lighting worktree was removed when its worker was stopped; its work is on the branch.

## Outstanding tasks
1. **Animation**: merge-ready; re-run audit and clippy before merging.
2. **Regions**: run `cargo fmt`, clippy; confirm pin hashes (`0x527392da`, `0xa3c7b04c`, `0x27e8006c`, `0x3734cd03`, `0xbb057743`, `0x0ee5061c`) and `m_v4Extent` half/full semantics in `Scooby.exe`; finish viewer flags `--trigger-regions`, `--regions`, `--show-triggers`; docs; renders on `streamingtest` (entries 129/296/1175) and `e2_l1` (552).
3. **Collision**: fix the two viewer compile errors; confirm `0x043100` vs `0x044100` difference; corpus audit (2,553 bodies / 35,273 shapes); docs `docs/formats/pc-collision.md`; `--collision`, `--collision-only`, `--walk`; renders on `puzzle_test` (1385), `lsw_test` (22).
4. **Lighting/fog**: viewer uniforms and `shader.wgsl` (SH, 3 dynamic lights, fog), `--no-fog`, `--studio-light`, GPU tests, docs update in `docs/research/pc-shaders.md`, locate `EntityStaticLevelDescriptor` (class 166) defaults. Verify SH axis order vs `diffuse.fxo`.
5. Integration into `feat/world-systems`: expect conflicts in `scene.rs`, `renderer.rs`, `main.rs`, `lib.rs`, `src/assets.rs`, `examples/audit_assets.rs`. Merge order suggestion: animation, regions, collision, lighting.
6. Update `PROGRESS.md` (animation branch already edits it) and `docs/viewer.md`.

## Known issues
- Collision branch does not compile (see above).
- Regions and collision branches fail `cargo fmt --check`.
- Quota resets about 3h45m after 19:30 UTC.
- Developer levels for integration testing: `streamingtest`, `lsw_test`, `puzzle_test`, `cutting_room`, `clubhouse`, `war_room`.
- Verification renders from workers remain in `/tmp/b2f-*.png` (not in git); kept as evidence.
- Seven stale `/tmp` worktree registrations were pruned; their branches (`feat/viewer-*`, `feat/material-render-states`, etc.) still exist untouched.
