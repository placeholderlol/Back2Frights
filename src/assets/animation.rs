//! Viewer-independent skeletal animation parsing, pose evaluation, and skinning.

use thiserror::Error;

use super::{
    AnimationClips, GraphicsError, Model, Resource,
    model::{IDENTITY_MATRIX, mul_row_major},
    u16_le, u32_le,
};

const Q14_SCALE: f32 = 1.0 / 16384.0;

/// Errors returned while decoding or evaluating skeletal animation clips.
#[derive(Debug, Eq, Error, PartialEq)]
pub enum AnimationError {
    #[error("animation clip index {clip_index} out of bounds")]
    ClipOutOfBounds { clip_index: usize },
    #[error("animation clip has malformed header or track table at offset {offset}")]
    MalformedClipData { offset: usize },
    #[error("unsupported track channel mask {mask:#x} at track {track_index}")]
    UnsupportedChannelMask { track_index: usize, mask: u32 },
    #[error("skeleton hierarchy or skinning error: {0}")]
    Model(#[from] GraphicsError),
}

/// Bitmask describing which transform channels a track stores per keyframe.
///
/// Verified against `Scooby.exe` (`0x45e410` / `0x45e850`) and all 385,008 tracks
/// across 18,233 clips in PC `Packfile.dat`, where exactly `{1, 3, 6, 7, 8, 10, 14}` occur.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct TrackChannelMask(pub u32);

impl TrackChannelMask {
    /// Uniform scale (`f32`, 4 bytes).
    pub const HAS_SCALE: u32 = 0x01;
    /// Translation (`[f32; 3]`, 12 bytes).
    pub const HAS_TRANSLATION: u32 = 0x02;
    /// Rotation quaternion (`[i16; 4]` Q1.14 `xyzw`, 8 bytes).
    pub const HAS_ROTATION: u32 = 0x04;
    /// Extra 4-float channel (`[f32; 4]`, 16 bytes: sphere/camera metadata).
    pub const HAS_EXTRA: u32 = 0x08;
    /// Alias preserved for [`Self::HAS_EXTRA`].
    pub const HAS_SCALE_OR_EXTRA: u32 = Self::HAS_EXTRA;

    pub const fn raw(self) -> u32 {
        self.0
    }

    pub const fn has_scale(self) -> bool {
        self.0 & Self::HAS_SCALE != 0
    }

    pub const fn has_translation(self) -> bool {
        self.0 & Self::HAS_TRANSLATION != 0
    }

    pub const fn has_rotation(self) -> bool {
        self.0 & Self::HAS_ROTATION != 0
    }

    pub const fn has_extra(self) -> bool {
        self.0 & Self::HAS_EXTRA != 0
    }

    /// Whether `self` is one of the seven channel masks observed in PC `Packfile.dat`.
    pub const fn is_supported(self) -> bool {
        matches!(self.0, 1 | 3 | 6 | 7 | 8 | 10 | 14)
    }

    /// Byte size of one keyframe's channel payload in `Scooby.exe` (`0x45e850`).
    pub const fn keyframe_payload_size(self) -> usize {
        let mut size = 0;
        if self.has_scale() {
            size += 4;
        }
        if self.has_translation() {
            size += 12;
        }
        if self.has_rotation() {
            size += 8;
        }
        if self.has_extra() {
            size += 16;
        }
        size
    }
}

/// Decoded keyframe sample within an [`AnimationTrack`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimationKeyframe {
    pub time_sec: f32,
    pub rotation: Option<[f32; 4]>,
    pub translation: Option<[f32; 3]>,
    pub scale: Option<[f32; 3]>,
    pub extra_channel: Option<[f32; 4]>,
}

/// Discrete event marker stored in a clip's `o20` event table.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimationEvent {
    pub time_sec: f32,
    pub event_id: u32,
}

/// A single node animation track within an [`AnimationClipData`].
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationTrack {
    pub node_hash: u32,
    pub node_index: Option<usize>,
    pub channel_mask: TrackChannelMask,
    pub keyframes: Vec<AnimationKeyframe>,
}

