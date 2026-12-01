# PC scene render queues and draw states

This note covers static region geometry and placed rigid models in the reference
PC [source archive](README.md). The analyzed `Scooby.exe` has SHA-256
`a6bfd3adbe6bf6cac124f5c1d5b858592849d0090afd973abd05ae48075a56d6`.
The executable observations come from REA 6.9.0 with Ghidra and GNU objdump
instruction checks. Addresses are PE virtual addresses. The archive measurements
come from reading the bounded contents of the matching
[PC packfile](../formats/pc-packfile.md). The local REA bundles are
`render-states-evidence.json` and `scene-registration-evidence.json` under
`~/.local/share/back2frights/rendering-sprint/evidence/`.
[Local analysis setup](tools.md)

## Serialized inputs

| Structure | Offset | Type | Observed use |
|---|---|---|---|
| Model descriptor | `0x40` | u32 | Optional region partition data. Presence selects one of two scene registration and queue submission paths. |
| Model draw | `0x20` | u16 | Low flags word. Mask `0x0001` selects the skinned path. |
| Model draw | `0x22` | u16 | Cull selector. Values 0, 1 and 2 request no culling, clockwise culling and counterclockwise culling, respectively. |
| Model draw | `0x24` | u16 | Queue selector. Zero inherits the constructor default in the observed by-name model path. |

