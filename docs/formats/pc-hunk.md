# PC .hnk containers

The layout below was verified across all 624 containers in the reference
packfile. Read numeric fields as little-endian. The independently written
Rust `HunkFile` parser yields borrowed resource names and child payloads in
file order. [Source archive](pc-packfile.md) · [Resource catalogue](../research/pc-resources.md#asset-inventory)

Every chunk has a `u32` payload byte length followed by a `u32` tag. The payload
begins eight bytes from the header. The next header follows immediately,
including after odd-length payloads. The first chunk has tag `0x040070`
and payload length `0x250`. The executable dispatches using the low twelve
bits of a tag in `0x454710`. Keep the full tag when recording or matching
a supported layout.

Each resource begins with a `0x040071` chunk, contains the declared number of
child chunks, and ends with an empty `0x040072` chunk. These offsets refer to
the opening chunk's payload.

| Offset | Size | Meaning |
|---|---:|---|
| `0x00` | 4 | Resource registration metadata |
| `0x04` | 2 | Number of child chunks before the end marker |
| `0x06` | 2 | Byte length of class string including NUL |
| `0x08` | 2 | Byte length of name string including NUL |
| `0x0a` | variable | Class followed immediately by resource name |

The first child commonly carries the class-specific descriptor. Further
children may include graphics buffers, additional object records or a
`0x040002` chunk. Reference observations support treating these children
as individually bounded byte ranges even when their internal layouts are
unknown. The header's allocation metadata, full tag upper-bit meanings and
general fixup rules remain research topics.
