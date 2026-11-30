# PC RenderModelTemplate

This class uses descriptor chunk `0x101050` or `0x102050` in the
reference [PC hunk containers](pc-hunk.md). The offset fields below are
little-endian and relative to the start of the descriptor payload.

## Coordinate convention

Model geometry, node matrices, and inverse-bind matrices follow Direct3D 9's
left-handed coordinate convention: `+Y` is up, `+Z` is forward, and `+X`
follows the left-hand rule (`+Y x +Z = +X`, to the model's right when facing
`+Z`, so viewing the front from `+Z` places `+X` on the left side of the
screen). Renderers must use left-handed view and projection transforms
(`look_at_lh` / `perspective_lh`) rather than right-handed transforms, which
otherwise mirror asymmetric textures such as Scooby-Doo's `"SD"` collar tag.

## Descriptor header summary

| Descriptor offset | Type | Meaning |
|---|---|---|
| `0x04` | u16 | Draw record count |
| `0x06` | u16 | Skeleton node count |
| `0x08` | u16 | Node-to-draw attachment count |
| `0x10` | u16 | Embedded animation clip count |
| `0x16` | u16 | Number of vertex declarations |
| `0x18` | u16 | Vertex/index buffer pair count |
| `0x1a` | u16 | Material count |
| `0x20` | u32 | Offset of the 20-byte per-pair descriptor table |
| `0x24` | u32 | Offset of the 80-byte (`0x50`) draw record array |
| `0x28` | u32 | Offset of the 8-byte attachment array |
| `0x34` | u32 | Offset of the `i16` node parent index array |
| `0x38` | u32 | Offset of the 64-byte row-major local bind-pose matrix array |
| `0x40` | u32 | Scene linking field. A zero value selects spatial scene registration on the normal world path. |
| `0x44` | u32 | Offset of the 28-byte material array |
| `0x48` | u32 | Offset of the 56-byte embedded animation clip array |

## Mesh buffers and declarations

Each 20-byte buffer row starts with `u32` index byte count, `u32` vertex byte
count, and `u32` vertex stride. The two trailing words occupy slots used by
the runtime's buffer handles. Corresponding child chunks in file order
alternate `0x040054` vertex data and `0x020055` little-endian
16-bit index data. A model can have no buffer pairs.

