//! Viewer-independent region graph and area-trigger switching state.

use std::collections::HashMap;

use thiserror::Error;

use super::{EntityPlacement, EntityRef, PropertyValue};

const CLASS_AREA_TRIGGER: u32 = 1;
const CLASS_LEVEL_REGION: u32 = 110;
const CLASS_LEVEL: u32 = 111;
const CLASS_LEVEL_SCOOBY: u32 = 125;

/// `EntityAreaTrigger` output pin hash fired on volume entry (`0x527392da`).
pub const PIN_TRIGGER_ENTER: u32 = 0x527392da;
/// `EntityAreaTrigger` output pin hash fired on volume exit (`0xa3c7b04c`).
pub const PIN_TRIGGER_EXIT: u32 = 0xa3c7b04c;
/// `EntityLevel` / `EntityLevelScooby` startup output pin (`0xde8aa9ea`).
pub const PIN_LEVEL_STARTUP: u32 = 0xde8aa9ea;

/// `EntityLevelRegion` input pin hash: request region load (`0x27e8006c`).
pub const PIN_REGION_LOAD: u32 = 0x27e8006c;
/// `EntityLevelRegion` input pin hash: request region unload (`0x3734cd03`).
pub const PIN_REGION_UNLOAD: u32 = 0x3734cd03;
/// `EntityLevelRegion` input pin hash: request critical / blocking region load (`0xbb057743`).
pub const PIN_REGION_CRITICAL_LOAD: u32 = 0xbb057743;
/// `EntityLevelRegion` input pin hash: pre-create client data (`0x0ee5061c`).
pub const PIN_REGION_CREATE_DATA: u32 = 0x0ee5061c;
/// `EntityLevelRegion` input pin hash: increment load ref-count and load (`0xe404d416`).
pub const PIN_REGION_REF_LOAD: u32 = 0xe404d416;
/// `EntityLevelRegion` input pin hash: decrement load ref-count and unload at zero (`0x8f8811c0`).
pub const PIN_REGION_REF_UNLOAD: u32 = 0x8f8811c0;

/// Errors returned while constructing or updating a [`RegionGraph`].
#[derive(Debug, Eq, Error, PartialEq)]
pub enum RegionError {
    #[error("region entity {entity_index} is missing a valid region filename")]
    MissingRegionFilename { entity_index: usize },
    #[error("area trigger entity {entity_index} is missing a valid transform")]
    MissingTriggerTransform { entity_index: usize },
    #[error("area trigger entity {entity_index} has non-invertible transform")]
    SingularTriggerTransform { entity_index: usize },
    #[error("entity placement link references out-of-range entity {entity_index}")]
    InvalidEntityReference { entity_index: u32 },
}

/// Output pin event on an `EntityAreaTrigger`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum TriggerEvent {
    /// Pin `0x527392da` — fired when the tested point or volume enters the trigger OBB.
    Enter,
    /// Pin `0xa3c7b04c` — fired when the tested point or volume exits the trigger OBB.
    Exit,
}

impl TriggerEvent {
    /// Map a serialized `EntityAreaTrigger` output pin hash to a [`TriggerEvent`].
    pub const fn from_pin(pin: u32) -> Option<Self> {
        match pin {
            PIN_TRIGGER_ENTER => Some(Self::Enter),
            PIN_TRIGGER_EXIT => Some(Self::Exit),
            _ => None,
        }
    }

    /// Return the original pin hash for this event.
    pub const fn pin(self) -> u32 {
        match self {
            Self::Enter => PIN_TRIGGER_ENTER,
            Self::Exit => PIN_TRIGGER_EXIT,
        }
    }
}

/// Action sent from an `EntityAreaTrigger` to an `EntityLevelRegion`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum RegionAction {
    /// Pin `0x27e8006c` — request region load.
    Load,
    /// Pin `0x3734cd03` — request region unload.
    Unload,
    /// Pin `0xbb057743` — request critical / blocking region load.
    CriticalLoad,
    /// Pin `0x0ee5061c` — pre-create client data for region.
    CreateData,
    /// Pin `0xe404d416` — increment load ref-count and request load.
    RefCountLoad,
    /// Pin `0x8f8811c0` — decrement load ref-count and unload when it reaches zero.
    RefCountUnload,
}

