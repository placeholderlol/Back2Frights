use thiserror::Error;

use super::{
    Resource, has_suffix_ignore_ascii_case, strip_prefix_ignore_ascii_case,
    strip_suffix_ignore_ascii_case, u32_le,
};

const HEADER_SIZE: usize = 60;
const ENTITY_RECORD_SIZE: usize = 12;
const LINK_RECORD_SIZE: usize = 32;
const PROPERTY_RECORD_SIZE: usize = 20;
const SUB_PROP_ENTRY_SIZE: usize = 8;
const MATRIX_SIZE: usize = 64;
const MAX_SUB_PROP_DEPTH: usize = 8;

const RELOCATION_TAG: u32 = 0x040002;
const SUPPORTED_TAGS: [u32; 4] = [0x041009, 0x042009, 0x101009, 0x102009];

/// Errors produced while parsing an `EntityPlacement` hunk resource.
#[derive(Debug, Eq, Error, PartialEq)]
pub enum PlacementError {
    #[error("resource has the wrong class")]
    WrongClass,
    #[error("unsupported or incomplete EntityPlacement chunk")]
    InvalidChunk,
    #[error("invalid EntityPlacement header or table bounds")]
    InvalidHeader,
    #[error("invalid entity property list at offset {offset}")]
    InvalidPropertyList { offset: usize },
    #[error("entity property recursion depth exceeded {limit}")]
    RecursionDepthExceeded { limit: usize },
    #[error("invalid property string or UTF-8 at offset {offset}")]
    InvalidString { offset: usize },
    #[error("invalid property vector or matrix value at offset {offset}")]
    InvalidValueOffset { offset: usize },
}

/// Target of a property with `prop_type == 2`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntityRef {
    Index(u16),
    SelfRef,
    None,
}

/// Decoded value of a reflected entity property in `EntityPlacement`.
#[derive(Clone, Debug, PartialEq)]
pub enum PropertyValue<'a> {
    SubProperties {
        extra: u32,
        properties: Vec<EntityProperty<'a>>,
    },
    EntityRef(EntityRef),
    Transform([f32; 16]),
    Bool(bool),
    U32(u32),
    I32(i32),
    F32(f32),
    Vec2(Option<[f32; 2]>),
    Vec3(Option<[f32; 3]>),
    Vec4(Option<[f32; 4]>),
    String(Option<&'a str>),
    HashOrU32(u32),
    Enum(u32),
    StringPair(Option<&'a str>, Option<&'a str>),
    Unknown {
        prop_type: u32,
        raw_value: u32,
    },
}

/// A single 20-byte property entry attached to an entity or nested property list.
#[derive(Clone, Debug, PartialEq)]
pub struct EntityProperty<'a> {
    pub name_offset: i32,
    pub prop_type: u32,
    pub owner_class_index: i32,
    pub member_index: i32,
    pub value: PropertyValue<'a>,
}

/// A 32-byte link connecting an output event pin on `source_entity` to an input action pin on `target_entity`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EntityLink {
    pub source_entity: u32,
    pub source_pin: u32,
    pub target_entity: u32,
    pub target_pin: u32,
    pub raw: [u32; 8],
}

/// A placed entity instance inside an [`EntityPlacement`] resource.
#[derive(Clone, Debug, PartialEq)]
pub struct EntityRecord<'a> {
    pub index: usize,
    pub class_index: u32,
    pub name_index: u32,
    pub name: Option<&'a str>,
    pub properties: Vec<EntityProperty<'a>>,
}

/// Convert a row-major right-handed `EntityPlacement` matrix `M` into Direct3D 9
/// left-handed `RenderModelTemplate` world space via X-axis conjugation `S * M * S`
/// (`S = diag(-1, 1, 1, 1)`).
pub fn placement_matrix_to_d3d9(m: [f32; 16]) -> [f32; 16] {
    [
        m[0], -m[1], -m[2], -m[3], //
        -m[4], m[5], m[6], m[7], //
        -m[8], m[9], m[10], m[11], //
        -m[12], m[13], m[14], m[15], //
    ]
}

impl<'a> EntityRecord<'a> {
    /// Return the entity's raw row-major 4x4 world transform matrix, if present.
    pub fn world_transform(&self) -> Option<[f32; 16]> {
        find_transform(&self.properties)
    }

