//! Borrowed parsers for PC `SqueakSample` (`0x20x090`) and `SqueakStream` (`0x20x092`) audio resources.

use thiserror::Error;

use super::{Resource, u16_le, u32_le};

const SAMPLE_HEADER_SIZE: usize = 0x7c;
const STREAM_HEADER_SIZE: usize = 0x64;
const CHUNK_TAG_RELOCATION: u32 = 0x04_0002;
const CHUNK_PTR_MASK: u32 = 0x3FFF_FFFF;
const CHUNK_PTR_SHIFT: u32 = 30;

/// Errors returned while parsing a `SqueakSample` or `SqueakStream` resource.
#[derive(Debug, Eq, Error, PartialEq)]
pub enum AudioError {
    #[error("resource has wrong class (expected SqueakSample or SqueakStream)")]
    WrongClass,
    #[error("invalid or unsupported audio chunk layout")]
    InvalidChunks,
    #[error("invalid relocation table in audio resource")]
    InvalidRelocation,
    #[error("audio payload range exceeds chunk bounds")]
    InvalidPayloadRange,
    #[error("invalid UTF-8 string in audio resource")]
    InvalidString,
}

/// Chunk tag version family for `SqueakSample` (`0x201090`/`0x202090`/`0x203090`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SampleChunkVersion {
    V201090,
    V202090,
    V203090,
}

/// Chunk tag version family for `SqueakStream` (`0x201092`/`0x202092`/`0x203092`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StreamChunkVersion {
    V201092,
    V202092,
    V203092,
}

/// Decoded `WAVEFORMATEX` / `WAVEFORMATEXTENSIBLE` core parameters.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WaveFormat {
    pub format_tag: u16,
    pub channels: u16,
    pub sample_rate: u32,
    pub avg_bytes_per_sec: u32,
    pub block_align: u16,
    pub bits_per_sample: u16,
}

impl WaveFormat {
    fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 16 {
            return None;
        }
        Some(Self {
            format_tag: u16_le(&bytes[0..2]),
            channels: u16_le(&bytes[2..4]),
            sample_rate: u32_le(&bytes[4..8]),
            avg_bytes_per_sec: u32_le(&bytes[8..12]),
            block_align: u16_le(&bytes[12..14]),
            bits_per_sample: u16_le(&bytes[14..16]),
        })
    }
}

/// Parsed `SqueakSample` resource containing an embedded PCM/XAudio2 sample buffer.
///
/// Verified against `Scooby.exe` (`0x6516bc`, `FUN_00485590`, `FUN_00483200`):
/// - Child 0 (`0x201090`/`0x202090`/`0x203090`): 124-byte (`0x7c`) header embedding
///   3D attenuation distances, `WAVEFORMATEXTENSIBLE` at `+0x30`, `XAUDIO2_BUFFER` at
///   `+0x58`, and inline 16-bit PCM data at `+0x7c`.
/// - Child 1 (`0x040002`): relocation table.
#[derive(Clone, Debug, PartialEq)]
pub struct SqueakSample<'a> {
    pub version: SampleChunkVersion,
    pub name: &'a str,
    pub flags: u32,
    pub min_distance: f32,
    pub max_distance: f32,
    pub sample_count: u32,
    pub loop_begin: u32,
    pub loop_end: u32,
    pub format: WaveFormat,
    pub pcm_bytes: &'a [u8],
}