impl RegionAction {
    /// Map a serialized `EntityLevelRegion` input pin hash to a [`RegionAction`].
    pub const fn from_pin(pin: u32) -> Option<Self> {
        match pin {
            PIN_REGION_LOAD => Some(Self::Load),
            PIN_REGION_UNLOAD => Some(Self::Unload),
            PIN_REGION_CRITICAL_LOAD => Some(Self::CriticalLoad),
            PIN_REGION_CREATE_DATA => Some(Self::CreateData),
            PIN_REGION_REF_LOAD => Some(Self::RefCountLoad),
            PIN_REGION_REF_UNLOAD => Some(Self::RefCountUnload),
            _ => None,
        }
    }

    /// Return the original input pin hash for this action.
    pub const fn pin(self) -> u32 {
        match self {
            Self::Load => PIN_REGION_LOAD,
            Self::Unload => PIN_REGION_UNLOAD,
            Self::CriticalLoad => PIN_REGION_CRITICAL_LOAD,
            Self::CreateData => PIN_REGION_CREATE_DATA,
            Self::RefCountLoad => PIN_REGION_REF_LOAD,
            Self::RefCountUnload => PIN_REGION_REF_UNLOAD,
        }
    }
}

/// Directed link from an `EntityAreaTrigger` event to an `EntityLevelRegion` action.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct TriggerRegionLink {
    pub event: TriggerEvent,
    /// Target region index into [`RegionGraph::regions`].
    pub region_index: usize,
    pub action: RegionAction,
}

/// Authored metadata for a single `EntityLevelRegion` in a root level placement.
#[derive(Clone, Debug, PartialEq)]
pub struct LevelRegionSpec {
    pub entity_index: usize,
    pub filename: String,
    pub placement_set_filename: Option<String>,
    pub create_physics: bool,
    pub can_start_in: bool,
    pub first_load_region: bool,
}

impl LevelRegionSpec {
    /// Return whether `stem` matches this region's `filename` or `placement_set_filename`
    /// (case-insensitive ASCII).
    pub fn matches_stem(&self, stem: &str) -> bool {
        self.filename.eq_ignore_ascii_case(stem)
            || self
                .placement_set_filename
                .as_deref()
                .is_some_and(|p| p.eq_ignore_ascii_case(stem))
    }
}

/// An oriented bounding box `EntityAreaTrigger` driving region transitions.
#[derive(Clone, Debug, PartialEq)]
pub struct AreaTriggerVolume {
    pub entity_index: usize,
    pub active: bool,
    pub loop_count: u32,
    /// `0` = count exits (`m_eLoopCountType == 0`), `1` = count enters (`m_eLoopCountType == 1`).
    pub loop_count_type: u32,
    pub transform_d3d9: [f32; 16],
    pub inv_transform_d3d9: [f32; 16],
    pub half_extents: [f32; 3],
    pub links: Vec<TriggerRegionLink>,
}

impl AreaTriggerVolume {
    /// Test whether a D3D9 world-space point lies inside this trigger OBB.
    pub fn contains_point(&self, pos: [f32; 3]) -> bool {
        let local = transform_point(&self.inv_transform_d3d9, pos);
        local.iter().all(|v| v.is_finite())
            && local[0].abs() <= self.half_extents[0]
            && local[1].abs() <= self.half_extents[1]
            && local[2].abs() <= self.half_extents[2]
    }