    /// Return the entity's world transform converted into D3D9 left-handed model space
    /// via [`placement_matrix_to_d3d9`].
    pub fn d3d9_world_transform(&self) -> Option<[f32; 16]> {
        self.world_transform().map(placement_matrix_to_d3d9)
    }

    /// Return all referenced `.scene` model stems in property traversal order.
    ///
    /// Matches `StringPair(Some(a), Some(b))` where one side equals `"Model"`
    /// (case-insensitive) and the other ends with `.scene` (case-insensitive),
    /// as well as `String(Some(s))` ending with `.scene` (case-insensitive).
    /// Optional `models|` prefixes and `.scene` suffixes are stripped.
    pub fn model_stems(&self) -> Vec<&'a str> {
        let mut stems = Vec::new();
        collect_model_stems(&self.properties, &mut stems);
        stems
    }

    /// Return the primary `.scene` model stem for this entity.
    ///
    /// Prefers the first stem in [`Self::model_stems`] that does not end with
    /// `"Parts"` (case-insensitive, since `EntityDestructible` lists `*Parts.scene`
    /// before the intact model), falling back to the first stem.
    pub fn primary_model_stem(&self) -> Option<&'a str> {
        prefer_intact_stem(self.model_stems())
    }

    /// Return all referenced `ClankBodyTemplate` stems in property traversal order.
    ///
    /// Matches `StringPair(Some(a), Some(b))` where one side equals `"ClankBodyTemplate"`
    /// (case-insensitive) and the other ends with `.scenecol` or `.scene` (case-insensitive),
    /// as well as `String(Some(s))` ending with `.scenecol` (case-insensitive).
    /// Optional `models|` prefixes and `.scenecol`/`.scene` suffixes are stripped.
    pub fn clank_body_stems(&self) -> Vec<&'a str> {
        let mut stems = Vec::new();
        collect_clank_body_stems(&self.properties, &mut stems);
        stems
    }

    /// Return the primary `ClankBodyTemplate` stem for this entity.
    ///
    /// Prefers the first stem in [`Self::clank_body_stems`] that does not end with
    /// `"Parts"` (case-insensitive), falling back to the first stem.
    pub fn primary_clank_body_stem(&self) -> Option<&'a str> {
        prefer_intact_stem(self.clank_body_stems())
    }

    /// Return all non-empty `PropertyValue::String(Some(s))` values on this entity.
    pub fn string_values(&self) -> Vec<&'a str> {
        let mut values = Vec::new();
        collect_strings(&self.properties, &mut values);
        values
    }
}

/// Parsed `EntityPlacement` resource from a PC `.hnk` container.
#[derive(Clone, Debug, PartialEq)]
pub struct EntityPlacement<'a> {
    tag: u32,
    has_relocation_chunk: bool,
    entities: Vec<EntityRecord<'a>>,
    links: Vec<EntityLink>,
}

impl<'a> EntityPlacement<'a> {
    /// Parse an `EntityPlacement` resource.
    pub fn parse(resource: &Resource<'a>) -> Result<Self, PlacementError> {
        if resource.class != b"EntityPlacement" {
            return Err(PlacementError::WrongClass);
        }

        let mut chunks = resource.chunks();
        let primary = chunks.next().ok_or(PlacementError::InvalidChunk)?;
        if !SUPPORTED_TAGS.contains(&primary.tag) {
            return Err(PlacementError::InvalidChunk);
        }
        let has_relocation_chunk = match chunks.next() {
            Some(chunk) => {
                if chunk.tag != RELOCATION_TAG || chunks.next().is_some() {
                    return Err(PlacementError::InvalidChunk);
                }
                true
            }
            None => false,
        };

        let data = primary.payload;
        let header = PlacementHeader::parse(data)?;
        let entities = parse_entities(data, &header)?;
        let links = parse_links(data, &header)?;

        Ok(Self {
            tag: primary.tag,
            has_relocation_chunk,
            entities,
            links,
        })
    }

    /// First-child chunk tag (`0x041009`, `0x042009`, `0x101009`, or `0x102009`).
    pub fn tag(&self) -> u32 {
        self.tag
    }

    /// Whether a trailing `0x040002` relocation chunk was present.
    pub fn has_relocation_chunk(&self) -> bool {
        self.has_relocation_chunk
    }

