# PC EntityPlacement

`EntityPlacement` resources inside [PC `.hnk` containers](pc-hunk.md) store placed level entities, reflected entity properties, row-major world transforms, and inter-entity event/action links. The layout below was verified against Ghidra analysis of `Scooby.exe` (`FUN_00470970`, `FUN_00471080`, `0x470c10` / `ReFrighted_InstantiateEntityPlacement`, `FUN_00470770`, `FUN_004707d0`, `FUN_0046fec0`; evidence IDs `ev_3440cb07e0074034233b1f1e0a5607f117199eabeaa249f1f38e3d58a40afc65`, `ev_cf42e8c41c11b35eb57bb92bfdb15da1ab08c8e494c175de6da6398a0e0d3a3f`, `ev_ee2eb2f335ecaf9bbb740ba926289d4e1337d9dbd6633ab7c542c978a1aee54e`, `ev_c944172e3c22ac62d76a2b62ac3b60575d9f16027222f4dc34112c5b3fd78b1f`, `ev_bbd72caa3cd11b378ab655383f92c62641a80ab68291bcc048b94b3b3d1f5a48`, `ev_b93ac63201440962665fa69c6a266b6f22d4ab592bd5248daac158b1614053a9`) and audited across all `290 / 290` `EntityPlacement` resources in the reference PC `Packfile.dat`. [Resource inventory](../research/pc-resources.md)

## Container chunks

The first child chunk carries the placement payload, and an optional second child chunk (`0x040002`) carries the relocation table:

| First-child tag | Alignment / role | Observed count |
|---|---|---:|
| `0x041009` | 4-byte aligned stub (111 bytes in observed specimens) | `2` |
| `0x042009` | 4-byte aligned stub (111 bytes in observed specimens) | `25` |
| `0x101009` | 16-byte aligned placement with 64-byte transform matrices | `6` |
| `0x102009` | 16-byte aligned placement with 64-byte transform matrices | `257` |

All four primary chunk tags share the same 60-byte header and table layout. In the reference `Packfile.dat`, every `EntityPlacement` resource includes a trailing `0x040002` relocation chunk (`290` total).

## 60-byte header

All fields are little-endian `u32` offsets/counts relative to the start of the primary chunk payload:

| Offset | Type | Meaning |
|---|---|---|
| `0x00` | u32 | `entity_count` |
| `0x04` | u32 | `entities_offset` (`entity_count` × 12-byte entity records) |
| `0x08` | u32 | `link_count` |
| `0x0c` | u32 | `links_offset` (`link_count` × 32-byte link records) |
| `0x10` | u32 | `entity_name_offsets_offset` (`entity_count` × `u32` offsets relative to `entity_names_offset`, or `0`) |
| `0x14` | u32 | `entity_names_offset` |
| `0x18` | u32 | `entity_names_size` |
| `0x1c` | u32 | `matrices_offset` (64-byte row-major 4×4 `f32` matrices) |
| `0x20` | u32 | `vec2_offset` (`[f32; 2]` pool) |
| `0x24` | u32 | `vec3_offset` (`[f32; 3]` pool) |
| `0x28` | u32 | `vec4_offset` (`[f32; 4]` pool) |
| `0x2c` | u32 | `reserved_2c` (`0` in all 290 audited placements) |
| `0x30` | u32 | `sub_props_offset` (8-byte `{ prop_list_offset: u32, extra: u32 }` entries for `prop_type == 1`) |
| `0x34` | u32 | `prop_strings_offset` |
| `0x38` | u32 | `prop_strings_size` |

## Entity records and property lists

Each 12-byte entity record at `entities_offset + i * 12` stores:

- `+0x00` (`u32`): `class_index`
- `+0x04` (`u32`): `name_index` (indexes the `u32` array at `entity_name_offsets_offset` into `entity_names_offset` when `entity_name_offsets_offset != 0` and `name_index < entity_count`)
- `+0x08` (`u32`): `prop_list_offset` (`0` if empty)

A non-zero `prop_list_offset` begins with `prop_count: u32` and `props_offset: u32`, pointing to `prop_count` × 20-byte property records:

| Offset | Type | Meaning |
|---|---|---|
| `+0x00` | i32 | `name_offset` (`-2` for transforms; otherwise a positive table/reflection offset outside `prop_strings`) |
| `+0x04` | u32 | `prop_type` |
| `+0x08` | u32 | `raw_value` (inline scalar, pool index, or relative offset) |
| `+0x0c` | i32 | `owner_class_index` |
| `+0x10` | i32 | `member_index` |

## Property types (`0x46fec0`)

