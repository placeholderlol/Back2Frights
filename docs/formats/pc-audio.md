# PC `SqueakSample` and `SqueakStream` audio formats

Verified against the fingerprinted PC `Packfile.dat` (`32,054` audio resources across `624` `.hnk` containers) and static Ghidra analysis of `Scooby.exe` (`a6bfd3adbe6bf6cac124f5c1d5b858592849d0090afd973abd05ae48075a56d6`). [Resource inventory](../research/pc-resources.md) · [Hunk containers](pc-hunk.md)

## Overview

`Scooby.exe` registers two audio resource classes in its resource type table at `0x6516bc..0x65171c` (`ev_d8f550bd3b7f3939d61ee52e798176c71a78ebe523692463f26be2834b4cb0eb`) and mounts `./pc/sound` under the virtual `"sound|"` prefix in `ReFrighted_MountPcResourceDrivers` (`0x42d6a2`, `ev_aab11d2d268561ec4456c176cf849719ebc558d6fb8743ce2ab5bd2243e18650`). Sound lookup (`FUN_00485590`, `ev_ffafeb3ddc20cec101dbecf9a125c025159698bfff636922b49bfdde93099823`) checks `SqueakSample` (`&DAT_006516cc`) first and then `SqueakStream` (`&DAT_006516fc`).

## `SqueakSample` (`0x201090` / `0x202090` / `0x203090`)

Every `SqueakSample` resource has child `0` (header + inline PCM data) and child `1` (`0x040002` relocation table).

| Offset | Type | Meaning |
|---:|---|---|
| `0x00` | `u32` ptr | Pointer into child `0` to the inner sample descriptor (`0x20` normally, or `0x20 + 8 * marker_count` when markers are present) |
| `0x04` | `u32` | Sample flags |
| `0x08` | `f32` | 3D minimum attenuation distance |
| `0x0c` | `f32` | 3D maximum attenuation distance |
| `inner + 0x00` | `u32` | Total sample frames |
| `inner + 0x04` | `u32` ptr | Pointer into child `0` to raw 16-bit little-endian PCM payload |
| `inner + 0x08` | `u32` | `loop_begin` (in sample frames) |
| `inner + 0x0c` | `u32` | `loop_end` (in sample frames) |
| `inner + 0x10` | `40` bytes | Windows `WAVEFORMATEXTENSIBLE` (`wFormatTag = 0xFFFE`, `KSDATAFORMAT_SUBTYPE_PCM`) |
| `inner + 0x38` | `36` bytes | Windows `XAUDIO2_BUFFER` (`AudioBytes` at `inner + 0x3c`, `pAudioData` at `inner + 0x40`) |

## `SqueakStream` (`0x201092` / `0x202092` / `0x203092`)

Verified directly via `FUN_00487250` (`ev_801cdbbaab6a4c11c672648e4a109fcde9d0f273448b46ca48b1caeb04bdb8c9`):
- Child `0` (`0x20x092`, `>= 100` bytes): stream header (+ optional inline filename for 2-chunk external streams).
- Optional child `1` (`0x04x093`) and child `2` (`0x04x094`): external filename string or inline compressed stream bytes.
- Final child (`0x040002`): relocation table.

| Offset | Type | Meaning |
|---:|---|---|
| `0x00` | `[u8; 4]` | Codec FourCC: `SPEX` (Speex), `VORB` (Ogg Vorbis, `SqueakStreamSourceVorbis.inc`), or `RAWI` (raw PCM) |
| `0x04` | `u8` | `source_kind`: `1` = external file under `./pc/sound/<filename>` (`"sound|%s"`), `2` = inline RAM buffer (`"ram|%x,%d"`) |
| `0x05` | `u8` | Codec quality / parameter |
| `0x06` | `u8` | Channel count |
| `0x08` | `u32` | Total sample frames |
| `0x0c` | `u32` | Sample rate (Hz) |
| `0x10` / `0x14` | `u32` / `u32` | `loop_begin` / `loop_end` |
| `0x1c` | `u32` ptr | Pointer to NUL-terminated filename (`source_kind == 1`) or inline compressed payload (`source_kind == 2`) |
| `0x20` | `u32` | External file size or inline payload byte length |
| `0x24` / `0x28` / `0x2c` | `f32[3]` | `min_distance`, `max_distance`, `volume` |
| `0x30` / `0x34` | `u16` / `u32` ptr | Stream marker count & pointer to 8-byte `{id, sample_pos}` entries |
| `0x38` | `40` bytes | Windows `WAVEFORMATEXTENSIBLE` |

## Verification

- **Corpus audit (`audit_assets`):** All `32,054 / 32,054` audio resources parsed with 0 errors:
  - `12,564` `SqueakSample` resources (`817,816,624` bytes of 16-bit PCM).
  - `19,490` `SqueakStream` resources (`8,133` external `./pc/sound/*.raw`, `11,357` inline): `19,134` `SPEX`, `354` `VORB`, `2` `RAWI`.
- **Synthetic tests:** `tests/audio.rs` validates all `SqueakSample` and `SqueakStream` tag variants, PCM decoding, external vs inline stream resolution, and error rejection.
