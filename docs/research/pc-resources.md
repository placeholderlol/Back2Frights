# PC resource lookup, inventory and native handlers · 2026-11-29

This note records executable evidence and whole-archive measurements for the fingerprinted PC `Packfile.dat` (`1c368444377349c2c9b4214cf6b771ec333d963d730c8bbbabf61c48aa4cc38c`) and `Scooby.exe` (`a6bfd3adbe6bf6cac124f5c1d5b858592849d0090afd973abd05ae48075a56d6`). See [tools.md](tools.md) for the Ghidra/REA setup and checkpoint configuration. The external evidence bundles and audit tables live outside the repository under `~/.local/share/back2frights/asset-phase/rea-asset-evidence.json`, `~/.local/share/back2frights/asset-phase/rea-asset-restore.json`, and `~/.local/share/back2frights/asset-phase/audit.tsv`.

## Named archive entries

Static analysis of `Scooby.exe` in Ghidra (recorded in `~/.local/share/back2frights/asset-phase/rea-asset-evidence.json` and `~/.local/share/back2frights/asset-phase/rea-asset-restore.json`) established how the PC archive driver mounts prefixes, normalizes paths, hashes lookups, and reads packfile payloads. Because the preserved Ghidra Program checkpoint was saved prior to the Back2Frights rename, its annotated procedure symbols retain their original `ReFrighted_*` names alongside the verified virtual addresses below:

- **`0x42d568` (`ReFrighted_MountPcResourceDrivers`)** (`ev_1d98b799018d3ddf86b2b94cde8ed5b9c0416050594a79f7f7bc2ceba7e81692`, decompiled at `0x42d5c5` in `ev_17dc3ee376f6dfdd3f9151db685b290cbb275af6892a71e20d6e6b378f6da8c2`): opens `"packfiledir|PACKFILE.DAT"` via `0x50f185`, wraps it with the `!ZLS` decompression driver (`0x50e8b7`), and mounts virtual prefixes including `"globals|"` (`"./pc/globals"`), `"hunkfiles|"` (`"./pc/hunkfiles"`), `"movies|"` (`"./pc/movies"`), `"sound|"` (`"./pc/sound"`), `"thumbnails|"` (`"./pc/level_thumbnails"`), `"screenshots|"` (`"./pc/screenshots"`), `"logs|"` (`"./../logs"`), and `"romassets|"`.
- **`0x50e9ea` (`ReFrighted_JoinPackfilePath`)** (`ev_ccdb0d376544e66f64bfb2537903745ca139da395c3b7b822dbaaec12df5fe01`, decompiled at `0x50ea00` in `ev_e783953cde0d63704e46271eb5eeeac060396e0366154d89cf20fe98b6cb32f1`): strips leading `./` or `.\` prefixes from the mount base, inserts a `/` separator if needed, appends the leaf path, and maps every `\` to `/`.
- **`0x4600a0` (`ReFrighted_HashFoldedString`)** (`ev_3fff1b2e077e3f37dd5d1b6c9818968ba5a918ca656bb54ddd074a4bc466a3b0`, decompiled in `ev_85207f189b8caa9e653a14f20b996cd9801f1c3e89a071b9ad45d55fe02cb73d`): computes 32-bit FNV-1a (initial seed `0x811c9dc5`, multiplier `0x01000193`) stopping at the first NUL byte (`'\0'`), folding ASCII `'A'..='Z'` to `'a'..='z'` and sign-extending each `char` before XOR. By contrast, `0x460070` (`ev_f4ae97534e82fdd45051fa09cd092311953e2abab8a2f09c6e4928d7969ca241`) omits the ASCII case fold and is used for case-sensitive resource/clip hashes.
- **`0x50ea56` (`ReFrighted_PackfileLookup`)** (`ev_956249180eddb1a0efa874ec7eeb973eae4babb3644209421571d8b3a944c383`, decompiled in `ev_8c5eb547a11f243a95d145d134e21b819e798c09eae30877a78d7a547835a39a`, and verified on checkpoint restore in `rea-asset-restore.json` record `ev_5b567cfb56a3c731c83c463d4001c271c140ce5b94f13143e8a74c4f8fc6f278`): hashes the joined path via `0x4600a0` and binary-searches the 12-byte directory records, returning the first equal midpoint.
- **`0x50eee8` (`ReFrighted_ReadPackfileDirectory`)** (`ev_73275baec760b299408009be17cfef85acf0fd8ddf950906fcb0d9198124ad98`, decompiled at `0x50ef31` in `ev_5266f6f6c8d0fef87f36f0648300cfaa203ffddb6df5ebb83ba3c95c165c9183`): opens the packfile (`"BasicPackfileFileSystemDriver.c"`), validates the 8-byte `PAK\0` header, and reads `count * 12 + 8` directory bytes.
- **`0x50dfa0` (`ReFrighted_ReadZlsStream`)** (`ev_6ccc7e0740a6330cb89cbd25df0f916c83bb0a0c967bf54a23dedad1e59ca4f4`, decompiled at `0x50e0ae` in `ev_ec6ec72751e7e0eebf3719e133365473fa988d20ef148fc32b518f13b54d07fe`): reads the `!ZLS` wrapper and streams the compressed zlib payload.

Applying `ReFrighted_HashFoldedString` (`packfile_name_hash` in `src/lib.rs`) to joined `pc/hunkfiles/...` paths establishes concrete non-shader correspondences inside the fingerprinted `Packfile.dat`:

| Entry index | Stored hash | Canonical path | Decoded contents |
|---:|---|---|---|
| `450` | `0x57ccb638` | `pc/hunkfiles/GUIAssets.files` | Root manifest requesting `if_language "en-GB" "GUIAssets_en_GB.files"` (and `"cz"`, `"pl"`) |
| `780` | `0x7f63d892` | `pc/hunkfiles/GUIAssets_en_GB.files` | Localized manifest requesting `hunkfile "GUIAssets_en_GB"` and `alias "PCGUI_en_GB" "PCGUI"` |
| `9` | `0x022e73aa` | `pc/hunkfiles/GUIAssets_en_GB.hnk` | `.hnk` container holding `StringTable` resource `PCGUI_en_GB` |
| `1384` | `0xdfca6391` | `pc/hunkfiles/ScoobyClassic.hnk` | `.hnk` container (referenced by `hunkfile "ScoobyClassic"` in entry `1499`, `0xf141ea25`) holding 35 resources including `RenderModelTemplate` `CharacterScooby`, `RenderModelTemplate` `CharacterScoobyNunchucks`, and `RenderTextureSet` `Player_ScoobyDoo` |

## Asset inventory

Running `cargo run --example audit_assets` against the fingerprinted PC `Packfile.dat` accounts for all 1,603 directory entries with zero unknown entries, matching `~/.local/share/back2frights/asset-phase/audit.tsv`:

| Container type | Count | Identification rule |
|---|---:|---|
| `.files` manifests | `628` | ASCII text starting with `maxassetcount `, validated by `Manifest::parse` |
| `.hnk` containers | `624` | `0x00000250`-byte `0x040070` header chunk, traversed by `HunkFile::parse` |
| Shader effects | `351` | Leading bytes `0x01 0x09 0xff 0xfe` (13 distinct compiled `.fxo` effects repeated 27 times each) |
| **Total entries** | **1,603** | |

Across all 624 `.hnk` containers, `audit_assets` enumerated every resource descriptor and first-child chunk tag:

| Resource class | First-child tag | Count |
|---|---|---:|
| `ClankBodyTemplate` | `0x043100` | `43` |
| `ClankBodyTemplate` | `0x044100` | `2,510` |
| `EntityPlacement` | `0x041009` | `2` |
| `EntityPlacement` | `0x042009` | `25` |
| `EntityPlacement` | `0x101009` | `6` |
| `EntityPlacement` | `0x102009` | `257` |
| `EntityTemplate` | `0x041008` | `1` |
| `LiteScript` | `0x04200c` | `38` |
| `LiteScript` | `0x04300c` | `36` |
| `NavNetwork` | `0x042110` | `55` |
| `RenderModelTemplate` | `0x101050` | `6,516` |
| `RenderModelTemplate` | `0x102050` | `88` |
| `RenderSprite` | `0x041007` | `2,095` |
| `RenderTextureSet` | `0x041056` | `13,833` |
| `SqueakSample` | `0x201090` | `3` |
| `SqueakSample` | `0x202090` | `821` |
| `SqueakSample` | `0x203090` | `11,740` |
| `SqueakStream` | `0x201092` | `417` |
| `SqueakStream` | `0x202092` | `12,133` |
| `SqueakStream` | `0x203092` | `6,940` |
| `StringTable` | `0x04100f` | `238` |
| `StringTable` | `0x04200f` | `11` |
| `StructureDescriptor` | `0x04200b` | `1` |
| `TSEDataTable` | `0x041083` | `20` |
| `TSEDataTable` | `0x042083` | `545` |
| `TSEFontDescriptor` | `0x042087` | `79` |

Graphics sub-inventories validated by `Texture2d`, `MeshBuffers`, and `AnimationClips`:

- **`RenderTextureSet` (`13,833` resources, all single-2D):** `9,384` `Dxt1`, `4,293` `Dxt5`, `151` `Bgra8`, `5` `Rgb565`.
- **`RenderModelTemplate` (`6,604` resources):** `7,171` vertex/index mesh buffer pairs (`0x040054` / `0x020055`) and `18,233` embedded animation clip records.

## Resource classes and native handlers

### Verified native handler observations

All native handler evidence below comes from Ghidra analysis of `Scooby.exe` recorded in `~/.local/share/back2frights/asset-phase/rea-asset-evidence.json` (using the local setup documented in [tools.md](tools.md); symbol names `ReFrighted_*` reflect the preserved pre-rename Ghidra checkpoint):

| Address | Annotated name / role | Verified behavior and evidence |
|---|---|---|
| `0x42d568` | `ReFrighted_MountPcResourceDrivers` | Registers `"packfiledir|PACKFILE.DAT"`, wraps it in `!ZLS` streaming (`0x50e8b7`), and mounts virtual asset prefixes (`ev_1d98b799018d3ddf86b2b94cde8ed5b9c0416050594a79f7f7bc2ceba7e81692`, `ev_17dc3ee376f6dfdd3f9151db685b290cbb275af6892a71e20d6e6b378f6da8c2` at `0x42d5c5`). |
| `0x454345` / `0x454384` | `.files` `hunkfile` directive loader | `ev_857bfee8f77dbf1c5010a7a187dfef5e2b0401e6f2eea79e2cc1a4649c8ef1dd` records the xref at `0x454345` to `0x650054`; as documented in [pc-hunk-manifest.md](../formats/pc-hunk-manifest.md), the manifest loader formats a `hunkfile` argument with `%s.hnk` at `0x454345` and opens that path at `0x454384`. |
| `0x454710` | `ReFrighted_DispatchHunkChunk` | Masks each chunk tag to its low 12 bits (`& 0xfff`), handling `0x70` (hunk header), `0x71` (resource start), `0x72` (resource end), and registered per-tag callbacks (`ev_79b08c3d3cc270bbb7cc0aadfa424b93e1f7482f7239b422f344ea39a2101bc2`, `ev_a7ecf456f604db5cd38cc727deecf7387a563030d6cd7aa027aa4e78297e9c8e`). |
| `0x455de0` | `ReFrighted_FindTypedResource` | Normalizes a resource name, hashes it with `0x4600a0` (`ReFrighted_HashFoldedString`), and resolves the resource and expected class (`ev_705e1a24365f20e2cf1bc245173be3b77488da9068343bcb870fbb8612ff904e`, `ev_ccaf60304d0b15e30a3c8b6a80dc82e28aa515ba95d5ce476eec3df3bc8b56d4`, helper `0x4537e0` in `ev_aed6a4f35e1ba0bf0092bc7e8c89fdddedc0487b8447c0206b07a84afa3abef3`). |
| `0x4ac0e0` | `ReFrighted_UploadTexture2d` | Registered for hunk chunk type `0x57` by `0x4ac0a0` (`ev_86f9ec4cd912b4658a7c8767fb830f38ca6419b1ce0cc2e6edaedd3bd9b37e3d`); creates a D3D9 2D texture and copies mip levels using `FUN_004ac400` format bit widths (`ev_7e01d1bcf6cedf4ee686b86cc6806135cba1a5f84e19f07a9b316bd525b867f6`, `ev_7c7aad044aca3598091e961dea7a614186c258b70492ad01d6f15f89eec28c31` at `0x4ac18e`, `ev_e30a13ce9d38f41214ffff3379451ed8a8cd9b30de713f383894838a0759c40d` at `0x4ac40a`). |
| `0x4ac5d0` | Cubemap texture upload callback | Registered for hunk chunk type `0x58` by `0x4ac0a0` (`ev_86f9ec4cd912b4658a7c8767fb830f38ca6419b1ce0cc2e6edaedd3bd9b37e3d`); creates a D3D9 cube texture and uploads 6 faces per mip level (`ev_4ef98ca92c7cb58ff232c26c39ed15d85ff1003295ffc6d0d4e750a832f30664` at `0x4ac67a`). No `0x58` chunks appear in the audited PC packfile. |
| `0x4a2330` | `ReFrighted_InitializeModelDrawData` | Splits concatenated `0x040052` vertex declarations on `0xff` terminators, links draw records to declarations and 20-byte buffer rows, and hashes effect/technique names with `0x460070` (`ev_d101021561e6ed112861255368db3f2ae4cd68ea68896d197479b89ed7a03a80`, `ev_b37a4f62ce8ff61afc70cd57434d6494b2c4500649d299f808da71bab041e4cf`, caller `0x4a22a0` in `ev_0d8b545907188219d4b537576d1f1207ab7dc9180a01d12bbe6586576e147880`). |
| `0x4a3bf0` | `ReFrighted_FindModelClip` | Hashes a clip name with case-sensitive FNV-1a (`0x460070`) and searches the 56-byte (`0x38`) clip array at descriptor `+0x48` using the `u16` count at `+0x10` (`ev_66111b4b7d1d6e6a0431365789c935428e16688455465e8d6a9aa5c4e917c2a5`, `ev_6afedb3236b3f51b20466b05893cf2cc5d64dff9542e61f7e93445af22e12468`). |
| `0x4c1870` / `0x4c18b0` | Shader effect lookup and parameter binding | `0x4c1870` resolves/loads a `.fxo` effect via `0x4c1480` (`D3DXCreateEffectFromFileA`, `ev_804ad679dc87a24b5974bd117b57816091e11b901bde3d2b61f2dc26b92860f7`) and calls `0x4c18b0` to validate the technique and bind `ID3DXEffect` parameter handles and `D3DXGetShaderConstantTable` registers (`ev_e353317fdf5de81b96114e8e017dddb01b3a3c31ef925aa6a3d599e8f1013799`, `ev_097d9744adb67fb49258705c18d41d189dbbd8d14769805344d61c3fc98291f7`). |
| `0x422289` | `ReFrighted_InstallWorldCollision` | Resolves a `ClankBodyTemplate` resource (`0x43afd0`), constructs a collision body, and registers up to 8 static world collision instances (`ev_91590aad26ec9da3a236f41e24dce9e605012a119e8866896641a7d5a7bd8ed1`, `ev_52cf956f3fcc6daeb973679192ab5b24f7cfe06292cab44e58e7a6fd27ca03b0` at `0x4222a5`). |
| `0x4716c0` | `ReFrighted_RegisterLiteScript` | Retrieves the hunk's `"default"` allocation (`0x452c50`), initializes the `LiteScript` payload via `0x471750`, and registers the script resource (`ev_c0341d058ed3168d73129a87b13f95daed67857d13642de427066bccf4476e83`, `ev_a0a883dbb0de745a2c43a9a74ea9f8ab1ed2879c11def62d78a052a4eaf9f355`). |
| `0x470c10` | `ReFrighted_InstantiateEntityPlacement` | Iterates placement records, looks up entity factories (`0x4713c0`), applies property records and inter-entity fixups, and attaches script hooks (`ev_d8391e22143eb62332c600107cfa909d11ef439a642cdee987327676799ababb`, `ev_ee2eb2f335ecaf9bbb740ba926289d4e1337d9dbd6633ab7c542c978a1aee54e`). |

### Open questions

- **Unparsed resource classes:** `ClankBodyTemplate`, `EntityPlacement`, `EntityTemplate`, `LiteScript`, `NavNetwork`, `RenderSprite`, `SqueakSample`, `SqueakStream`, `StringTable`, `StructureDescriptor`, `TSEDataTable`, and `TSEFontDescriptor` have verified container boundaries and counts, but their internal binary schemas are not yet specified or implemented in Rust.
- **Model internals:** Inside `RenderModelTemplate`, submesh draw records, primitive types, material/effect binding indices, skeleton hierarchy, bind pose, and keyframe/track encodings remain to be mapped.
- **Texture and hunk metadata:** Texture descriptor fields outside `+0x04`, `+0x30`, `+0x32`, `+0x36`, `+0x38`, per-material colour spaces, `.hnk` `0x040070` allocation fields, upper tag bits above the 12-bit dispatch mask, and general fixup rules remain open.
- **Manifest semantics:** Tokenization outside the six observed `.files` directives, locale fallback, and alias precedence remain open.