The second child, `0x040052`, carries consecutive vertex declarations.
Each element is eight bytes with two `u16` fields (stream index and byte
offset), then one byte each for storage type, method, usage and usage
index. A stream value of `0xff` terminates each declaration. The Rust
`MeshBuffers` parser checks declaration counts and pairing and exposes
the elements, raw vertex bytes and decoded index values. Draw records
choose declarations independently of the buffer pair order.
[D3DVERTEXELEMENT9](https://learn.microsoft.com/en-us/windows/win32/direct3d9/d3dvertexelement9)

Observed vertex element usages used by `Model::decode_batch_vertices` and
`Model::decode_draw_vertices`:

- `usage=0, storage_type=2`: `FLOAT3` position
- `usage=3, storage_type=2`: `FLOAT3` normal (defaults to `[0.0, 1.0, 0.0]`)
- `usage=5, storage_type=1, usage_index=0`: `FLOAT2` `TEXCOORD0` (defaults to `[0.0, 0.0]`)
- `usage=10, storage_type=4`: `D3DCOLOR` `[B, G, R, A]` converted to normalized `[R, G, B, A]` (defaults to `[1.0; 4]`)
- `usage=1`: `BLENDWEIGHT` (`storage_type=0` `FLOAT1`, `1` `FLOAT2`, `2` `FLOAT3`; remaining weight is `1.0 - sum`; omitted when `max_weights == 1`)
- `usage=2, storage_type=5`: `BLENDINDICES` (`UBYTE4`), palette-local byte indices into the active batch's skin palette

For the model in archive entry 1384 at decoded offset `0x30dc7`, there
are two pairs. Vertex lengths are 7,560 and 78,240 bytes, with respective
strides 36 and 48. Index lengths are 1,728 and 12,876 bytes.
[Native upload and initialization](../research/pc-resources.md#resource-classes-and-native-handlers)

## Draw records and batches

Initialized by `0x4a2330` (named `ReFrighted_InitializeModelDrawData` in the preserved pre-rename Ghidra checkpoint). Each draw
record is 80 bytes (`0x50`) at `draw_off + i * 0x50`:

| Offset | Type | Meaning |
|---|---|---|
| `0x00` | `[f32; 8]` | Bounds |
| `0x20` | u16 | Flags (`flags & 1 != 0` indicates a skinned draw; `flags & 0x0400 != 0` selects dynamically lit `_lit` techniques) |
| `0x22` | u16 | PC cull selector |
| `0x24` | u16 | PC render queue override, or zero to use the model instance's default |
| `0x26` | u16 | Batch count |
| `0x3c` | u32 | Vertex declaration index |
| `0x40` | u32 | Vertex/index buffer pair index |
| `0x44` | u32 | Offset to rigid batches (`flags & 1 == 0`) or 24-byte skin header (`flags & 1 != 0`) |
| `0x48` | u32 | Optional C-string offset for draw name (`0` if unnamed) |
| `0x4c` | u32 | Offset of the draw's `u32` material pointer table |

Each draw batch is 28 bytes:

| Offset | Type | Meaning |
|---|---|---|
| `0x00` | u32 | Material slot index into the draw's material pointer table (`material_ptrs_off + slot * 4`) |
| `0x04` | u32 | D3D9 primitive type (`4` = `D3DPT_TRIANGLELIST`) |
| `0x08` | u32 | Primitive (triangle) count |
| `0x0c` | u32 | `start_index` in the 16-bit index buffer |
| `0x10` | u32 | `min_vertex_index` |
| `0x14` | i32 | `base_vertex_index` |
| `0x18` | u32 | `num_vertices` |

Across all 6,604 models (51,085 draws, 70,606 batches) in the reference PC
packfile, every batch uses `TriangleList` (`4`) and resolves `mat_ptr` at
`material_ptrs_off + material_slot * 4` to an entry at `material_off + idx * 28`.

## Materials and shader parameters

Each material is 28 bytes at `material_off + i * 28` and bound via `0x4c18b0`:

| Offset | Type | Meaning |
|---|---|---|
| `0x00` | u32 | C-string offset of the shader/effect name |
| `0x04` | u32 | Optional C-string offset of the technique name (`0` if omitted) |
| `0x14` | u32 | Parameter count |
| `0x18` | u32 | Offset of the 16-byte parameter array |

Each 16-byte `MaterialParam` stores:

| Offset | Type | Meaning |
|---|---|---|
| `0x00` | u32 | C-string offset of parameter name |
| `0x08` | u32 | Value or descriptor-relative offset (`val_or_off`) |
| `0x0c` | u16 | Parameter kind (`0` = texture C-string offset or `0`, `1` = `f32` offset or `0` for runtime semantics, `2` = `[f32; 4]` offset, other = raw `u32`) |
| `0x0e` | u16 | Shader constant register |

Material helpers `texture_stem`, `diffuse_texture_stem` (matching `0x46aad0` by stripping from
the final `.` onward, preferring `"diffuseTex"` and falling back to the first
texture parameter), `float_param`, `float4_param`, and `diffuse_color` (reading `"diffuseColour"`, defaulting to
`[1.0, 1.0, 1.0, 1.0]`) are exposed on `Material`. [PC shader and parameter bindings](../research/pc-shaders.md)

## Skinning headers and palettes

Handled in `0x4b2af0` and `0x4b2f70`. When `flags & 1 != 0`, `data_off` points
to a 24-byte skin header:

| Offset | Type | Meaning |
|---|---|---|
| `0x00` | u16 | `bone_count` |
| `0x02` | u16 | `max_weights` (1..=4) |
| `0x04` | u32 | `palette_off`: stream of `batch_count` length-prefixed `[len: u8, bone0, ...]` bone-index lists |
| `0x08` | u32 | `bone_to_node_off`: `bone_count` `u16` skeleton node indices |
| `0x10` | u32 | `inverse_bind_off`: `bone_count` 64-byte row-major `[f32; 16]` inverse-bind matrices |
| `0x14` | u32 | `batches_off`: `batch_count` 28-byte draw batches |

In skinned draws, vertex `BLENDINDICES` bytes are **palette-local** indices
(`0..palette.len()`) into `batch_palettes[batch_index]`, resolving to bone
`b = palette[pal_idx]` (`b < bone_count`), skeleton node `bone_to_node[b]`, and
skinning transform `mul_row_major(inverse_bind[b], world[bone_to_node[b]])`.

## Skeleton hierarchy, attachments, and bind pose

- **Parents (`+0x34`)**: `node_count` signed `i16` values (`-1` denotes a root
  node; otherwise `< node_count`, forming a DAG).
- **Local matrices (`+0x38`)**: `node_count` 64-byte row-major `[f32; 16]`
  matrices (translation in elements `12..15`).
- **World bind pose (`0x45c1d0`)**: computed as
  `world[i] = mul_row_major(local[i], world[parent])` for row vectors
  `v * local * world[parent]`. In bind pose, `inverse_bind[b] * world[bone_to_node[b]]`
  equals the identity matrix.
- **Attachments (`+0x28`)**: `attachment_count` 8-byte records
  (`node_index: u16`, `draw_index: u16`, `_pad: u32`) binding rigid draws to
  their skeleton nodes.

## Embedded animation clip directory

The same model descriptor contains a `u16` clip count at `+0x10` and
the offset of the 56-byte clip records at `+0x48`. The first two `u32`
fields per record are the stored clip hash and track count. At `+0x28`
a 16-byte field contains a display name up to its first NUL. Use the hash
for identity. The native string lookup at `0x4a3bf0` uses the
case-sensitive FNV-1a variant, distinct from archive filename lookup.

The model at `0x30dc7` in entry 1384 has 58 clips beginning at
descriptor-relative `0x1e20`. Names in those rows include `quadwalk`
and `quadidle1`. The executable uses the clip table in animation
initialization and resolves track hashes through the model's name table.
The Rust `AnimationClips` parser validates the directory range and
exposes the metadata. Keyframe encoding and interpolation remain future work.
[Native clip selection and track setup](../research/pc-resources.md#resource-classes-and-native-handlers)
