# PC Level Regions and Area Triggers

This note documents the `EntityLevelRegion` (class `110`) and `EntityAreaTrigger` (class `1`) graph used for streaming and region visibility switching in the reference PC `Packfile.dat` and `Scooby.exe` (`a6bfd3adbe6bf6cac124f5c1d5b858592849d0090afd973abd05ae48075a56d6`). [EntityPlacement layout](pc-entity-placement.md) · [Render queues and draw states](../research/pc-render-states.md)

## Verified Executable Semantics (`Scooby.exe`)

Decompilation via REA 6.9.0 / Ghidra 12.1.4 confirmed the pin tables, ref-counted load/unload state machine, and trigger loop-count logic:

### `EntityLevelRegion` input-pin table (`0x6536e0..0x653738`)

| Pin Hash | Handler VA | Verified Behavior |
|---|---:|---|
| `0x27e8006c` | `0x4dcd9f` | **Load**: clears unload flags (`0x30`) on `[region+0x48]` and transitions FSM `[region+0x30]` to loading (`0x653760`), or sets reload bit `0x1` if unloading (`0x653778`). |
| `0x3734cd03` | `0x4dcdf0` | **Unload**: clears `0x20` and sets `0x10` on `[region+0x48]` when not already unloaded (`0x653754`) or unloading (`0x653778`). |
| `0xbb057743` | `0x4dcd59` | **CriticalLoad**: sets bit `0x2` on `[region+0x48]`, fires output `4` (`0x473bd0`) when not already loaded (`0x653748`), and arms timer `[region+0x40]`. |
| `0x0ee5061c` | `0x4dcea1` | **CreateData**: sets bit `0x4` on `[region+0x48]` and transitions loaded regions with pending data to `0x65376c`. |
| `0xe404d416` | `0x4dd012` | **RefCountLoad**: increments `u16` ref-count at `[region+0x38]` and invokes `0x4dcd9f` (Load). |
| `0x8f8811c0` | `0x4dd024` | **RefCountUnload**: saturating-decrements `u16` ref-count at `[region+0x38]` and invokes `0x4dcdf0` (Unload) when it reaches `0`. |

### `EntityAreaTrigger` output pins & loop-count gating (`0x6219b8`, `0x478480`)

- Class descriptor at `0x6deff0` binds output-pin table `0x6219b4`:
  - Output `0`: `0x527392da` (**Enter**)
  - Output `1`: `0xa3c7b04c` (**Exit**)
- `FUN_00478480` (`ev_f574e50a51936305f96a95d8203e75a30fc0c34eca520010401d1af1f7f234c1`) dispatches `param_3 == 0` (Enter) and `param_3 == 1` (Exit):
  - When `loop_count (+0xa4) != 0` and `loop_count_type (+0xa8)` matches (`1` for Enter, `0` for Exit), decrements remaining count `[this+0xb8]` and disables the trigger via `FUN_00474350` upon reaching `0`.
  - Fires the corresponding output pin via `FUN_00473bd0(this, 0|1)`.
- Reflection table at `0x64d700` maps `m_v4Extent` (case-sensitive FNV-1a `0x842c3e47`) to `EntityVolume` offset `+0x90`, and `0x650db0..0x650dc0` maps `m_eLoopCountType` (`0xc499ac95`) and `m_bActive` (`0x8334208f`).
- **Open verification note**: `AreaTriggerVolume` currently interprets `m_v4Extent` as half-extents (`|local_i| <= extent_i`), which matches the visual doorway/corridor alignment observed in `streamingtest` and `E2_L1`. Direct decompilation of the internal `&DAT_006b9cf8` spatial-manager OBB containment test remains open if any trigger exhibits a 2× scale discrepancy.

## Corpus Audit Summary

Running `cargo run --locked --release --example audit_assets` across all 290 `EntityPlacement` resources in the fingerprinted PC `Packfile.dat` extracted:
- `32` root level region graphs
- `258` `EntityLevelRegion` nodes
- `418` `EntityAreaTrigger` volumes
- `634` trigger-to-region links

## Viewer Integration

- `--trigger-regions`: loads child regions and evaluates `RegionController` dynamically from the camera eye position (switching visible regions as triggers are entered/exited).
- `--regions <A,B,...>`: loads and displays only the specified region names or indices.
- `--show-triggers` (or **T** in an interactive window): renders color-coded `EntityAreaTrigger` OBB wireframes.