| `prop_type` | Encoding |
|---|---|
| `1` | `SubProperties`: `sub_props_offset + raw_value * 8` yields `{ prop_list_offset: u32, extra: u32 }`; recursive up to depth 8 (max observed depth in `Packfile.dat` is 1) |
| `2` | `EntityRef`: signed `i16` in low 16 bits (`>= 0` => entity index, `-2` => self reference, other `< 0` => none) |
| `3` | `Transform`: 64-byte row-major `[f32; 16]` at `matrices_offset + raw_value * 64` |
| `4` | `Bool`: `raw_value != 0` |
| `5` | `U32`: `raw_value` |
| `6` | `I32`: `raw_value as i32` |
| `7` | `F32`: `f32::from_bits(raw_value)` |
| `8` | `Vec2`: `[f32; 2]` at `vec2_offset + (raw_value as i32)` when `>= 0` and `vec2_offset != 0`, else `None` |
| `9` | `Vec3`: `[f32; 3]` at `vec3_offset + (raw_value as i32)` when `>= 0` and `vec3_offset != 0`, else `None` |
| `10` | `Vec4`: `[f32; 4]` at `vec4_offset + (raw_value as i32)` when `>= 0` and `vec4_offset != 0`, else `None` |
| `11` | `String`: UTF-8 C-string at `prop_strings_offset + (raw_value as i32)` when `>= 0`, else `None` |
| `12`, `13`, `14` | `HashOrU32`: `raw_value` |
| `15`, `16` | `Enum`: `raw_value` |
| `17` | `StringPair`: two signed `i16` offsets (`lo = raw_value as u16 as i16`, `hi = (raw_value >> 16) as u16 as i16`) relative to `prop_strings_offset` (`< 0` => `None`) |

Model references appear as `StringPair` properties where one side equals `"Model"` (case-insensitive) and the other ends with `.scene` (case-insensitive, optionally prefixed by `models|`). `EntityDestructible` entities list `*Parts.scene` before the intact `*.scene`, so `EntityRecord::primary_model_stem` prefers the first stem not ending in `Parts`.

## Coordinate convention

`EntityPlacement` transform matrices (`prop_type == 3`) are stored in right-handed world space (`-X` relative to [`RenderModelTemplate`](pc-model.md) and `ClankBodyTemplate` D3D9 left-handed coordinates, while `+Y` and `+Z` share the same sign):

- In `E2_L1_LOAD_01`, `StartingLocations` sits at `(-144.41, 0.30, 109.90)` and `RoadWorkSign1` sits at `(-118.75, 0.04, 83.46)` in `EntityPlacement`, while the corresponding street draws (`+118.7..+144.3`) and `ClankBodyTemplate` terrain vertices (`+133.58`) sit at `+X` (`+105..+155`). The same X-sign reflection holds across `E1_L1_LOAD_09` (`EP +180.8..+324.6` vs terrain `-317.5`) and `E1_L1_LOAD_07` (`EP +25.2..+150.2` vs terrain `-152.6`).
- In `Scooby.exe`, `FUN_0040f3a6` and `FUN_005450f2` negate the `X` translation read from the `EntityPlacement` transform pool `DAT_006b9cd0` (`local_30 = -*(float *)(iVar2 + 0x30)`).

Converting a row-major `EntityPlacement` matrix `M` into D3D9 left-handed `RenderModelTemplate` space uses X-axis conjugation `M_lh = S * M * S` where `S = diag(-1, 1, 1, 1)` (`placement_matrix_to_d3d9` / `EntityRecord::d3d9_world_transform`), negating translation X (`-m[12]`) and flipping rotation handedness while preserving `det(M_lh) == det(M)`.

## 32-byte entity links (`0x470c10`)

Each 32-byte link record (`8 × u32`) at `links_offset + i * 32` connects an output event on `source_entity` to an input action on `target_entity`:

- `word[0]`: `source_entity` index (`< entity_count`)
- `word[2]`: `source_pin` (output event hash resolved by `FUN_0046f800`)
- `word[4]`: `target_entity` index (`< entity_count`)
- `word[6]`: `target_pin` (input action hash resolved by `FUN_0046be00`)
- `word[1]`, `word[3]`, `word[5]`, `word[7]`: runtime slot/padding (`0` or `0x09090909` in `word[1]`/`word[5]`) and pin/class metadata in `word[3]`/`word[7]`.

## Whole-archive audit (`Packfile.dat`)

Running `cargo run --example audit_assets` against the reference PC `Packfile.dat` parses all `290 / 290` `EntityPlacement` resources cleanly:

- `290` `EntityPlacement` resources (`2` `0x041009`, `25` `0x042009`, `6` `0x101009`, `257` `0x102009`)
- `22,805` placed entities (`22,702` with world transforms)
- `6,993` `.scene` model references
- `9,900` entity links

The Rust `EntityPlacement` parser and synthetic fixture coverage live in `src/assets/placement.rs` and `tests/placement.rs`.