/// Full decoded skeletal animation clip ready for timestamp evaluation.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationClipData {
    pub name: String,
    pub hash: u32,
    pub duration_sec: f32,
    pub tracks: Vec<AnimationTrack>,
    pub events: Vec<AnimationEvent>,
}

/// Timestamp wrapping policy when evaluating an animation clip.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PlaybackMode {
    #[default]
    Loop,
    Clamp,
}

/// Evaluated skeleton matrices at a specific timestamp.
#[derive(Clone, Debug, PartialEq)]
pub struct SkeletonPose {
    pub node_local: Vec<[f32; 16]>,
    pub node_world: Vec<[f32; 16]>,
    pub skin_matrices: Vec<[f32; 16]>,
}

/// Skinned position and normal produced in bind-compatible model space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkinnedVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

/// Viewer-independent interface implemented by skeletal animation evaluators.
pub trait AnimationEvaluator {
    fn evaluate_pose(
        &self,
        model: &Model<'_>,
        clip: &AnimationClipData,
        time_sec: f32,
        mode: PlaybackMode,
    ) -> Result<SkeletonPose, AnimationError>;
}

/// Default [`AnimationEvaluator`] matching `Scooby.exe` runtime evaluation.
#[derive(Clone, Copy, Debug, Default)]
pub struct DefaultAnimationEvaluator;

impl AnimationEvaluator for DefaultAnimationEvaluator {
    fn evaluate_pose(
        &self,
        model: &Model<'_>,
        clip: &AnimationClipData,
        time_sec: f32,
        mode: PlaybackMode,
    ) -> Result<SkeletonPose, AnimationError> {
        evaluate_skeleton_pose(model, clip, time_sec, mode)
    }
}

/// Parse full track, keyframe, and `o20` event data for clip `clip_index` from a
/// `RenderModelTemplate`.
pub fn parse_animation_clip(
    resource: &Resource<'_>,
    clip_index: usize,
) -> Result<AnimationClipData, AnimationError> {
    let dir = AnimationClips::parse(resource)?;
    let clip_count = dir.clips().len();
    if clip_index >= clip_count {
        return Err(AnimationError::ClipOutOfBounds { clip_index });
    }
    let descriptor = model_descriptor_payload(resource)?;
    parse_clip_at_index(descriptor, clip_index)
}

/// Parse all embedded animation clips in a `RenderModelTemplate`.
pub fn parse_all_animation_clips(
    resource: &Resource<'_>,
) -> Result<Vec<AnimationClipData>, AnimationError> {
    let dir = AnimationClips::parse(resource)?;
    let clip_count = dir.clips().len();
    if clip_count == 0 {
        return Ok(Vec::new());
    }
    let descriptor = model_descriptor_payload(resource)?;
    (0..clip_count)
        .map(|clip_index| parse_clip_at_index(descriptor, clip_index))
        .collect()
}

fn model_descriptor_payload<'a>(resource: &Resource<'a>) -> Result<&'a [u8], AnimationError> {
    if resource.class != b"RenderModelTemplate" {
        return Err(GraphicsError::WrongClass.into());
    }
    let descriptor = resource
        .chunks()
        .next()
        .ok_or(GraphicsError::MeshDescriptor)?;
    if !matches!(descriptor.tag, 0x101050 | 0x102050) || descriptor.payload.len() < 0x4c {
        return Err(GraphicsError::MeshDescriptor.into());
    }
    Ok(descriptor.payload)
}

