# PC Compiled Shaders and Material Parameters

This note documents the compiled Direct3D 9 `.fxo` effects and runtime material parameter bindings for the reference PC [source archive](README.md) and `Scooby.exe` (`a6bfd3adbe6bf6cac124f5c1d5b858592849d0090afd973abd05ae48075a56d6`). [Render queues and draw states](pc-render-states.md) · [Model layout](../formats/pc-model.md)

## Archive `.fxo` inventory and model shader usage

The packfile stores 13 unique compiled D3DX9 `.fxo` effect blobs (`0xfeff0901` header), each repeated 27 times across the directory and matching the loose `pc/shaders/*.fxo` files by both SHA-256 and 32-bit FNV-1a path hash. Auditing all 6,604 `RenderModelTemplate` resources (17,153 materials, 51,085 draws) shows that 8 of those 13 effects are referenced by model materials:

| Effect | Materials | Preserved techniques / variants | Primary inputs & behavior |
|---|---:|---|---|
| `diffuse` | 10,687 | `rigidmesh`, `rigid_skin`, `smooth_skin_1..2`, `*_lit` | `diffuseTex` * `diffuseColour` * vertex color, optional fog (`g_v4FogParams`/`g_v4FogColour`), and SH + 3-light accumulation in `*_lit` |
| `diffuse_rim` | 4,123 | `rigidmesh`, `rigid_skin`, `smooth_skin_1..3`, `*_lit` | Adds `g_v3LightAmbient` to `v0` in PS (both lit and unlit variants) |
| `diffuse_uvanim` | 1,256 | `rigidmesh`, `rigid_skin`, `smooth_skin_1` (no `_lit` PS) | Unlit `tex * v0` with preshader-quantized UV scroll (`scrollUV`, `stepUV`, `fTime:TIME`) |
| `diffuse_outline` | 796 | `rigidmesh`, `rigid_skin`, `smooth_skin_1..2`, `*_lit` | Same compiled VS/PS math as `diffuse` (`rigidmesh` / `lit`) in the PC `.fxo` |
| `diffuse_specular_outline` | 159 | `<none>` (uses default technique) | SH + ambient in VS, Blinn-Phong specular (`glossTex`, `specularColour`, `specularPower * 4.0`) + fog in PS |
| `waterwii` | 70 | `<none>` (`rigidmesh` technique) | World-XZ sine/cosine vertex wave (`waves = (0.10, 0.10, 0.04, 20.0)`), dual scrolling world-XZ UVs (`overlayTex` normal map, `reflectionTex` 2D map), Fresnel alpha, `+0.02` blue tint |
| `sky` | 59 | `<none>` (`rigidmesh` technique) | Pins clip depth to `0.999 * w` (`mul oPos.zw, r0.x, c11.xyxy`), quantized UV scroll (`scrollUV`, `stepUV`, `fTime:TIME`) |
| `diffuse_specular` | 3 | `<none>` | Identical VS/PS bytecode and preshader to `diffuse_specular_outline` |

The remaining 5 `.fxo` files in `pc/shaders/` (`cloth`, `diffuse_normal`, `diffuse_vertex`, `primitive`, `water`) are not referenced by any `RenderModelTemplate` material in the PC packfile.

## `Scooby.exe` runtime material & technique rules

Disassembly of `Scooby.exe` explains three behaviors observed in the raw serialized descriptors:

1. **Dynamic lighting technique selection (`draw.flags & 0x0400`)**:
   In `0x4a3319..0x4a3422`, when a draw record's low flags word has bit `0x0400` set, the loader switches each material's technique to `"%s_lit"` (or `"lit"` when the material has no technique string). Static level geometry has `flags & 0x0400 == 0` and uses pre-baked vertex lighting via the unlit `rigidmesh` shader, whereas characters, vehicles, moving platforms, and dynamic props set `0x0400` to enable dynamic SH/light evaluation.
