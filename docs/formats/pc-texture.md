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
`+0x30` and `+0x32`, `u16` mip count at `+0x36`, the D3D format `u32` at
`+0x38`, and a 32-byte NUL-terminated texture name at `+0x40..+0x60`
(`+0x30` within the texture record at `+0x10`). Each level halves the
previous dimensions down to one. The Rust `Texture2d` parser validates the
exact pixel payload length, exposes the descriptor metadata (`width`,
`height`, `mip_count`, `name`), and returns the per-level dimensions and
borrowed storage bytes.

Executable lookup at `0x4acdd0` compares material texture requests against
the NUL-terminated name at `+0x30` within the texture record (descriptor
`+0x40..+0x60`), while `0x4acbd0` / `0x46aad0` strip any `.ext` extension
from the requested texture name prior to lookup (for example,
`Player_ScoobyDoo` in entry 1384).

| Format | Mip storage | Resources |
|---|---|---:|
| `DXT1` | 8 bytes per 4 × 4 block | 9,384 |
| `DXT5` | 16 bytes per 4 × 4 block | 4,293 |
| `0x15`, D3D `A8R8G8B8` | Four bytes per texel in BGRA byte order | 151 |
| `0x17`, D3D `R5G6B5` | Two bytes per texel, little-endian | 5 |

## RGBA8 decoding

`MipLevel::decode_rgba8` and `Texture2d::decode_mip_rgba8` decode each
verified D3D9 format into tightly packed `RGBA8` (`width * height * 4` bytes):

- **`0x15` (`Bgra8`, D3D `A8R8G8B8`):** reads `[B, G, R, A]` per texel and
  writes `[R, G, B, A]`.
- **`0x17` (`Rgb565`, D3D `R5G6B5`):** reads a little-endian `u16` (`r5` in
  bits `11..15`, `g6` in bits `5..10`, `b5` in bits `0..4`), expands channels
  to 8 bits via `(r5 << 3) | (r5 >> 2)`, `(g6 << 2) | (g6 >> 4)`, and
  `(b5 << 3) | (b5 >> 2)`, and sets alpha to `255`.
- **`DXT1` (`BC1`):** 8 bytes per 4 × 4 block (`c0: u16`, `c1: u16`,
  `indices: u32`, little-endian) with 2 bits per texel (`py * 4 + px`).
  Endpoints `c0` and `c1` expand as RGB565. When `c0 > c1`, indices select
  from 4 opaque colors `[c0, c1, (2*c0 + c1)/3, (c0 + 2*c1)/3]`; when
  `c0 <= c1`, indices select from `[c0, c1, (c0 + c1)/2, [0, 0, 0, 0]]`.
- **`DXT5` (`BC3`):** 16 bytes per 4 × 4 block. Bytes `0..8` store `a0`,
  `a1`, and 48 little-endian bits of 3-bit alpha indices (`a0 > a1` yields
  8 interpolated values over 7; `a0 <= a1` yields 6 interpolated values over
  5 plus `0` and `255`). Bytes `8..16` store a BC1 color block that **always**
  uses the 4-color opaque interpolation mode regardless of `c0 <= c1`.
- **Edge clipping:** for DXT mip levels whose dimensions are not multiples
  of 4 (such as `2 × 1` or `1 × 1`), texels outside `(width, height)` are
  discarded.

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