fn parse_clip_at_index(
    descriptor: &[u8],
    clip_index: usize,
) -> Result<AnimationClipData, AnimationError> {
    let node_count = usize::from(u16_le(&descriptor[0x06..]));
    let node_hash_count = usize::from(u16_le(&descriptor[0x0c..]));
    let node_hash_off = u32_le(&descriptor[0x2c..]) as usize;
    let node_hashes =
        parse_node_hash_table(descriptor, node_hash_off, node_hash_count, node_count)?;

    let clip_off = u32_le(&descriptor[0x48..]) as usize;
    let clip_start = clip_index
        .checked_mul(56)
        .and_then(|rel| clip_off.checked_add(rel))
        .ok_or(AnimationError::MalformedClipData { offset: clip_off })?;
    let hdr = descriptor
        .get(clip_start..)
        .and_then(|s| s.get(..56))
        .ok_or(AnimationError::MalformedClipData { offset: clip_start })?;

    let hash = u32_le(hdr);
    let track_count = u32_le(&hdr[0x04..]) as usize;
    let duration_sec = f32_le(&hdr[0x08..]);
    if !duration_sec.is_finite() || duration_sec < 0.0 {
        return Err(AnimationError::MalformedClipData {
            offset: clip_start + 0x08,
        });
    }
    let extra_name_count = u32_le(&hdr[0x10..]) as usize;
    let extra_names_rel = u32_le(&hdr[0x14..]) as usize;
    let event_count = usize::from(u16_le(&hdr[0x1a..]));
    let tracks_off = u32_le(&hdr[0x1c..]) as usize;
    let events_off = u32_le(&hdr[0x20..]) as usize;
    let data_off = u32_le(&hdr[0x24..]) as usize;
    let name_bytes = hdr[0x28..0x38].split(|&b| b == 0).next().unwrap_or(&[]);
    let name = std::str::from_utf8(name_bytes)
        .map_err(|_| AnimationError::MalformedClipData {
            offset: clip_start + 0x28,
        })?
        .to_owned();

    if extra_name_count > 0 {
        let names_start =
            clip_start
                .checked_add(extra_names_rel)
                .ok_or(AnimationError::MalformedClipData {
                    offset: clip_start + 0x14,
                })?;
        validate_extra_names(descriptor, names_start, extra_name_count)?;
    }

    let tracks = parse_tracks(descriptor, tracks_off, track_count, data_off, node_hashes)?;
    let events = parse_events(descriptor, events_off, event_count)?;

    Ok(AnimationClipData {
        name,
        hash,
        duration_sec,
        tracks,
        events,
    })
}

fn parse_node_hash_table(
    descriptor: &[u8],
    offset: usize,
    count: usize,
    node_count: usize,
) -> Result<&[[u8; 8]], AnimationError> {
    if count == 0 {
        return Ok(&[]);
    }
    let byte_len = count
        .checked_mul(8)
        .ok_or(AnimationError::MalformedClipData { offset })?;
    let rows = descriptor
        .get(offset..)
        .and_then(|s| s.get(..byte_len))
        .ok_or(AnimationError::MalformedClipData { offset })?
        .as_chunks::<8>()
        .0;
    for row in rows {
        let node_index = u32_le(&row[4..]) as usize;
        if node_index >= node_count {
            return Err(GraphicsError::MeshDescriptor.into());
        }
    }
    Ok(rows)
}

fn lookup_node_index(node_hashes: &[[u8; 8]], node_hash: u32) -> Option<usize> {
    node_hashes
        .iter()
        .find(|row| u32_le(*row) == node_hash)
        .map(|row| u32_le(&row[4..]) as usize)
}

fn validate_extra_names(
    descriptor: &[u8],
    start: usize,
    count: usize,
) -> Result<(), AnimationError> {
    let mut cursor = start;
    for _ in 0..count {
        let tail = descriptor
            .get(cursor..)
            .ok_or(AnimationError::MalformedClipData { offset: cursor })?;
        let len = tail
            .iter()
            .position(|&b| b == 0)
            .ok_or(AnimationError::MalformedClipData { offset: cursor })?;
        cursor += len + 1;
    }
    Ok(())
}