    /// Test whether a D3D9 world-space sphere intersects this trigger OBB.
    pub fn intersects_sphere(&self, center: [f32; 3], radius: f32) -> bool {
        if !radius.is_finite() || radius <= 0.0 {
            return self.contains_point(center);
        }
        let local = transform_point(&self.inv_transform_d3d9, center);
        if !local.iter().all(|v| v.is_finite()) {
            return false;
        }
        let m = &self.transform_d3d9;
        let scales = [
            row_length(m[0], m[1], m[2]),
            row_length(m[4], m[5], m[6]),
            row_length(m[8], m[9], m[10]),
        ];
        let mut dist_sq = 0.0_f32;
        for axis in 0..3 {
            let excess = (local[axis].abs() - self.half_extents[axis]).max(0.0) * scales[axis];
            dist_sq += excess * excess;
        }
        dist_sq <= radius * radius
    }

    /// Return the 8 world-space corner vertices of this OBB in D3D9 space.
    ///
    /// Bit `0` selects `±x`, bit `1` selects `±y`, bit `2` selects `±z`.
    pub fn world_corners(&self) -> [[f32; 3]; 8] {
        let [hx, hy, hz] = self.half_extents;
        let mut corners = [[0.0; 3]; 8];
        for (i, corner) in corners.iter_mut().enumerate() {
            let sx = if i & 1 == 0 { -hx } else { hx };
            let sy = if i & 2 == 0 { -hy } else { hy };
            let sz = if i & 4 == 0 { -hz } else { hz };
            *corner = transform_point(&self.transform_d3d9, [sx, sy, sz]);
        }
        corners
    }
}

/// Graph of `EntityLevelRegion` nodes and `EntityAreaTrigger` edges for a level.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RegionGraph {
    pub first_region: Option<usize>,
    /// Additional region indices loaded at level startup via `EntityLevel` pin `0xde8aa9ea`.
    pub startup_regions: Vec<usize>,
    pub regions: Vec<LevelRegionSpec>,
    pub triggers: Vec<AreaTriggerVolume>,
}