    /// Placed entities in table order.
    pub fn entities(&self) -> &[EntityRecord<'a>] {
        &self.entities
    }

    /// Inter-entity event/action links in table order.
    pub fn links(&self) -> &[EntityLink] {
        &self.links
    }
}

struct PlacementHeader<'a> {
    entity_count: usize,
    entities_offset: usize,
    link_count: usize,
    links_offset: usize,
    entity_name_offsets_offset: usize,
    entity_names: &'a [u8],
    matrices_offset: usize,
    vec2_offset: usize,
    vec3_offset: usize,
    vec4_offset: usize,
    sub_props_offset: usize,
    prop_strings: &'a [u8],
    prop_strings_offset: usize,
}

impl<'a> PlacementHeader<'a> {
    fn parse(data: &'a [u8]) -> Result<Self, PlacementError> {
        if data.len() < HEADER_SIZE {
            return Err(PlacementError::InvalidHeader);
        }
        let entity_count = u32_le(&data[0x00..]) as usize;
        let entities_offset = u32_le(&data[0x04..]) as usize;
        let link_count = u32_le(&data[0x08..]) as usize;
        let links_offset = u32_le(&data[0x0c..]) as usize;
        let entity_name_offsets_offset = u32_le(&data[0x10..]) as usize;
        let entity_names_offset = u32_le(&data[0x14..]) as usize;
        let entity_names_size = u32_le(&data[0x18..]) as usize;
        let matrices_offset = u32_le(&data[0x1c..]) as usize;
        let vec2_offset = u32_le(&data[0x20..]) as usize;
        let vec3_offset = u32_le(&data[0x24..]) as usize;
        let vec4_offset = u32_le(&data[0x28..]) as usize;
        let sub_props_offset = u32_le(&data[0x30..]) as usize;
        let prop_strings_offset = u32_le(&data[0x34..]) as usize;
        let prop_strings_size = u32_le(&data[0x38..]) as usize;

        if entity_count > 0 {
            check_table(data, entities_offset, entity_count, ENTITY_RECORD_SIZE)?;
            if entity_name_offsets_offset != 0 {
                check_table(data, entity_name_offsets_offset, entity_count, 4)?;
            }
        }
        if link_count > 0 {
            check_table(data, links_offset, link_count, LINK_RECORD_SIZE)?;
        }
        let entity_names = slice_table(
            data,
            entity_names_offset,
            entity_names_size,
            PlacementError::InvalidHeader,
        )?;
        let prop_strings = slice_table(
            data,
            prop_strings_offset,
            prop_strings_size,
            PlacementError::InvalidHeader,
        )?;

        Ok(Self {
            entity_count,
            entities_offset,
            link_count,
            links_offset,
            entity_name_offsets_offset,
            entity_names,
            matrices_offset,
            vec2_offset,
            vec3_offset,
            vec4_offset,
            sub_props_offset,
            prop_strings,
            prop_strings_offset,
        })
    }
}

fn check_table(
    data: &[u8],
    offset: usize,
    count: usize,
    stride: usize,
) -> Result<(), PlacementError> {
    let len = count
        .checked_mul(stride)
        .ok_or(PlacementError::InvalidHeader)?;
    let end = offset
        .checked_add(len)
        .ok_or(PlacementError::InvalidHeader)?;
    if end > data.len() {
        return Err(PlacementError::InvalidHeader);
    }
    Ok(())
}

fn slice_table(
    data: &[u8],
    offset: usize,
    size: usize,
    err: PlacementError,
) -> Result<&[u8], PlacementError> {
    if size == 0 {
        return Ok(&[]);
    }
    let end = offset
        .checked_add(size)
        .ok_or(PlacementError::InvalidHeader)?;
    data.get(offset..end).ok_or(err)
}