2. **Runtime `diffuseColour` initialization (`0x4a3486`, `0x4a34f9`, `0x4a5b00`)**:
   Although 796 `diffuse_uvanim` materials, 793 `diffuse_outline` materials, and 25 `diffuse` materials serialize `diffuseColour = [0, 0, 0, 1]` in the hunk descriptor, the model constructor calls `0x4a5b00` (`SetDiffuseColour`) with `0xffffffff` (`[1, 1, 1, 1]`) on every draw instance (and `0x4a5ee0` propagates that override to the `"diffuseColour"` parameter on each draw's cloned material parameters).
3. **Scalar float parameters (`MaterialParam` `kind == 1`)**:
   In `0x4c21f0` (`0x4c23a7`), `kind == 1` parameters with nonzero `val_or_off` point to a 32-bit float inside the descriptor and bind via `ID3DXEffect::SetFloat`, whereas `val_or_off == 0` (used by `fTime:TIME`) is skipped at load time so the runtime semantic can supply frame time.

## Preshader (`PRES`/`FXLC`) formulas

Disassembling the `PRES` / `FXLC` preshader chunks embedded in the `.fxo` vertex/pixel shaders yielded the exact parameter preprocessing:

- **`diffuse_uvanim` & `sky`**:
  - `t = fmod_signed(fTime * scrollUV.xy, 16.0)` (implemented in `FXLC` via `0.0625 * (fTime * scrollUV)`, `frc`, and `16.0 * ...`, preserving sign).
  - `offset = floor(t / stepUV) * stepUV`. `diffuse_uvanim` adds `offset` to `in.uv` in `c9.xy`; `sky` computes `floor((in.uv + offset) / stepUV) * stepUV` via `c8.xy` and `c9 = 1 / stepUV`.
- **`diffuse_specular` & `diffuse_specular_outline`**:
  - Preshader multiplies `specularPower` by `4.0` (`c6.x = in[0] * 4.0`). The pixel shader evaluates `pow(max(dot(normalize(L + V), N), 0.0), c6.x) * glossTex.rgb * specularColour.rgb`.
- **`waterwii`**:
  - Vertex shader displaces `world.y += 0.04 * (sin(phase.x) + cos(phase.y))` where `phase = fmod_signed(world.xz, 20.0) * 0.10 * fTime`.
  - Pixel shader derives `layer1_uv = world.xz * 0.02 + fTime * (0.10, -0.015)` and `layer2_uv = world.xz * 0.10 + (sin(fTime), cos(fTime)) * 0.027`, unpacks the tangent-space normal from `overlayTex` (`layer2_uv`), reflects `normalize(world - camera_pos)` around the world-space perturbed normal, and samples `reflectionTex` at `(reflect.x, reflect.z) + layer1_uv` multiplied by vertex color.
  - Final RGB scales the reflection by `fReflectivity` (default `0.4`) and adds `+0.02` to blue (`min(b * fReflectivity + 0.02, 1.0)`); final alpha is `(1.0 - abs(reflect.y)) * 0.2 + 0.6`.

## Verified L2 SH, 3-Dynamic-Light, and View-Z Fog Math

Decompiling `Scooby.exe` (`FUN_004adcf0`, `FUN_004ad930`, `FUN_004b1890`) alongside disassembling `diffuse.fxo` (`vs_2_0 @ 0xb310` and `ps_2_0 @ 0x1e3c`) confirmed the exact lighting and fog equations:

- **L2 Spherical Harmonics (`FUN_004adcf0`, `ev_0d2fbe82...`)**:
  - Accumulates each directional light `(colour, toward_light)` with basis weights `(4/17, 8/17·x, 8/17·y, 8/17·z, 15/17·xz, 15/17·zy, 15/17·xy, 5/68·(3z²−1), 15/68·(x²−y²))`.
  - `diffuse.fxo` `vs_2_0 @ 0xb310` evaluates `g_SHCoefficients[0..8]` against world-space normal `N` in the exact same basis order and multiplies by `vertex_color.rgb * diffuseColour.rgb` into `oD0.rgb`.
  - `FUN_004ad930` (`ev_777140b9...`) supplies the fallback when no lighting environment is active: `g_v3LightAmbient = 0xff1a1a1a`, `g_v3LightDiffuse = 0xffe5e5e5`, `g_v3LightDirection = [0, 1, 0]`.
- **3 Dynamic Lights (`diffuse.fxo` `vs_2_0 @ 0xb310` & `ps_2_0 @ 0x1e3c`)**:
  - Point and spot lights are gated by their authored AABB volume (`aabb_contains`) before ranking up to 3 active slots (`SceneLighting::evaluate_dynamic_lights`), preventing distant low-falloff lights (such as `clubhouse`'s `LightPoint_LightPoint1` with `reference_brightness = 0.9999`) from tinting actors outside their room.
  - For each slot `i ∈ 0..3`: `L = normalize(world_pos - pos_i)`, `d = length(world_pos - pos_i)`, `cosθ = dot(dir_i, L)`, `ang = max(dot(ang_i, (1, cosθ, cosθ²)), 0)`, `dist = 1 / dot(dist_i, (1, d, d²))`, `ndotl = max(-dot(N, L), 0)`, summed into `oD1.rgb` (clamped to `[0, 1]` matching D3D9 `COLOR1`).
  - `ps_2_0 @ 0x1e3c` combines lighting as `(oD0.rgb + g_v3LightAmbient) * diffuseTex.rgb + oD1.rgb` (dynamic lights are added post-albedo).
- **Distance Fog (`FUN_004b1890`, `ev_6a70c54f...`, & `diffuse.fxo`)**:
  - `g_v4FogParams = [start, end, (end > start) ? 1/(end - start) : 0, fog_type]`.
  - `vs_2_0 @ 0xb310` computes view-space Z (`dot(world_pos, g_m44View[2])`) and `fog_factor = clamp((view_z - start) * inv_range, 0, 1)`; `ps_2_0 @ 0x1e3c` blends via `lerp(lit_rgb, g_v4FogColour.rgb, fog_factor)`.
  - Level defaults are extracted from `EntityStaticLevelDescriptor` (class `166`) inside `pc/hunkfiles/entitytemplate.hnk` (`0xefc695cd`).