impl<'a> SqueakSample<'a> {
    pub fn parse(resource: &Resource<'a>) -> Result<Self, AudioError> {
        if resource.class != b"SqueakSample" {
            return Err(AudioError::WrongClass);
        }
        let name = std::str::from_utf8(resource.name).map_err(|_| AudioError::InvalidString)?;

        let mut chunks = resource.chunks();
        let c0 = chunks.next().ok_or(AudioError::InvalidChunks)?;
        let c1 = chunks.next();
        if chunks.next().is_some() {
            return Err(AudioError::InvalidChunks);
        }

        let version = match c0.tag {
            0x20_1090 => SampleChunkVersion::V201090,
            0x20_2090 => SampleChunkVersion::V202090,
            0x20_3090 => SampleChunkVersion::V203090,
            _ => return Err(AudioError::InvalidChunks),
        };

        let d0 = c0.payload;
        if d0.len() < SAMPLE_HEADER_SIZE {
            return Err(AudioError::InvalidChunks);
        }
        if let Some(reloc) = c1 {
            if reloc.tag != CHUNK_TAG_RELOCATION {
                return Err(AudioError::InvalidChunks);
            }
            validate_relocation_chunk(reloc.payload, &[d0])?;
        }

        let (inner_chunk, inner_off) = decode_chunk_ptr(u32_le(&d0[0..4]));
        if inner_chunk != 0 || inner_off.checked_add(0x5c).is_none_or(|end| end > d0.len()) {
            return Err(AudioError::InvalidChunks);
        }
        let inner = &d0[inner_off..];

        let flags = u32_le(&d0[4..8]);
        let min_distance = f32_le(&d0[8..12]);
        let max_distance = f32_le(&d0[12..16]);
        let sample_count = u32_le(&inner[0x00..0x04]);
        let data_ptr_raw = u32_le(&inner[0x04..0x08]);
        let loop_begin = u32_le(&inner[0x08..0x0c]);
        let loop_end = u32_le(&inner[0x0c..0x10]);
        let format = WaveFormat::parse(&inner[0x10..0x20]).ok_or(AudioError::InvalidChunks)?;
        let audio_bytes = u32_le(&inner[0x3c..0x40]) as usize;

        let (data_chunk, data_off) = decode_chunk_ptr(data_ptr_raw);
        if data_chunk != 0 {
            return Err(AudioError::InvalidPayloadRange);
        }
        let data_end = data_off
            .checked_add(audio_bytes)
            .filter(|&end| end <= d0.len())
            .ok_or(AudioError::InvalidPayloadRange)?;

        Ok(Self {
            version,
            name,
            flags,
            min_distance,
            max_distance,
            sample_count,
            loop_begin,
            loop_end,
            format,
            pcm_bytes: &d0[data_off..data_end],
        })
    }

    /// Decode little-endian 16-bit signed PCM samples into `Vec<i16>`.
    pub fn decode_i16_pcm(&self) -> Vec<i16> {
        self.pcm_bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| i16::from_le_bytes(*pair))
            .collect()
    }
}

/// Source storage kind of a `SqueakStream` (`FUN_00487250` `+0x04`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StreamSource<'a> {
    /// External file under `./pc/sound/<filename>` (`source_kind == 1`, `"sound|%s"`).
    ExternalFile { filename: &'a str, file_bytes: u32 },
    /// Inline compressed stream bytes stored in hunk child 2 (`source_kind == 2`, `"ram|%x,%d"`).
    InlineBytes(&'a [u8]),
}

/// Parsed `SqueakStream` resource describing either an external `./pc/sound/*.raw` stream
/// or an inline compressed stream payload.
///
/// Verified against `Scooby.exe` (`0x6516ec`, `FUN_00487250`):
/// - Child 0 (`0x201092`/`0x202092`/`0x203092`): 100-byte (`0x64`) header with 4-byte
///   codec FourCC (`SPEX`, `OGG `, etc.), `source_kind` at `+0x04`, `channels` at `+0x06`,
///   `total_samples` at `+0x08`, `sample_rate` at `+0x0c`, source pointer/length at
///   `+0x1c`/`+0x20`, and `WAVEFORMATEXTENSIBLE` at `+0x38`.
/// - Child 1 (`0x04x093`): NUL-terminated external filename (when `source_kind == 1`).
/// - Child 2 (`0x04x094`): inline compressed audio bytes (when `source_kind == 2`).
/// - Child 3 (`0x040002`): relocation table.
#[derive(Clone, Debug, PartialEq)]
pub struct SqueakStream<'a> {
    pub version: StreamChunkVersion,
    pub name: &'a str,
    pub codec_fourcc: [u8; 4],
    pub codec_param: u8,
    pub channels: u8,
    pub total_samples: u32,
    pub sample_rate: u32,
    pub loop_begin: u32,
    pub loop_end: u32,
    pub min_distance: f32,
    pub max_distance: f32,
    pub volume: f32,
    pub format: WaveFormat,
    pub source: StreamSource<'a>,
}