The [draw record](../formats/pc-model.md#draw-records-and-batches) is 0x50 bytes.
The native per-draw function at `0x4b25b0` takes the cull selector from the
serialized draw and reapplies it after the scene dispatcher has set culling
for the queue. The cull lookup at `0x622e30`, used by `0x4b1840`, contains
D3D9 values 1, 2, 3 and 3 in that order for selectors 0–3. The archive audit
found only selectors 0–2. Evidence
`ev_df8d724cf62ec55ab7431eb287e4b2a5a7947919c848ee68c220eff9f19dd438`,
`ev_0ef7387bdbe72201316815f8be01a3f75a050196d9035c473ea787f18faf71c0`.
[D3D9 cull modes](https://learn.microsoft.com/en-us/windows/win32/direct3d9/d3dcull)

## Model registration and queue selection

The by-name path `0x4a2e00` → `0x4a2e80` looks up a model and gives its
constructor `0x4a2ee0` a default queue of 3. At `0x4a32c0`–`0x4a3304` the
constructor uses a nonzero serialized draw queue when the caller's default
is nonzero. The setter at `0x4a5a10` stores the low byte in the runtime
draw at `+0x10`. This lookup is used by base regions (`0x4dc5eb`),
their Skewing models (`0x53ded4`), and a placed-model creation path
(`0x4d50df`) that also reads the entity transform through `0x473d60`.
Evidence `ev_ed954f38ad6c232c562cc612618d0a5c0d87a5c7690305a09d71b712d44b1a3f`,
`ev_3f2cebb2397b8a052232d21d1132e0e08d1205e9f675bef580ea729dc9cbceeb`,
`ev_ac6b57044e43da334690f57270f4935f3ea00eea3efce739a669026b70d816c5`,
`ev_7831357d4be4c5e8ebf29acee277d9920d0c3c6ee0e866e1c3106de789993752`.

Scene registration (`0x4a6b20`) reads model descriptor `+0x40` through
`0x4a5350`. Models with a nonzero value enter the partitioned model list
via `0x4a6c60` and submit the runtime queue unchanged through `0x4a82f0`.
Models with a zero value enter the scene spatial tree and submit through
`0x4a9950` → `0x4a9e10`, which changes queue 3 to 12. Frame preparation
(`0x4a81c0`, called at `0x426057`) reaches both registration paths'
submission routines. Both feed the same ordered dispatcher (`0x4aa4a0`,
called at `0x42610e`). Evidence
`ev_af20ce2a72ddda94e032695bbe17967837c72d0707ca85b3125278bff4bf7539`,
`ev_b30b6e8e0d33c9e9c592e486d316d2be0030a69743c45f15fa712a25df789a61`,
`ev_7d1713f9800d3cc7e1dc8a650f7500eefd09fb190a3812103f03c5592b307222`,
`ev_2f108d847bce2e8e016732f50dbb4d05e7da6b72d01d23bccd139496d068e1b8`,
`ev_14bd8f14dd72d304b257a1ac486986d25adb9f2c52e08de983fbecfc01eff508`.

Region setup (`0x4dc5b9`) uses the name at runtime region `+0x54` for the
base model. If region `+0x5c` is nonzero and collision handle `+0x68` is
empty, this function also requests collision and tries the name with
`_Skewing` appended. The Skewing constructor sets up the model pose and
registers it on successful allocation and lookup. It looks up the
`x_skew%u` and `x_skewt%u` node patterns. Region update `0x4dc8a0` can
call `0x53dfb8` to update those node transforms. Region field `+0x5c` maps
to a boolean in the `EntityLevelRegion` reflection table. Its class
descriptor at `0x6e0088` points to the 16-byte member rows at `0x653610`.
Row 7 at `0x653680` has type 4, destination offset `0x5c`, and name hash
`0x3bac243a`. Row 5 has type 11, destination offset `0x54`, and name hash
`0x03b80c5d`. Both hashes match names in the archive `EntityTemplate`
resource `template` at entry 1485. Its class table identifies
`EntityLevelRegion` as class 110, whose property names include
`m_bCreatePhysics` (serialized member 2) and `m_szFilename` (serialized
member 0). The template default for member 2 is true at descriptor
`0x10060`. The `E2_L1_LOAD_01` region entity, instance index 2 of the
`e2_l1` placement in entry 552, supplies filenames and a transform and
inherits that collision default. Evidence
`ev_f89ac53137b626c1115539d345d26f51addb372b8a8c6f8da95eaaa5c01f7fa0`,
`ev_dec6cb9732ba79f02607bbddb47e057d13eee7d9feb71debfbe6daf7c4c144ec`,
`ev_144417b8f226d8cfc48364d16cc0ef23f19dfa19f6b6af3acf2ea50595330d62`,
`ev_1525a614b94aecd2732b21cd63676659f4c18f0d0358bd73aeea6f883eb414ae`.

## Direct3D 9 scene state

The table lists the numbered queues in their processing order at
`0x4aa4a0`. The normal path sets the depth comparison to less than or
equal for these queues. Source and destination factors below describe
color blending. The depth and blend helpers also have a runtime override
controlled by device state `+0xe58` bit `0x80`. That override belongs to
other rendering work pending separate verification. Evidence
`ev_7f0ae66ada7e0a32d7f34bc8b5b1f334f3d9b125e66713aa384f9072bf73d57e`,
`ev_d36ee3278602e19c7ab1bf96324dd84965402cce3acc264ae7c18d369624a621`,
`ev_c22f2c451d008baa0659dc10b3fea4604407a03d937a8afc5e37b2f1d7436791`.
[D3D9 render states](https://learn.microsoft.com/en-us/windows/win32/direct3d9/d3drenderstatetype) ·
[Comparison functions](https://learn.microsoft.com/en-us/windows/win32/direct3d9/d3dcmpfunc) ·
[Blend factors](https://learn.microsoft.com/en-us/windows/win32/direct3d9/d3dblend) ·
[Blend operations](https://learn.microsoft.com/en-us/windows/win32/direct3d9/d3dblendop)

| Queue order | Blend selector | Color blend | Alpha test | Depth write |
|---|---:|---|---|---|
| 3, 12, 4, 10 | 1 | Disabled | Greater than `127/255` | On |
| 8, 9 | 2 | Add, source alpha and inverse source alpha | Greater than zero | On |
| 7, 6 | 2 | Add, source alpha and inverse source alpha | Greater than zero | Off |
| 11 | 4 | Reverse subtract, one and one | Greater than zero | Off |
| 5 | 3 | Add, source alpha and one | Greater than zero | Off |

The consumer at `0x4aade0` sorts each queue by an unsigned 32-bit key in
decreasing order using `0x4aaef0`. The enqueue routine `0x4a8dd0` gives
queue 6 the float bits of the nonnegative squared distance. Other shown queues
combine a draw grouping key with an inverted, quantized distance component.
Evidence `ev_4fe1cebca337d0b08214406e7389e212d38a30156e854a43080f98e61d1a3b36`,
`ev_cae39bd05d6ea7a963a524dffdb621695df17a0aa1b1652528800c26583f5e27`,
`ev_c579eb2926ea37fcc4ecad337706a6cd97fcaa45b980b5680b26d9bb816ae023`.

All 13 loose compiled effects matched their repeated archive copies by SHA-256.
Reading their technique and pass declarations using Wine's compiled effect
layout found 85 named techniques with one pass each. Those passes had zero
explicit assignments for blend factors, operations or enable states, alpha
test or reference states, cull mode, or depth enable, comparison or writes.
The draw submission and dispatcher provide the observed state assignments.
The compiled passes still select shaders, and the inputs used to compute
fragment alpha and animation can vary by technique. [Compiled shaders and preshaders](pc-shaders.md) · [Packfile digest matches](../formats/pc-packfile.md#identifying-the-repeated-entries) ·
[Wine 10.0 compiled effect reader](https://github.com/wine-mirror/wine/blob/wine-10.0/dlls/d3dx9_36/effect.c)

## Archive cross-check

Reading the draw table offset at descriptor `+0x24` and the draw count at
`+0x04` across all 624 hunk containers found 6,604 models and 51,085 draws.
Counts below include all draws before visibility or scene registration filters.
The table shows stored queue values before applying the loader default or
submission remap.

| Stored queue | Rigid draws | Skinned draws |
|---:|---:|---:|
| 0 | 38,775 | 1,272 |
| 3 | 163 | 2 |
| 4 | 1 | 0 |
| 5 | 5,920 | 317 |
| 6 | 3,923 | 9 |
| 7 | 602 | 0 |
| 8 | 81 | 0 |
| 10 | 20 | 0 |

Of the 221 models matching an EntityPlacement resource name
case-insensitively, 215 have a nonzero descriptor `+0x40`. Of the 16
matching names with `_Skewing` appended, 15 have zero at that offset.
`E2_L1_LOAD_01` at archive entry 1248 has 606 base draws spanning stored
queues 0, 5, 6, 7 and 8. Its Skewing model has 15 rigid draws, all with
stored queue 0 and cull selector 2. `E1_L1_LOAD_09` at entry 977 has
174 base draws in stored queues 0, 6, 8 and 10.

Decoding both `E2_L1_LOAD_01` models in bind pose gave 53,532 base triangles
and 2,200 Skewing triangles. Comparing unordered triangle corners after
rounding positions to 0.1, 0.01 and 0.001 model units found zero matching
triangles at all three precisions. Coplanar overlap with different
tessellation remains possible.

Remaining questions include effect-specific fragment alpha and runtime state
overrides and special passes outside the numbered queues above. These findings
come from static inspection of the reference copy. In-game frame outputs have
yet to be measured against the same camera and scene.

## Verified Skybox, `_Skewing` Animated Props, and Frustum Culling (`Scooby.exe`)

Additional Ghidra decompilation (REA 6.9.0 / Ghidra 12.1.4) verified the remaining
scene-level rendering paths:

- **Level skyboxes (`FUN_004c7046`, `FUN_004a6a60`, `FUN_004aa4a0`)**:
  - `EntityStaticLevelDescriptor` (`class 166` in `pc/hunkfiles/entitytemplate.hnk`,
    member `7`, `type 17`, high 16-bit string-pool offset) provides
    `m_szSkyGraphicsModelName` (reflection row `0x654c28`, FNV-1a `0xb9b0c436`,
    offset `+0x54`).
  - `FUN_004c7046` (`ev_11b0c380...`) resolves the skybox model via `0x4a2e00`
    and registers it at `[scene + 0x10c]` via `FUN_004a6a60` (`ev_3d3eaceb...`).
  - `FUN_004aa4a0` (`ev_f2c0853f...`) renders `[scene + 0x10c]` **first** (before
    draw queues `3, 12, 4, 10, 8, 9, 7, 6, 11, 5`) with identity rotation translated
    to the camera world position (`FUN_004ba540 + 0x30`), fog disabled (`0x4b1890`),
    depth test disabled (`0x4b16c0(dev, 0, 0)`), and depth writes disabled
    (`0x4b16c0(dev, 1, 0)`). `sky.fxo` additionally pins `clip_pos.z = clip_pos.w * 0.999`.
- **`_Skewing` animated props (`FUN_004dc5b9`, `FUN_0053dea3`, `FUN_0053dd5f`, `FUN_0053dfb8`)**:
  - `FUN_004dc5b9` (`ev_89c04d08...`) reads 4 floats from `EntityStaticLevelDescriptor`
    `+0xf0..+0xfc` (`m_fSkewAmplitude`, `m_fSkewSpeedMultiplier`,
    `m_fSkewAmplitudeTree`, `m_fSkewSpeedMultiplierTree` — class `166` members `36..=39`,
    defaults `0.2, 0.6, 0.2, 0.4`).
  - `FUN_0053dd5f` (`ev_400344f1...`) looks up skeleton nodes `x_skew1..16` (type 0)
    and `x_skewt1..16` (type 1) and assigns initial phase in `[0.0, 10.0]`.
  - `FUN_0053dfb8` (`ev_f86427ec...`) advances `phase += speed * dt`, computes
    `angle = sin(phase) * amplitude`, constructs the Y-lean matrix (identity with
    row 1 = `[sin(angle), cos(angle), 0, 0]`), multiplies by each node's base local
    matrix (`FUN_0045c370`) while preserving translation `[+0x30..+0x3c]`, and updates
    the node pose (`0x4a3910`).
- **Frustum & partition culling (`FUN_004a83f0`, `FUN_004a87e0`, `FUN_004a9950`, `FUN_004a9e10`, `FUN_004bcb10`)**:
  - Spatial tree traversal (`FUN_004a9950`, `ev_016722c5...`) and descriptor `+0x40`
    partition traversal (`FUN_004a83f0`, `ev_32d10405...`) both test world-space AABBs
    `(center, half_extents)` against 6 camera frustum planes via `FUN_004a87e0` /
    `FUN_004bcb10` (`center · n + d < -(|hx·nx| + |hy·ny| + |hz·nz|)` -> culled) and
    apply per-draw squared-distance culling (`dist_sq < max_dist^2`).
  - **Open discrepancy**: The viewer currently applies the exact 6-plane AABB frustum
    test per GPU batch (`--no-cull` disables it); per-draw `max_dist` distance culling
    and descriptor `+0x40` hierarchical skip-node traversal remain future optimizations,
    and per-instance dynamic lighting evaluation still evaluates at the camera eye
    rather than per-object world center.
