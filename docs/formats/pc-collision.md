# PC `ClankBodyTemplate` collision format

Verified against the fingerprinted PC `Packfile.dat` (`2,553` `ClankBodyTemplate` resources across `624` `.hnk` containers) and static Ghidra analysis of `Scooby.exe` (`a6bfd3adbe6bf6cac124f5c1d5b858592849d0090afd973abd05ae48075a56d6`). [Resource inventory](../research/pc-resources.md) · [Hunk containers](pc-hunk.md) · [Entity placement](pc-entity-placement.md)

## Overview and chunk tags

Every `ClankBodyTemplate` resource inside a PC `.hnk` container has exactly **five** child chunks:

| Child index | Tag | Payload role |
|---:|---|---|
| `0` | `0x043100` or `0x044100` | 16-byte body header followed by `shape_count * 48`-byte shape records |
| `1` | same as child `0` | NUL-terminated ASCII strings (body name and per-shape names) |
| `2` | same as child `0` | `u16` little-endian triangle indices (3 indices per triangle) |
| `3` | same as child `0` | `f32[3]` vertex positions, optional trailing float data, and `u32` pointer tables |
| `4` | `0x040002` | Pointer relocation table applied across chunks `0..3` at load time |

### `0x043100` vs `0x044100`

In `Packfile.dat`, `43` resources use tag `0x043100` and `2,510` use tag `0x044100` (`2,553` total). Both tags share the low 12-bit chunk type `0x100`.

Ghidra analysis of `ReFrighted_DispatchHunkChunk` (`0x454710`, `ev_effe3253eefac51a4dc80753936e63f988b9faecab87c1230944ecf5c3aecaf6`) and the generic chunk reader `FUN_004550f0` (`ev_bd68c23d174faf4a2b01eecf1b7093b16b66a99dd94d670651d5a48d91a1486d`) confirms that the hunk loader masks chunk tags with `& 0xfff` (`0x100`) and applies `0x040002` relocations via `FUN_0046af60`. The `ClankBodyTemplate` resource type descriptor at `0x64fbd4..0x64fc00` (`ev_5c93cb153e25259c65c4e954575b84530aab2438eb8d156b437bd2c76a0abdc1`) registers loader `FUN_0043ad60` (`ev_0b8df6c457c193bf75f164b7c42abfc3d4d081b124951006ce3c38016e6a3534`), which does not branch on `0x043100` vs `0x044100`—both tag families have identical binary schemas.

## Encoded chunk pointers and relocations

Unrelocated `u32` pointers inside chunks `0` and `3` encode `(chunk_index, byte_offset)`:

- `chunk_index = raw >> 30` (2 bits, selecting child chunk `0..=3`)
- `byte_offset = raw & 0x3FFF_FFFF` (30 bits, byte offset within that child chunk)

Child chunk `4` (`0x040002`) starts with a `u32` header whose low 24 bits give `reloc_count` (`header & 0x00FF_FFFF`), followed by `reloc_count` packed `(chunk_index, byte_offset)` entries identifying every pointer slot patched by `FUN_0046af60` at load time.

## Chunk 0: Body header and shape records

### 16-byte header

| Offset | Type | Meaning |
|---:|---|---|
| `0x00` | `u32` ptr | Pointer into chunk `1` to the NUL-terminated body name |
| `0x04` | `u32` ptr | Pointer into chunk `3` to the `shape_count`-element array of pointers to each 48-byte shape record in chunk `0` |
| `0x08` | `u32` ptr | Pointer into chunk `3` to the `shape_count`-element array of pointers to each NUL-terminated shape name in chunk `1` |
| `0x0c` | `u32` | `shape_count` (`chunk0.len() == 16 + shape_count * 48`) |

### 48-byte shape record

Verified via `FUN_0043ad60`, `FUN_0043aed0` (`ev_33d34b9eeea6fefa7f268d25161a44725ab21d28b5bcb14da9cfe2fb7a924ad2`), `FUN_0043c440` (`ev_34c8b398a3c00e69913dc5217dc50f8f4a0e465801a06ec1af3cd27d014de83c`), `FUN_0043bf20` (`ev_cc42a5f87bbbefb01f748f78e5b70224051b99f51110153d65accf478029b12d`), and `FUN_0043bf90` (`ev_450b32022ec000d22eac8cbc9e9c7e94691084dda1864e2aa2d04daabab27ed4`):

| Offset | Type | Meaning |
|---:|---|---|
| `0x00` | `u16` | Runtime active/reference count (initialized to `1` by `FUN_0043ad60`) |
| `0x02` | `u16` | Padding / reserved |
| `0x04` | `u16` | `shape_type` (passed to `FUN_0043bf20` / `FUN_0043bf90`; types `0`/`1` allocate translation-only transforms, even `>= 2` single `4x4` matrix, odd `>= 3` double-buffered `4x4` matrices; type `5` enforces `vertex_count <= 32`) |
| `0x06` | `u16` | `surface_id` (passed to surface table lookup `FUN_0043c370` for surface flags and audio/friction behavior) |
| `0x08` | `f32` | Per-shape scalar property |
| `0x0c` | `f32[3]` | Local-space AABB center `(cx, cy, cz)` |
| `0x18` | `f32[3]` | Local-space AABB half-extents `(hx, hy, hz)` |
| `0x24` | `u32` ptr | Pointer into chunk `3` to `vertex_count` little-endian `f32[3]` positions |
| `0x28` | `u16` | `vertex_count` (verified directly by `*(ushort *)(param_2 + 0x28) < 0x21` in `FUN_0043bf90`) |
| `0x2a` | `u16` | `index_count` (multiple of 3; `index_count / 3` triangles) |
| `0x2c` | `u32` ptr | Pointer into chunk `2` to `index_count` little-endian `u16` vertex indices |

## Coordinate system and world placement

- `ClankBodyTemplate` vertices are stored directly in **left-handed D3D9 space** matching [`RenderModelTemplate`](pc-model.md).
- Static level region bodies (`ReFrighted_InstallWorldCollision` at `0x422289`, `ev_bed039714acc8720c523a0ca830a80c5892cec155aa846aa2891dafed823bac6`, resolving via `FUN_0043afd0` -> `ReFrighted_FindTypedResource`) are already in world space (identity transform).
- Placed prop bodies referenced by `EntityPlacement` (`ClankBodyTemplate` string pairs or `.scenecol` stems, falling back to `primary_model_stem`) use the same RH-to-D3D9 conjugated row-major world transform (`placement_matrix_to_d3d9`) as visual prop models; negative-determinant transforms flip triangle winding to preserve outward normals.

## Verification

- **Corpus audit (`audit_assets` on fingerprinted PC `Packfile.dat`):** `2,553 / 2,553` bodies parsed with 0 errors (`43` × `0x043100`, `2,510` × `0x044100`), `35,273` shapes, `339,646` finite vertices (all validated within their declared shape AABBs), and `538,164` triangles.
- **Synthetic tests:** `tests/collision.rs` validates both `0x043100` and `0x044100` parsing, malformed input rejection, negative-determinant winding preservation, raycast and ground-height queries, sphere push-out, and grounded capsule sweep (step-up, slope climb, and wall slide).
- **Visual verification:** `--collision` and `--collision-only` renders on `puzzle_test`, `lsw_test`, and `E2_L1_LOAD_01` confirmed pixel-accurate alignment between `ClankBodyTemplate` collision meshes and rendered terrain/props.
