# PC RenderTextureSet

All 13,833 texture resources in the reference packfile use the following
single-texture 2D layout. Each sits inside a [PC hunk resource](pc-hunk.md).

| Child tag | Contents |
|---|---|
| `0x041056` | 96-byte descriptor |
| `0x040002` | Ancillary data |
| `0x040057` | Concatenated pixel mip levels, largest first |

The descriptor's `u32` at `+0x04` is 1. Its texture record starts at `+0x10`.
Relative to the beginning of the descriptor, `u16` width and height sit at
`+0x30` and `+0x32`, `u16` mip count at `+0x36`, and the D3D format
`u32` at `+0x38`. Each level halves the previous dimensions down to one.
The Rust `Texture2d` parser validates the exact pixel payload length and
returns the per-level dimensions and borrowed storage bytes.

| Format | Mip storage | Resources |
|---|---|---:|
| `DXT1` | 8 bytes per 4 × 4 block | 9,384 |
| `DXT5` | 16 bytes per 4 × 4 block | 4,293 |
| `0x15`, D3D `A8R8G8B8` | Four bytes per texel in BGRA byte order | 151 |
| `0x17`, D3D `R5G6B5` | Two bytes per texel, little-endian | 5 |

Round block counts up independently in both dimensions for DXT. For
example, entry 1384 has a resource descriptor at decoded offset `0x28c`
and a 174,720-byte DXT1 data chunk at `0x304`. Its six mips start
at 512 × 512 and end at 16 × 16. That sum exactly matches the stored length.
Pixel format constants and byte ordering follow the D3D9 definition.
[Microsoft D3DFORMAT](https://learn.microsoft.com/en-us/windows/win32/direct3d9/d3dformat)

The executable installs the 2D upload callback at `0x4ac0e0` for type
`0x57`. Its sibling at `0x4ac5d0` is registered for type `0x58` and
iterates six cube faces. The corpus scan found only the 2D form. The exact
meaning of other descriptor fields and the colour space used by individual
materials remain open. [Dispatch evidence](../research/pc-resources.md#resource-classes-and-native-handlers)
