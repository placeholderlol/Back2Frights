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
| `0x0c` | u16 | Node hash entry count |
| `0x10` | u16 | Embedded animation clip count |
| `0x16` | u16 | Number of vertex declarations |
| `0x18` | u16 | Vertex/index buffer pair count |
| `0x1a` | u16 | Material count |
| `0x20` | u32 | Offset of the 20-byte per-pair descriptor table |
| `0x24` | u32 | Offset of the 80-byte (`0x50`) draw record array |
| `0x28` | u32 | Offset of the 8-byte attachment array |
| `0x2c` | u32 | Offset of the 8-byte `(node_hash, node_index)` lookup table |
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

## Embedded animation clips, tracks, and keyframes

The same model descriptor contains a `u16` clip count at `+0x10` and
the offset of the 56-byte (`0x38`) clip records at `+0x48`. The native string
lookup at `0x4a3bf0` uses the case-sensitive FNV-1a variant (`0x460070`),
distinct from archive filename lookup, and resolves track `node_hash` values
through the 8-byte `(node_hash: u32, node_index: u32)` table at `+0x2c` (count `+0x0c`,
searched by `0x4a3b10`).

Each 56-byte clip record (relative to descriptor start unless noted) has layout:

| Clip offset | Type | Meaning |
|---|---|---|
| `0x00` | u32 | Case-sensitive FNV-1a clip name hash |
| `0x04` | u32 | Track count |
| `0x08` | f32 | Clip duration in seconds |
| `0x0c` | u32 | Initialized to `1` on disk across all 18,233 audited clips |
| `0x10` | u32 | Extra-channel name count (number of tracks with bit `0x08`) |
| `0x14` | u32 | **Clip-relative** offset to `extra_name_count` consecutive NUL-terminated extra-channel names (valid when `+0x10 > 0`) |
| `0x18` | u16 | Initialized to `1` on disk across all 18,233 audited clips (copied to runtime loop counter) |
| `0x1a` | u16 | `o20` event count |
| `0x1c` | u32 | Descriptor-relative offset to `track_count` 16-byte track headers |
| `0x20` | u32 | Descriptor-relative offset to `event_count` 8-byte `o20` event records |
| `0x24` | u32 | Descriptor-relative base offset of keyframe channel payloads |
| `0x28` | `[u8; 16]` | NUL-terminated display name hint |

### Track headers, key entries, and channel masks

Each 16-byte track header at `tracks_off + i * 16` stores:

| Track offset | Type | Meaning |
|---|---|---|
| `0x00` | u32 | Target skeleton `node_hash` (resolved via `+0x2c`) |
| `0x04` | u32 | Keyframe count (`>= 1` across all 385,008 audited tracks) |
| `0x08` | u32 | `channel_mask` bitfield |
| `0x0c` | u32 | Descriptor-relative offset to `key_count` 8-byte key entries |

Each 8-byte key entry at `keys_off + k * 8` stores `(time_sec: f32, payload_rel: u32)`,
where the keyframe's packed channel payload starts at `data_off + payload_rel`.

Disassembly of `Scooby.exe` (`0x45e410`, `0x45e850`, `0x468d40`, `0x4693a0`)
establishes the exact bit meanings and payload decoding order:

1. Bit `0x04` (**Rotation**, 8 bytes): `[i16; 4]` quaternion in `xyzw` order,
   decoded with Q1.14 scale `1.0 / 16384.0` (`6.103515625e-05` at `0x621990`).
2. Bit `0x02` (**Translation**, 12 bytes): `[f32; 3]` `[x, y, z]`.
3. Bit `0x01` (**Uniform scale**, 4 bytes): `f32` uniform scale factor `s`.
4. Bit `0x08` (**Extra 4-float channel**, 16 bytes): `[f32; 4]` (e.g. `_SPHERE_Vulnerable*`,
   `_SPHERE_Attack*`, or `Camera_Move` parameters).

Across all 18,233 clips and 385,008 tracks in PC `Packfile.dat`, exactly **seven**
`channel_mask` values occur:

| `channel_mask` | Bits | Payload bytes/key | Audited track count |
|---:|---|---:|---:|
| `1` (`0x01`) | `S` | `4` | `1` |
| `3` (`0x03`) | `T + S` | `16` | `2,383` |
| `6` (`0x06`) | `R + T` | `20` | `374,270` |
| `7` (`0x07`) | `R + T + S` | `24` | `1,937` |
| `8` (`0x08`) | `Extra` | `16` | `32` |
| `10` (`0x0a`) | `T + Extra` | `28` | `261` |
| `14` (`0x0e`) | `R + T + Extra` | `36` | `6,124` |

### Interpolation, matrix composition, and `o20` events

- **Time wrapping (`0x45ef20` / `0x45ec30`)**: looping wraps `t` into
  `[0, duration_sec)` via modulo (`t - floor(t / d) * d`); clamping clamps `t`
  to `[0, duration_sec]`. Keyframe bracket lookup (`0x45f150`) selects
  `keys[i] <= t < keys[i + 1]` and evaluates `keys[0]` or `keys[last]` directly
  at or past the endpoints.
- **Shortest-arc NLERP (`0x45e410` + `0x468d40`)**: rotation interpolation checks
  `dot(qa, qb) < 0.0` (negating `qb` when negative), linearly interpolates
  `qa + (qb_signed - qa) * alpha`, and normalizes via `2.0 / dot(q, q)` when
  constructing the left-handed row-major D3D9 rotation matrix.
- **Matrix composition (`0x45e410`)**: for every node targeted by a track in the
  clip, `node_local[node_index]` is replaced with `S * R * T` where omitted
  channels default to identity (`R = I`, `T = [0, 0, 0]`, `S = 1.0`). Nodes
  without a track in the clip retain their bind-pose `node_local_matrices[i]`.
  Hierarchy propagation (`0x4a4a10` -> `0x45c1d0`) computes
  `world[i] = mul_row_major(local[i], world[parent])`.
- **`o20` events**: each 8-byte record at `events_off` stores
  `(time_sec: f32, event_id: u32)`, dispatched by `0x45ed50` / `0x45ee60` when
  playback crosses `time_sec` (11,804 events audited in `Packfile.dat`).

The model at `0x30dc7` in entry 1384 (`CharacterScooby`) has 58 clips beginning at
descriptor-relative `0x1e20` (including `blink`, `block`, `quadwalk`, and `run`).
[Native clip selection and track setup](../research/pc-resources.md#resource-classes-and-native-handlers)

## Unresolved Assumptions & Open Questions

- **Secondary hash table (`+0x0e` / `+0x30`)**: `0x4a3b10` selects between
  `(+0x0c, +0x2c)` and `(+0x0e, +0x30)` via a boolean parameter; the exact
  semantic role of the `+0x0e`/`+0x30` table (beyond node lookup) is not yet
  mapped in Rust.
- **Extra-channel (`0x08`) consumers**: while `0x45e723` interpolates the 4
  extra floats (using `fabs` on the 4th component when `a.w > 0.0`, and skipping
  interpolation when `a.w <= 0.0`) and `+0x10`/`+0x14` supplies names such as
  `_SPHERE_Vulnerable*`, `_SPHERE_Attack*`, and `Camera_Move`, downstream
  gameplay consumers (combat hit/hurt spheres and cutscene FOV overrides) are
  outside the current model/viewer scope.
- **Clip header fields `+0x0c` and `+0x18`**: both are `1` in all 18,233 audited
  clips on disk (`+0x18` initializes the runtime loop counter at `0x45e902` and
  `+0x0c` is incremented as an instance refcount at `0x45e8db`); whether other
  builds or non-PC editions store non-unit values on disk is unknown.
- **Multi-clip blending & `o20` event dispatch**: `0x45f240` implements weighted
  pose blending/layering across multiple active clip instances and `0x45ed50`
  dispatches `o20` event callbacks; the Rust viewer currently evaluates a single
  active clip without cross-fade blending or gameplay event callbacks.