fn parse_entities<'a>(
    data: &'a [u8],
    header: &PlacementHeader<'a>,
) -> Result<Vec<EntityRecord<'a>>, PlacementError> {
    let mut entities = Vec::with_capacity(header.entity_count);
    for index in 0..header.entity_count {
        let off = header.entities_offset + index * ENTITY_RECORD_SIZE;
        let rec = &data[off..off + ENTITY_RECORD_SIZE];
        let class_index = u32_le(&rec[0x00..]);
        let name_index = u32_le(&rec[0x04..]);
        let prop_list_offset = u32_le(&rec[0x08..]) as usize;

        let name = if header.entity_name_offsets_offset != 0
            && (name_index as usize) < header.entity_count
        {
            let name_off_pos = header.entity_name_offsets_offset + (name_index as usize) * 4;
            let rel_off = u32_le(&data[name_off_pos..]) as usize;
            Some(read_c_str(header.entity_names, rel_off, rel_off)?)
        } else {
            None
        };

        let properties = if prop_list_offset == 0 {
            Vec::new()
        } else {
            parse_property_list(data, header, prop_list_offset, 0)?
        };

        entities.push(EntityRecord {
            index,
            class_index,
            name_index,
            name,
            properties,
        });
    }
    Ok(entities)
}

fn parse_property_list<'a>(
    data: &'a [u8],
    header: &PlacementHeader<'a>,
    prop_list_offset: usize,
    depth: usize,
) -> Result<Vec<EntityProperty<'a>>, PlacementError> {
    if depth > MAX_SUB_PROP_DEPTH {
        return Err(PlacementError::RecursionDepthExceeded {
            limit: MAX_SUB_PROP_DEPTH,
        });
    }
    let list_hdr = data
        .get(prop_list_offset..)
        .and_then(|s| s.get(..8))
        .ok_or(PlacementError::InvalidPropertyList {
            offset: prop_list_offset,
        })?;
    let prop_count = u32_le(&list_hdr[0x00..]) as usize;
    let props_offset = u32_le(&list_hdr[0x04..]) as usize;
    if prop_count == 0 {
        return Ok(Vec::new());
    }
    let byte_len = prop_count.checked_mul(PROPERTY_RECORD_SIZE).ok_or(
        PlacementError::InvalidPropertyList {
            offset: prop_list_offset,
        },
    )?;
    let prop_bytes = data
        .get(props_offset..)
        .and_then(|s| s.get(..byte_len))
        .ok_or(PlacementError::InvalidPropertyList {
            offset: props_offset,
        })?;

    let mut out = Vec::with_capacity(prop_count);
    for rec in prop_bytes.as_chunks::<PROPERTY_RECORD_SIZE>().0 {
        let name_offset = i32_le(&rec[0x00..]);
        let prop_type = u32_le(&rec[0x04..]);
        let raw_value = u32_le(&rec[0x08..]);
        let owner_class_index = i32_le(&rec[0x0c..]);
        let member_index = i32_le(&rec[0x10..]);
        let value = parse_property_value(data, header, prop_type, raw_value, depth)?;
        out.push(EntityProperty {
            name_offset,
            prop_type,
            owner_class_index,
            member_index,
            value,
        });
    }
    Ok(out)
}