fn parse_tracks(
    descriptor: &[u8],
    tracks_off: usize,
    track_count: usize,
    data_off: usize,
    node_hashes: &[[u8; 8]],
) -> Result<Vec<AnimationTrack>, AnimationError> {
    if track_count == 0 {
        return Ok(Vec::new());
    }
    let track_bytes = track_count
        .checked_mul(16)
        .ok_or(AnimationError::MalformedClipData { offset: tracks_off })?;
    let rows = descriptor
        .get(tracks_off..)
        .and_then(|s| s.get(..track_bytes))
        .ok_or(AnimationError::MalformedClipData { offset: tracks_off })?
        .as_chunks::<16>()
        .0;

    let mut tracks = Vec::with_capacity(track_count);
    for (track_index, row) in rows.iter().enumerate() {
        let node_hash = u32_le(row);
        let key_count = u32_le(&row[0x04..]) as usize;
        let raw_mask = u32_le(&row[0x08..]);
        let channel_mask = TrackChannelMask(raw_mask);
        if !channel_mask.is_supported() {
            return Err(AnimationError::UnsupportedChannelMask {
                track_index,
                mask: raw_mask,
            });
        }
        let keys_off = u32_le(&row[0x0c..]) as usize;
        let keyframes = parse_keyframes(descriptor, keys_off, key_count, data_off, channel_mask)?;
        let node_index = lookup_node_index(node_hashes, node_hash);
        tracks.push(AnimationTrack {
            node_hash,
            node_index,
            channel_mask,
            keyframes,
        });
    }
    Ok(tracks)
}

fn parse_keyframes(
    descriptor: &[u8],
    keys_off: usize,
    key_count: usize,
    data_off: usize,
    channel_mask: TrackChannelMask,
) -> Result<Vec<AnimationKeyframe>, AnimationError> {
    if key_count == 0 {
        return Err(AnimationError::MalformedClipData { offset: keys_off });
    }
    let key_bytes = key_count
        .checked_mul(8)
        .ok_or(AnimationError::MalformedClipData { offset: keys_off })?;
    let rows = descriptor
        .get(keys_off..)
        .and_then(|s| s.get(..key_bytes))
        .ok_or(AnimationError::MalformedClipData { offset: keys_off })?
        .as_chunks::<8>()
        .0;

    let payload_size = channel_mask.keyframe_payload_size();
    let mut keyframes = Vec::with_capacity(key_count);
    let mut prev_time = f32::NEG_INFINITY;

    for (ki, row) in rows.iter().enumerate() {
        let time_sec = f32_le(row);
        if !time_sec.is_finite() || time_sec < prev_time {
            return Err(AnimationError::MalformedClipData {
                offset: keys_off + ki * 8,
            });
        }
        prev_time = time_sec;

        let payload_rel = u32_le(&row[0x04..]) as usize;
        let payload_off =
            data_off
                .checked_add(payload_rel)
                .ok_or(AnimationError::MalformedClipData {
                    offset: keys_off + ki * 8 + 4,
                })?;
        let payload = descriptor
            .get(payload_off..)
            .and_then(|s| s.get(..payload_size))
            .ok_or(AnimationError::MalformedClipData {
                offset: payload_off,
            })?;

        let mut cursor = 0usize;
        // Scooby.exe `0x45e410` decodes channels in bit order: 0x04 (R), 0x02 (T), 0x01 (S), 0x08 (extra).
        let rotation = if channel_mask.has_rotation() {
            let q = [
                f32::from(i16_le(&payload[cursor..])) * Q14_SCALE,
                f32::from(i16_le(&payload[cursor + 2..])) * Q14_SCALE,
                f32::from(i16_le(&payload[cursor + 4..])) * Q14_SCALE,
                f32::from(i16_le(&payload[cursor + 6..])) * Q14_SCALE,
            ];
            cursor += 8;
            Some(q)
        } else {
            None
        };
        let translation = if channel_mask.has_translation() {
            let t = [
                f32_le(&payload[cursor..]),
                f32_le(&payload[cursor + 4..]),
                f32_le(&payload[cursor + 8..]),
            ];
            cursor += 12;
            Some(t)
        } else {
            None
        };
        let scale = if channel_mask.has_scale() {
            let s = f32_le(&payload[cursor..]);
            cursor += 4;
            Some([s, s, s])
        } else {
            None
        };
        let extra_channel = if channel_mask.has_extra() {
            let extra = [
                f32_le(&payload[cursor..]),
                f32_le(&payload[cursor + 4..]),
                f32_le(&payload[cursor + 8..]),
                f32_le(&payload[cursor + 12..]),
            ];
            Some(extra)
        } else {
            None
        };

        keyframes.push(AnimationKeyframe {
            time_sec,
            rotation,
            translation,
            scale,
            extra_channel,
        });
    }

    Ok(keyframes)
}