impl RegionGraph {
    /// Extract region definitions and trigger links from a root level `EntityPlacement`.
    pub fn from_placement(placement: &EntityPlacement<'_>) -> Result<Self, RegionError> {
        let entities = placement.entities();
        let mut regions = Vec::new();
        let mut region_by_entity = HashMap::new();
        let mut triggers = Vec::new();
        let mut trigger_by_entity = HashMap::new();
        let mut first_region_entity = None;
        let mut level_entities = HashMap::new();

        for entity in entities {
            match entity.class_index {
                CLASS_LEVEL | CLASS_LEVEL_SCOOBY => {
                    level_entities.insert(entity.index, ());
                    for prop in &entity.properties {
                        if prop.owner_class_index == CLASS_LEVEL as i32
                            && prop.member_index == 0
                            && let PropertyValue::EntityRef(EntityRef::Index(target)) = prop.value
                        {
                            let idx = usize::from(target);
                            if idx >= entities.len() {
                                return Err(RegionError::InvalidEntityReference {
                                    entity_index: u32::from(target),
                                });
                            }
                            if first_region_entity.is_none() {
                                first_region_entity = Some(idx);
                            }
                        }
                    }
                }
                CLASS_LEVEL_REGION => {
                    let mut filename: Option<String> = None;
                    let mut placement_set_filename: Option<String> = None;
                    let mut create_physics = true;
                    let mut can_start_in = true;
                    let mut first_load_region = false;
                    for prop in &entity.properties {
                        if prop.owner_class_index != CLASS_LEVEL_REGION as i32 {
                            continue;
                        }
                        match (prop.member_index, &prop.value) {
                            (0, PropertyValue::String(Some(s))) if !s.is_empty() => {
                                filename = Some((*s).to_owned());
                            }
                            (1, PropertyValue::String(Some(s))) if !s.is_empty() => {
                                placement_set_filename = Some((*s).to_owned());
                            }
                            (2, PropertyValue::Bool(b)) => create_physics = *b,
                            (3, PropertyValue::Bool(b)) => can_start_in = *b,
                            (10, PropertyValue::Bool(b)) => first_load_region = *b,
                            _ => {}
                        }
                    }
                    let filename = filename.ok_or(RegionError::MissingRegionFilename {
                        entity_index: entity.index,
                    })?;
                    let region_idx = regions.len();
                    region_by_entity.insert(entity.index, region_idx);
                    regions.push(LevelRegionSpec {
                        entity_index: entity.index,
                        filename,
                        placement_set_filename,
                        create_physics,
                        can_start_in,
                        first_load_region,
                    });
                }
                CLASS_AREA_TRIGGER => {
                    let transform_d3d9 = entity.d3d9_world_transform().ok_or({
                        RegionError::MissingTriggerTransform {
                            entity_index: entity.index,
                        }
                    })?;
                    let inv_transform_d3d9 = invert_row_major_4x4(&transform_d3d9).ok_or(
                        RegionError::SingularTriggerTransform {
                            entity_index: entity.index,
                        },
                    )?;
                    let mut active = true;
                    let mut loop_count = 0;
                    let mut loop_count_type = 0;
                    let mut half_extents = [1.0_f32; 3];
                    for prop in &entity.properties {
                        if prop.owner_class_index != CLASS_AREA_TRIGGER as i32 {
                            continue;
                        }
                        match (prop.member_index, &prop.value) {
                            (0, PropertyValue::Bool(b)) => active = *b,
                            (1, PropertyValue::U32(v)) => loop_count = *v,
                            (2, PropertyValue::Vec4(Some(v))) => {
                                half_extents = [v[0].abs(), v[1].abs(), v[2].abs()];
                            }
                            (4, PropertyValue::Enum(v)) => loop_count_type = *v,
                            _ => {}
                        }
                    }
                    let trig_idx = triggers.len();
                    trigger_by_entity.insert(entity.index, trig_idx);
                    triggers.push(AreaTriggerVolume {
                        entity_index: entity.index,
                        active,
                        loop_count,
                        loop_count_type,
                        transform_d3d9,
                        inv_transform_d3d9,
                        half_extents,
                        links: Vec::new(),
                    });
                }
                _ => {}
            }
        }

        let first_region =
            first_region_entity.and_then(|ent_idx| region_by_entity.get(&ent_idx).copied());
        let mut startup_regions = Vec::new();

        for link in placement.links() {
            let src = link.source_entity as usize;
            let dst = link.target_entity as usize;
            if src >= entities.len() {
                return Err(RegionError::InvalidEntityReference {
                    entity_index: link.source_entity,
                });
            }
            if dst >= entities.len() {
                return Err(RegionError::InvalidEntityReference {
                    entity_index: link.target_entity,
                });
            }
            if let (Some(&trig_idx), Some(&region_idx)) =
                (trigger_by_entity.get(&src), region_by_entity.get(&dst))
                && let (Some(event), Some(action)) = (
                    TriggerEvent::from_pin(link.source_pin),
                    RegionAction::from_pin(link.target_pin),
                )
            {
                triggers[trig_idx].links.push(TriggerRegionLink {
                    event,
                    region_index: region_idx,
                    action,
                });
            } else if level_entities.contains_key(&src)
                && link.source_pin == PIN_LEVEL_STARTUP
                && let Some(&region_idx) = region_by_entity.get(&dst)
                && matches!(
                    RegionAction::from_pin(link.target_pin),
                    Some(
                        RegionAction::Load
                            | RegionAction::CriticalLoad
                            | RegionAction::RefCountLoad
                    )
                )
                && !startup_regions.contains(&region_idx)
            {
                startup_regions.push(region_idx);
            }
        }

        Ok(Self {
            first_region,
            startup_regions,
            regions,
            triggers,
        })
    }

    /// Find the first region matching `stem` (case-insensitive against `filename` or
    /// `placement_set_filename`).
    pub fn find_region_index(&self, stem: &str) -> Option<usize> {
        self.regions.iter().position(|r| r.matches_stem(stem))
    }
}

/// State transition produced when advancing a [`RegionController`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RegionTransition {
    pub trigger_index: usize,
    pub region_index: usize,
    pub event: TriggerEvent,
    pub action: RegionAction,
    pub now_active: bool,
}

