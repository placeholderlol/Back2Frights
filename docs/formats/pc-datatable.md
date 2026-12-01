# PC `TSEDataTable` format

Verified against the fingerprinted PC `Packfile.dat` (`565` `TSEDataTable` resources across `624` `.hnk` containers) and static Ghidra analysis of `Scooby.exe` (`a6bfd3adbe6bf6cac124f5c1d5b858592849d0090afd973abd05ae48075a56d6`). [Resource inventory](../research/pc-resources.md) · [Hunk containers](pc-hunk.md)

## Overview and chunk tags

Each `TSEDataTable` resource in a PC `.hnk` container carries a primary payload chunk followed by an optional `0x040002` relocation chunk:

| Child index | Tag | Payload role |
|---:|---|---|
| `0` | `0x041083` or `0x042083` | 16-byte header, row pointer array, column hash array, packed row structs, and inline NUL-terminated ASCII string pool |
| `1` | `0x040002` (optional) | Pointer relocation table patched into child `0` at load time |

In `Packfile.dat`, `20` tables use `0x041083` and `545` use `0x042083` (`565` total). Both share the low-12-bit chunk type `0x083` and identical binary schemas. The `TSEDataTable` type descriptor sits at `0x650338..0x650368` (`ev_cc23ea315fa494181f2bf5aa2dd95ddac3cd3e8f993553f738fad90dfabd2452`), registered via `FUN_00460770` (`ev_59dfecbcb171fa96b7da45d1934564464f131a6d6670cdecc64b744dc21c14c5`).

## Child 0 header layout

Verified directly via `EntityCutSceneManager` initialization (`FUN_004e6a6c`, `ev_fb2b925738d05bba6c687cecaf3013ec55019310ba55603ba38c7c54e0ca4493`) and row lookup (`FUN_004e5dce`, `ev_6ee9336a060f6a1f3812b561ae4bbcd1dcbd36d9d8d58eb2399cf4602695039e`):

| Offset | Type | Meaning |
|---:|---|---|
| `0x00` | `u32` | `row_count` |
| `0x04` | `u32` ptr | Pointer into child `0` to `row_count` `u32` pointers, each pointing to a packed row struct |
| `0x08` | `u32` | `column_count` |
| `0x0c` | `u32` ptr | Pointer into child `0` to `column_count` `u32` column/schema hashes |

- Each row is a fixed-stride packed C struct whose field layout is defined by the consumer table (e.g., `104` bytes per row for `CutSceneDescriptionTable`, `16` bytes per row for `CutSceneActorDescriptionTable`, `20` bytes per row for `SubtitleDisplayDescriptionTable`).
- String fields inside rows are unrelocated `u32` offsets (`chunk_index = raw >> 30`, `byte_offset = raw & 0x3FFF_FFFF`, or `0` for `NULL`) into child `0`'s NUL-terminated ASCII string pool, with every pointer slot listed in child `1` (`0x040002`).

## Verification

- **Corpus audit (`audit_assets`):** `565 / 565` `TSEDataTable` resources parsed with 0 errors (`20` × `0x041083`, `545` × `0x042083`), totaling `83,617` rows and `4,907` columns.
- **Synthetic tests:** `tests/datatable.rs` verifies `0x041083` and `0x042083` parsing, typed field accessors, C-string pointer decoding, and malformed relocation/class rejection.