fn parse_property_value<'a>(
    data: &'a [u8],
    header: &PlacementHeader<'a>,
    prop_type: u32,
    raw_value: u32,
    depth: usize,
) -> Result<PropertyValue<'a>, PlacementError> {
    match prop_type {
        1 => {
            if header.sub_props_offset == 0 {
                return Err(PlacementError::InvalidValueOffset { offset: 0 });
            }
            let entry_off = (raw_value as usize)
                .checked_mul(SUB_PROP_ENTRY_SIZE)
                .and_then(|rel| header.sub_props_offset.checked_add(rel))
                .ok_or(PlacementError::InvalidValueOffset {
                    offset: header.sub_props_offset,
                })?;
            let entry = data
                .get(entry_off..)
                .and_then(|s| s.get(..SUB_PROP_ENTRY_SIZE))
                .ok_or(PlacementError::InvalidValueOffset { offset: entry_off })?;
            let sub_list_off = u32_le(&entry[0x00..]) as usize;
            let extra = u32_le(&entry[0x04..]);
            let properties = if sub_list_off == 0 {
                Vec::new()
            } else {
                parse_property_list(data, header, sub_list_off, depth + 1)?
            };
            Ok(PropertyValue::SubProperties { extra, properties })
        }
        2 => {
            let v = raw_value as u16 as i16;
            let r = if v >= 0 {
                EntityRef::Index(v as u16)
            } else if v == -2 {
                EntityRef::SelfRef
            } else {
                EntityRef::None
            };
            Ok(PropertyValue::EntityRef(r))
        }
        3 => {
            if header.matrices_offset == 0 {
                return Err(PlacementError::InvalidValueOffset { offset: 0 });
            }
            let mat_off = (raw_value as usize)
                .checked_mul(MATRIX_SIZE)
                .and_then(|rel| header.matrices_offset.checked_add(rel))
                .ok_or(PlacementError::InvalidValueOffset {
                    offset: header.matrices_offset,
                })?;
            let bytes = data
                .get(mat_off..)
                .and_then(|s| s.get(..MATRIX_SIZE))
                .ok_or(PlacementError::InvalidValueOffset { offset: mat_off })?;
            let mut mat = [0.0_f32; 16];
            for (dst, chunk) in mat.iter_mut().zip(bytes.as_chunks::<4>().0) {
                *dst = f32::from_le_bytes(*chunk);
            }
            Ok(PropertyValue::Transform(mat))
        }
        4 => Ok(PropertyValue::Bool(raw_value != 0)),
        5 => Ok(PropertyValue::U32(raw_value)),
        6 => Ok(PropertyValue::I32(raw_value as i32)),
        7 => Ok(PropertyValue::F32(f32::from_bits(raw_value))),
        8 => Ok(PropertyValue::Vec2(read_opt_vec::<2>(
            data,
            header.vec2_offset,
            raw_value as i32,
        )?)),
        9 => Ok(PropertyValue::Vec3(read_opt_vec::<3>(
            data,
            header.vec3_offset,
            raw_value as i32,
        )?)),
        10 => Ok(PropertyValue::Vec4(read_opt_vec::<4>(
            data,
            header.vec4_offset,
            raw_value as i32,
        )?)),
        11 => {
            let rel = raw_value as i32;
            if rel < 0 {
                Ok(PropertyValue::String(None))
            } else {
                let rel_usize = rel as usize;
                let s = read_c_str(
                    header.prop_strings,
                    rel_usize,
                    header.prop_strings_offset.saturating_add(rel_usize),
                )?;
                Ok(PropertyValue::String(Some(s)))
            }
        }
        12..=14 => Ok(PropertyValue::HashOrU32(raw_value)),
        15 | 16 => Ok(PropertyValue::Enum(raw_value)),
        17 => {
            let lo = raw_value as u16 as i16;
            let hi = (raw_value >> 16) as u16 as i16;
            let first = read_opt_prop_str(header, lo)?;
            let second = read_opt_prop_str(header, hi)?;
            Ok(PropertyValue::StringPair(first, second))
        }
        _ => Ok(PropertyValue::Unknown {
            prop_type,
            raw_value,
        }),
    }
}

fn read_opt_vec<const N: usize>(
    data: &[u8],
    table_offset: usize,
    rel: i32,
) -> Result<Option<[f32; N]>, PlacementError> {
    if rel < 0 || table_offset == 0 {
        return Ok(None);
    }
    let offset =
        table_offset
            .checked_add(rel as usize)
            .ok_or(PlacementError::InvalidValueOffset {
                offset: table_offset,
            })?;
    let bytes = data
        .get(offset..)
        .and_then(|s| s.get(..N * 4))
        .ok_or(PlacementError::InvalidValueOffset { offset })?;
    let mut out = [0.0_f32; N];
    for (dst, chunk) in out.iter_mut().zip(bytes.as_chunks::<4>().0) {
        *dst = f32::from_le_bytes(*chunk);
    }
    Ok(Some(out))
}

fn read_opt_prop_str<'a>(
    header: &PlacementHeader<'a>,
    rel: i16,
) -> Result<Option<&'a str>, PlacementError> {
    if rel < 0 {
        return Ok(None);
    }
    let rel_usize = rel as usize;
    let s = read_c_str(
        header.prop_strings,
        rel_usize,
        header.prop_strings_offset.saturating_add(rel_usize),
    )?;
    Ok(Some(s))
}

fn read_c_str(
    table: &[u8],
    rel_offset: usize,
    error_offset: usize,
) -> Result<&str, PlacementError> {
    let tail = table
        .get(rel_offset..)
        .ok_or(PlacementError::InvalidString {
            offset: error_offset,
        })?;
    let len = tail
        .iter()
        .position(|&b| b == 0)
        .ok_or(PlacementError::InvalidString {
            offset: error_offset,
        })?;
    std::str::from_utf8(&tail[..len]).map_err(|_| PlacementError::InvalidString {
        offset: error_offset,
    })
}