fn parse_events(
    descriptor: &[u8],
    events_off: usize,
    event_count: usize,
) -> Result<Vec<AnimationEvent>, AnimationError> {
    if event_count == 0 {
        return Ok(Vec::new());
    }
    let event_bytes = event_count
        .checked_mul(8)
        .ok_or(AnimationError::MalformedClipData { offset: events_off })?;
    let rows = descriptor
        .get(events_off..)
        .and_then(|s| s.get(..event_bytes))
        .ok_or(AnimationError::MalformedClipData { offset: events_off })?
        .as_chunks::<8>()
        .0;

    let mut events = Vec::with_capacity(event_count);
    for (ei, row) in rows.iter().enumerate() {
        let time_sec = f32_le(row);
        if !time_sec.is_finite() {
            return Err(AnimationError::MalformedClipData {
                offset: events_off + ei * 8,
            });
        }
        let event_id = u32_le(&row[0x04..]);
        events.push(AnimationEvent { time_sec, event_id });
    }
    Ok(events)
}

/// Wrap or clamp `time_sec` against `duration_sec` matching `Scooby.exe` (`0x45ef20` / `0x45ec30`).
pub fn wrap_clip_time(time_sec: f32, duration_sec: f32, mode: PlaybackMode) -> f32 {
    if !time_sec.is_finite() || !duration_sec.is_finite() || duration_sec <= 0.0 {
        return 0.0;
    }
    match mode {
        PlaybackMode::Loop => time_sec.rem_euclid(duration_sec),
        PlaybackMode::Clamp => time_sec.clamp(0.0, duration_sec),
    }
}

/// Evaluate `clip` at `time_sec` into node local, world, and skinning matrices.
pub fn evaluate_skeleton_pose(
    model: &Model<'_>,
    clip: &AnimationClipData,
    time_sec: f32,
    mode: PlaybackMode,
) -> Result<SkeletonPose, AnimationError> {
    let t = wrap_clip_time(time_sec, clip.duration_sec, mode);
    let mut node_local = model.node_local_matrices().to_vec();

    for track in &clip.tracks {
        if track.keyframes.is_empty() {
            continue;
        }
        let node_idx = track
            .node_index
            .filter(|&idx| idx < node_local.len())
            .or_else(|| model.find_node_by_hash(track.node_hash));
        let Some(node_idx) = node_idx else {
            continue;
        };
        node_local[node_idx] = sample_track_matrix(&track.keyframes, t);
    }

    let node_world = model.resolve_world_matrices(&node_local)?;
    let total_bones: usize = model
        .draws()
        .iter()
        .filter_map(|draw| draw.skin.as_ref().map(|skin| skin.bone_to_node.len()))
        .sum();
    let mut skin_matrices = Vec::with_capacity(total_bones);
    for draw in model.draws() {
        let Some(skin) = &draw.skin else {
            continue;
        };
        for (inv_bind, &node) in skin
            .inverse_bind_matrices
            .iter()
            .zip(skin.bone_to_node.iter())
        {
            skin_matrices.push(mul_row_major(inv_bind, &node_world[usize::from(node)]));
        }
    }

    Ok(SkeletonPose {
        node_local,
        node_world,
        skin_matrices,
    })
}

fn sample_track_matrix(keyframes: &[AnimationKeyframe], time_sec: f32) -> [f32; 16] {
    if keyframes.len() == 1 || time_sec <= keyframes[0].time_sec {
        return keyframe_to_matrix(&keyframes[0], None, 0.0);
    }
    let last_idx = keyframes.len() - 1;
    if time_sec >= keyframes[last_idx].time_sec {
        return keyframe_to_matrix(&keyframes[last_idx], None, 0.0);
    }

    let next_idx = keyframes.partition_point(|k| k.time_sec <= time_sec);
    let prev_idx = next_idx.saturating_sub(1);
    let a = &keyframes[prev_idx];
    let b = &keyframes[next_idx];
    let dt = b.time_sec - a.time_sec;
    let alpha = if dt > 0.0 {
        ((time_sec - a.time_sec) / dt).clamp(0.0, 1.0)
    } else {
        0.0
    };
    keyframe_to_matrix(a, Some(b), alpha)
}