impl<'a> SqueakStream<'a> {
    pub fn parse(resource: &Resource<'a>) -> Result<Self, AudioError> {
        if resource.class != b"SqueakStream" {
            return Err(AudioError::WrongClass);
        }
        let name = std::str::from_utf8(resource.name).map_err(|_| AudioError::InvalidString)?;

        let all_chunks: Vec<_> = resource.chunks().collect();
        if all_chunks.is_empty() || all_chunks.len() > 4 {
            return Err(AudioError::InvalidChunks);
        }
        let (data_chunks, reloc_chunk) =
            if all_chunks.len() >= 2 && all_chunks.last().unwrap().tag == CHUNK_TAG_RELOCATION {
                (
                    &all_chunks[..all_chunks.len() - 1],
                    Some(all_chunks.last().unwrap()),
                )
            } else {
                (&all_chunks[..], None)
            };

        let c0 = &data_chunks[0];
        let version = match c0.tag {
            0x20_1092 => StreamChunkVersion::V201092,
            0x20_2092 => StreamChunkVersion::V202092,
            0x20_3092 => StreamChunkVersion::V203092,
            _ => return Err(AudioError::InvalidChunks),
        };

        let d0 = c0.payload;
        if d0.len() < STREAM_HEADER_SIZE {
            return Err(AudioError::InvalidChunks);
        }
        let payloads: Vec<&[u8]> = data_chunks.iter().map(|c| c.payload).collect();
        if let Some(reloc) = reloc_chunk {
            validate_relocation_chunk(reloc.payload, &payloads)?;
        }

        let codec_fourcc = [d0[0], d0[1], d0[2], d0[3]];
        let source_kind = d0[4];
        let codec_param = d0[5];
        let channels = d0[6];
        let total_samples = u32_le(&d0[0x08..0x0c]);
        let sample_rate = u32_le(&d0[0x0c..0x10]);
        let loop_begin = u32_le(&d0[0x10..0x14]);
        let loop_end = u32_le(&d0[0x14..0x18]);
        let src_ptr_raw = u32_le(&d0[0x1c..0x20]);
        let src_len = u32_le(&d0[0x20..0x24]);
        let min_distance = f32_le(&d0[0x24..0x28]);
        let max_distance = f32_le(&d0[0x28..0x2c]);
        let volume = f32_le(&d0[0x2c..0x30]);
        let format = WaveFormat::parse(&d0[0x38..0x48]).ok_or(AudioError::InvalidChunks)?;

        let (src_chunk, src_off) = decode_chunk_ptr(src_ptr_raw);
        let target = *payloads
            .get(src_chunk as usize)
            .ok_or(AudioError::InvalidPayloadRange)?;
        let source = match source_kind {
            1 => {
                let tail = target.get(src_off..).ok_or(AudioError::InvalidString)?;
                let nul = tail
                    .iter()
                    .position(|&b| b == 0)
                    .ok_or(AudioError::InvalidString)?;
                let filename =
                    std::str::from_utf8(&tail[..nul]).map_err(|_| AudioError::InvalidString)?;
                StreamSource::ExternalFile {
                    filename,
                    file_bytes: src_len,
                }
            }
            2 => {
                let end = src_off
                    .checked_add(src_len as usize)
                    .filter(|&end| end <= target.len())
                    .ok_or(AudioError::InvalidPayloadRange)?;
                StreamSource::InlineBytes(&target[src_off..end])
            }
            _ => return Err(AudioError::InvalidChunks),
        };

        Ok(Self {
            version,
            name,
            codec_fourcc,
            codec_param,
            channels,
            total_samples,
            sample_rate,
            loop_begin,
            loop_end,
            min_distance,
            max_distance,
            volume,
            format,
            source,
        })
    }

    pub fn codec_str(&self) -> Option<&str> {
        std::str::from_utf8(&self.codec_fourcc).ok()
    }
}

fn decode_chunk_ptr(raw: u32) -> (u32, usize) {
    (raw >> CHUNK_PTR_SHIFT, (raw & CHUNK_PTR_MASK) as usize)
}

fn f32_le(bytes: &[u8]) -> f32 {
    f32::from_le_bytes(bytes[..4].try_into().expect("four-byte float"))
}

fn validate_relocation_chunk(reloc: &[u8], chunks: &[&[u8]]) -> Result<(), AudioError> {
    if reloc.len() < 4 {
        return Err(AudioError::InvalidRelocation);
    }
    let count = (u32_le(&reloc[0..4]) & 0x00FF_FFFF) as usize;
    let expected = count
        .checked_mul(4)
        .and_then(|n| n.checked_add(4))
        .ok_or(AudioError::InvalidRelocation)?;
    if reloc.len() != expected {
        return Err(AudioError::InvalidRelocation);
    }
    for slot in reloc[4..].as_chunks::<4>().0 {
        let (chunk_idx, off) = decode_chunk_ptr(u32_le(slot));
        let Some(target) = chunks.get(chunk_idx as usize) else {
            return Err(AudioError::InvalidRelocation);
        };
        if off.checked_add(4).is_none_or(|end| end > target.len()) {
            return Err(AudioError::InvalidRelocation);
        }
    }
    Ok(())
}