/// Runtime state machine tracking active regions as the player or camera moves.
#[derive(Clone, Debug)]
pub struct RegionController {
    graph: RegionGraph,
    active_regions: Vec<bool>,
    region_ref_counts: Vec<u32>,
    inside_triggers: Vec<bool>,
    active_triggers: Vec<bool>,
    remaining_loops: Vec<u32>,
}

impl RegionController {
    /// Construct a controller initialized with the level's starting active regions.
    pub fn new(graph: RegionGraph) -> Self {
        let mut active_regions = vec![false; graph.regions.len()];
        if let Some(first) = graph.first_region.filter(|&i| i < active_regions.len()) {
            active_regions[first] = true;
        }
        for &startup_idx in &graph.startup_regions {
            if let Some(slot) = active_regions.get_mut(startup_idx) {
                *slot = true;
            }
        }
        for (idx, region) in graph.regions.iter().enumerate() {
            if region.first_load_region {
                active_regions[idx] = true;
            }
        }
        let region_ref_counts = vec![0; graph.regions.len()];
        let inside_triggers = vec![false; graph.triggers.len()];
        let active_triggers = graph.triggers.iter().map(|t| t.active).collect();
        let remaining_loops = graph.triggers.iter().map(|t| t.loop_count).collect();
        Self {
            graph,
            active_regions,
            region_ref_counts,
            inside_triggers,
            active_triggers,
            remaining_loops,
        }
    }

    pub fn graph(&self) -> &RegionGraph {
        &self.graph
    }

    pub fn active_regions(&self) -> &[bool] {
        &self.active_regions
    }

    pub fn region_ref_counts(&self) -> &[u32] {
        &self.region_ref_counts
    }

    pub fn inside_triggers(&self) -> &[bool] {
        &self.inside_triggers
    }

    pub fn active_triggers(&self) -> &[bool] {
        &self.active_triggers
    }

    pub fn remaining_loops(&self) -> &[u32] {
        &self.remaining_loops
    }

    /// Update trigger containment at `pos_d3d9` and apply any newly entered or exited trigger actions.
    pub fn update_position(&mut self, pos_d3d9: [f32; 3]) -> Vec<RegionTransition> {
        self.update_with(|trigger| trigger.contains_point(pos_d3d9))
    }

    /// Update trigger containment for a world-space sphere `(center_d3d9, radius)` and apply transitions.
    pub fn update_sphere(&mut self, center_d3d9: [f32; 3], radius: f32) -> Vec<RegionTransition> {
        self.update_with(|trigger| trigger.intersects_sphere(center_d3d9, radius))
    }

    fn update_with<F>(&mut self, mut predicate: F) -> Vec<RegionTransition>
    where
        F: FnMut(&AreaTriggerVolume) -> bool,
    {
        let mut transitions = Vec::new();
        for (trig_idx, trigger) in self.graph.triggers.iter().enumerate() {
            if !self.active_triggers[trig_idx] {
                self.inside_triggers[trig_idx] = false;
                continue;
            }
            let now_inside = predicate(trigger);
            let was_inside = self.inside_triggers[trig_idx];
            self.inside_triggers[trig_idx] = now_inside;
            let event = match (was_inside, now_inside) {
                (false, true) => Some(TriggerEvent::Enter),
                (true, false) => Some(TriggerEvent::Exit),
                _ => None,
            };
            let Some(event) = event else {
                continue;
            };

            if trigger.loop_count > 0 {
                let counts_this_event = (event == TriggerEvent::Enter
                    && trigger.loop_count_type == 1)
                    || (event == TriggerEvent::Exit && trigger.loop_count_type == 0);
                if counts_this_event && self.remaining_loops[trig_idx] > 0 {
                    self.remaining_loops[trig_idx] -= 1;
                    if self.remaining_loops[trig_idx] == 0 {
                        self.active_triggers[trig_idx] = false;
                    }
                }
            }

            for link in &trigger.links {
                if link.event != event {
                    continue;
                }
                let Some(slot) = self.active_regions.get_mut(link.region_index) else {
                    continue;
                };
                match link.action {
                    RegionAction::Load | RegionAction::CriticalLoad => *slot = true,
                    RegionAction::Unload => *slot = false,
                    RegionAction::RefCountLoad => {
                        self.region_ref_counts[link.region_index] =
                            self.region_ref_counts[link.region_index].saturating_add(1);
                        *slot = true;
                    }
                    RegionAction::RefCountUnload => {
                        let count = &mut self.region_ref_counts[link.region_index];
                        if *count > 0 {
                            *count -= 1;
                        }
                        if *count == 0 {
                            *slot = false;
                        }
                    }
                    RegionAction::CreateData => {}
                }
                transitions.push(RegionTransition {
                    trigger_index: trig_idx,
                    region_index: link.region_index,
                    event,
                    action: link.action,
                    now_active: *slot,
                });
            }
        }
        transitions
    }
}