fn keyframe_to_matrix(
    a: &AnimationKeyframe,
    b: Option<&AnimationKeyframe>,
    alpha: f32,
) -> [f32; 16] {
    let mut mat = match (a.rotation, b.and_then(|next| next.rotation)) {
        (Some(qa), Some(qb)) => quat_to_row_major_mat4(nlerp_shortest_arc(qa, qb, alpha)),
        (Some(qa), None) => quat_to_row_major_mat4(qa),
        _ => IDENTITY_MATRIX,
    };

    if let Some(sa) = a.scale {
        let s = match b.and_then(|next| next.scale) {
            Some(sb) => sa[0] + (sb[0] - sa[0]) * alpha,
            None => sa[0],
        };
        for idx in [0, 1, 2, 4, 5, 6, 8, 9, 10] {
            mat[idx] *= s;
        }
    }

    if let Some(ta) = a.translation {
        let t = match b.and_then(|next| next.translation) {
            Some(tb) => [
                ta[0] + (tb[0] - ta[0]) * alpha,
                ta[1] + (tb[1] - ta[1]) * alpha,
                ta[2] + (tb[2] - ta[2]) * alpha,
            ],
            None => ta,
        };
        mat[12] = t[0];
        mat[13] = t[1];
        mat[14] = t[2];
        mat[15] = 1.0;
    }

    mat
}

fn nlerp_shortest_arc(qa: [f32; 4], qb: [f32; 4], alpha: f32) -> [f32; 4] {
    let dot = qa[0] * qb[0] + qa[1] * qb[1] + qa[2] * qb[2] + qa[3] * qb[3];
    let sign = if dot < 0.0 { -1.0 } else { 1.0 };
    [
        qa[0] + (qb[0] * sign - qa[0]) * alpha,
        qa[1] + (qb[1] * sign - qa[1]) * alpha,
        qa[2] + (qb[2] * sign - qa[2]) * alpha,
        qa[3] + (qb[3] * sign - qa[3]) * alpha,
    ]
}

fn quat_to_row_major_mat4(q: [f32; 4]) -> [f32; 16] {
    let norm_sq = q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3];
    if !norm_sq.is_finite() || norm_sq <= 1e-12 {
        return IDENTITY_MATRIX;
    }
    let s = 2.0 / norm_sq;
    let xs = q[0] * s;
    let ys = q[1] * s;
    let zs = q[2] * s;
    let xx = q[0] * xs;
    let xy = q[0] * ys;
    let xz = q[0] * zs;
    let xw = q[3] * xs;
    let yy = q[1] * ys;
    let yz = q[1] * zs;
    let yw = q[3] * ys;
    let zz = q[2] * zs;
    let zw = q[3] * zs;

    [
        1.0 - (yy + zz),
        xy + zw,
        xz - yw,
        0.0,
        xy - zw,
        1.0 - (xx + zz),
        yz + xw,
        0.0,
        xz + yw,
        yz - xw,
        1.0 - (xx + yy),
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
    ]
}

/// Skin a single batch using an evaluated [`SkeletonPose`].
pub fn skin_batch_vertices(
    model: &Model<'_>,
    draw_index: usize,
    batch_index: usize,
    pose: &SkeletonPose,
) -> Result<Vec<SkinnedVertex>, AnimationError> {
    let decoded =
        model.decode_batch_vertices_with_world(draw_index, batch_index, &pose.node_world)?;
    Ok(decoded
        .into_iter()
        .map(|v| SkinnedVertex {
            position: v.position,
            normal: v.normal,
        })
        .collect())
}

fn i16_le(bytes: &[u8]) -> i16 {
    i16::from_le_bytes(bytes[..2].try_into().expect("two-byte field"))
}

fn f32_le(bytes: &[u8]) -> f32 {
    f32::from_le_bytes(bytes[..4].try_into().expect("four-byte field"))
}
