# PC RenderModelTemplate

This class uses descriptor chunk `0x101050` or `0x102050` in the
reference [PC hunk containers](pc-hunk.md). The offset fields below are
little-endian and relative to the start of the descriptor payload.

## Mesh buffers and declarations

| Descriptor offset | Type | Meaning |
|---|---|---|
| `0x16` | u16 | Number of vertex declarations |
| `0x18` | u16 | Vertex/index buffer pair count |
| `0x20` | u32 | Offset of the 20-byte per-pair descriptor table |

Each buffer row starts with `u32` index byte count, `u32` vertex byte count,
and `u32` vertex stride. The two trailing words occupy slots used by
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

For the model in archive entry 1384 at decoded offset `0x30dc7`, there
are two pairs. Vertex lengths are 7,560 and 78,240 bytes, with respective
strides 36 and 48. Index lengths are 1,728 and 12,876 bytes. Confirm
base vertices, index ranges, primitive type, material binding and
coordinate conventions before interpreting an entire pair as drawable geometry.
[Native upload and initialization](../research/pc-resources.md#resource-classes-and-native-handlers)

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
exposes the metadata. Skeleton hierarchy, bind pose, keyframe encoding and
interpolation require further work.
[Native clip selection and track setup](../research/pc-resources.md#resource-classes-and-native-handlers)