fn transform_point(m: &[f32; 16], p: [f32; 3]) -> [f32; 3] {
    [
        p[0] * m[0] + p[1] * m[4] + p[2] * m[8] + m[12],
        p[0] * m[1] + p[1] * m[5] + p[2] * m[9] + m[13],
        p[0] * m[2] + p[1] * m[6] + p[2] * m[10] + m[14],
    ]
}

fn row_length(x: f32, y: f32, z: f32) -> f32 {
    (x * x + y * y + z * z).sqrt()
}

fn invert_row_major_4x4(m: &[f32; 16]) -> Option<[f32; 16]> {
    let s0 = m[0] * m[5] - m[4] * m[1];
    let s1 = m[0] * m[6] - m[4] * m[2];
    let s2 = m[0] * m[7] - m[4] * m[3];
    let s3 = m[1] * m[6] - m[5] * m[2];
    let s4 = m[1] * m[7] - m[5] * m[3];
    let s5 = m[2] * m[7] - m[6] * m[3];

    let c5 = m[10] * m[15] - m[14] * m[11];
    let c4 = m[9] * m[15] - m[13] * m[11];
    let c3 = m[9] * m[14] - m[13] * m[10];
    let c2 = m[8] * m[15] - m[12] * m[11];
    let c1 = m[8] * m[14] - m[12] * m[10];
    let c0 = m[8] * m[13] - m[12] * m[9];

    let det = s0 * c5 - s1 * c4 + s2 * c3 + s3 * c2 - s4 * c1 + s5 * c0;
    if !det.is_finite() || det.abs() <= 1e-12 {
        return None;
    }
    let inv_det = det.recip();
    let out = [
        (m[5] * c5 - m[6] * c4 + m[7] * c3) * inv_det,
        (-m[1] * c5 + m[2] * c4 - m[3] * c3) * inv_det,
        (m[13] * s5 - m[14] * s4 + m[15] * s3) * inv_det,
        (-m[9] * s5 + m[10] * s4 - m[11] * s3) * inv_det,
        (-m[4] * c5 + m[6] * c2 - m[7] * c1) * inv_det,
        (m[0] * c5 - m[2] * c2 + m[3] * c1) * inv_det,
        (-m[12] * s5 + m[14] * s2 - m[15] * s1) * inv_det,
        (m[8] * s5 - m[10] * s2 + m[11] * s1) * inv_det,
        (m[4] * c4 - m[5] * c2 + m[7] * c0) * inv_det,
        (-m[0] * c4 + m[1] * c2 - m[3] * c0) * inv_det,
        (m[12] * s4 - m[13] * s2 + m[15] * s0) * inv_det,
        (-m[8] * s4 + m[9] * s2 - m[11] * s0) * inv_det,
        (-m[4] * c3 + m[5] * c1 - m[6] * c0) * inv_det,
        (m[0] * c3 - m[1] * c1 + m[2] * c0) * inv_det,
        (-m[12] * s3 + m[13] * s1 - m[14] * s0) * inv_det,
        (m[8] * s3 - m[9] * s1 + m[10] * s0) * inv_det,
    ];
    out.iter().all(|v| v.is_finite()).then_some(out)
}