fn parse_links(
    data: &[u8],
    header: &PlacementHeader<'_>,
) -> Result<Vec<EntityLink>, PlacementError> {
    let mut links = Vec::with_capacity(header.link_count);
    for i in 0..header.link_count {
        let off = header.links_offset + i * LINK_RECORD_SIZE;
        let rec = &data[off..off + LINK_RECORD_SIZE];
        let mut raw = [0_u32; 8];
        for (dst, chunk) in raw.iter_mut().zip(rec.as_chunks::<4>().0) {
            *dst = u32::from_le_bytes(*chunk);
        }
        links.push(EntityLink {
            source_entity: raw[0],
            source_pin: raw[2],
            target_entity: raw[4],
            target_pin: raw[6],
            raw,
        });
    }
    Ok(links)
}

fn find_transform(properties: &[EntityProperty<'_>]) -> Option<[f32; 16]> {
    for prop in properties {
        match &prop.value {
            PropertyValue::Transform(m) => return Some(*m),
            PropertyValue::SubProperties { properties, .. } => {
                if let Some(m) = find_transform(properties) {
                    return Some(m);
                }
            }
            _ => {}
        }
    }
    None
}

fn prefer_intact_stem<'a>(stems: Vec<&'a str>) -> Option<&'a str> {
    stems
        .iter()
        .copied()
        .find(|stem| !has_suffix_ignore_ascii_case(stem, "Parts"))
        .or_else(|| stems.into_iter().next())
}

fn collect_keyed_stems<'a>(
    properties: &[EntityProperty<'a>],
    pair_key: &str,
    extract_pair: fn(&str) -> Option<&str>,
    extract_str: fn(&str) -> Option<&str>,
    out: &mut Vec<&'a str>,
) {
    for prop in properties {
        match &prop.value {
            PropertyValue::StringPair(Some(a), Some(b)) => {
                if a.eq_ignore_ascii_case(pair_key)
                    && let Some(stem) = extract_pair(b)
                {
                    out.push(stem);
                } else if b.eq_ignore_ascii_case(pair_key)
                    && let Some(stem) = extract_pair(a)
                {
                    out.push(stem);
                }
            }
            PropertyValue::String(Some(s)) => {
                if let Some(stem) = extract_str(s) {
                    out.push(stem);
                }
            }
            PropertyValue::SubProperties { properties, .. } => {
                collect_keyed_stems(properties, pair_key, extract_pair, extract_str, out);
            }
            _ => {}
        }
    }
}

fn collect_model_stems<'a>(properties: &[EntityProperty<'a>], out: &mut Vec<&'a str>) {
    collect_keyed_stems(
        properties,
        "Model",
        extract_scene_stem,
        extract_scene_stem,
        out,
    );
}

fn collect_clank_body_stems<'a>(properties: &[EntityProperty<'a>], out: &mut Vec<&'a str>) {
    collect_keyed_stems(
        properties,
        "ClankBodyTemplate",
        extract_clank_pair_stem,
        extract_scenecol_stem,
        out,
    );
}

fn strip_models_prefix(value: &str) -> &str {
    strip_prefix_ignore_ascii_case(value, "models|").unwrap_or(value)
}

fn extract_scene_stem(value: &str) -> Option<&str> {
    let without_ext = strip_suffix_ignore_ascii_case(value, ".scene")?;
    Some(strip_models_prefix(without_ext))
}

fn extract_scenecol_stem(value: &str) -> Option<&str> {
    let without_ext = strip_suffix_ignore_ascii_case(value, ".scenecol")?;
    Some(strip_models_prefix(without_ext))
}

fn extract_clank_pair_stem(value: &str) -> Option<&str> {
    extract_scenecol_stem(value).or_else(|| extract_scene_stem(value))
}

fn collect_strings<'a>(properties: &[EntityProperty<'a>], out: &mut Vec<&'a str>) {
    for prop in properties {
        match &prop.value {
            PropertyValue::String(Some(s)) => out.push(s),
            PropertyValue::SubProperties { properties, .. } => collect_strings(properties, out),
            _ => {}
        }
    }
}

fn i32_le(bytes: &[u8]) -> i32 {
    i32::from_le_bytes(bytes[..4].try_into().expect("four-byte field"))
}
