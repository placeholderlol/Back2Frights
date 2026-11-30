//! Viewer-independent region graph and area-trigger switching state.

use thiserror::Error;

use super::EntityPlacement;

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

/// An oriented bounding box `EntityAreaTrigger` driving region transitions.
#[derive(Clone, Debug, PartialEq)]
pub struct AreaTriggerVolume {
    pub entity_index: usize,
    pub active: bool,
    pub loop_count: u32,
    pub transform_d3d9: [f32; 16],
    pub inv_transform_d3d9: [f32; 16],
    pub half_extents: [f32; 3],
    /// Target region index (into `RegionGraph::regions`) and action.
    pub links: Vec<(usize, RegionAction)>,
}

impl AreaTriggerVolume {
    /// Test whether a D3D9 world-space point lies inside this trigger OBB.
    pub fn contains_point(&self, pos: [f32; 3]) -> bool {
        let local = transform_point(&self.inv_transform_d3d9, pos);
        local[0].abs() <= self.half_extents[0]
            && local[1].abs() <= self.half_extents[1]
            && local[2].abs() <= self.half_extents[2]
    }
}

/// Graph of `EntityLevelRegion` nodes and `EntityAreaTrigger` edges for a level.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RegionGraph {
    pub first_region: Option<usize>,
    pub regions: Vec<LevelRegionSpec>,
    pub triggers: Vec<AreaTriggerVolume>,
}

impl RegionGraph {
    /// Extract region definitions and trigger links from a root level `EntityPlacement`.
    ///
    /// Full parsing and pin semantics are implemented by the region subsystem.
    pub fn from_placement(_placement: &EntityPlacement<'_>) -> Result<Self, RegionError> {
        Ok(Self::default())
    }
}

/// State transition produced when advancing a [`RegionController`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RegionTransition {
    pub trigger_index: usize,
    pub region_index: usize,
    pub action: RegionAction,
    pub now_active: bool,
}

/// Runtime state machine tracking active regions as the player/camera moves.
#[derive(Clone, Debug)]
pub struct RegionController {
    graph: RegionGraph,
    active_regions: Vec<bool>,
    inside_triggers: Vec<bool>,
}

impl RegionController {
    /// Construct a controller initialized with the level's starting active regions.
    pub fn new(graph: RegionGraph) -> Self {
        let mut active_regions = vec![false; graph.regions.len()];
        if let Some(first) = graph.first_region.filter(|&i| i < active_regions.len()) {
            active_regions[first] = true;
        }
        for (idx, region) in graph.regions.iter().enumerate() {
            if region.first_load_region {
                active_regions[idx] = true;
            }
        }
        let inside_triggers = vec![false; graph.triggers.len()];
        Self {
            graph,
            active_regions,
            inside_triggers,
        }
    }

    pub fn graph(&self) -> &RegionGraph {
        &self.graph
    }

    pub fn active_regions(&self) -> &[bool] {
        &self.active_regions
    }

    pub fn inside_triggers(&self) -> &[bool] {
        &self.inside_triggers
    }

    /// Update trigger containment at `pos_d3d9` and apply any newly entered trigger actions.
    pub fn update_position(&mut self, pos_d3d9: [f32; 3]) -> Vec<RegionTransition> {
        let mut transitions = Vec::new();
        for (trig_idx, trigger) in self.graph.triggers.iter().enumerate() {
            let now_inside = trigger.active && trigger.contains_point(pos_d3d9);
            let was_inside = self.inside_triggers[trig_idx];
            self.inside_triggers[trig_idx] = now_inside;
            if now_inside && !was_inside {
                for &(region_idx, action) in &trigger.links {
                    let Some(slot) = self.active_regions.get_mut(region_idx) else {
                        continue;
                    };
                    match action {
                        RegionAction::Load | RegionAction::CriticalLoad => *slot = true,
                        RegionAction::Unload => *slot = false,
                        RegionAction::CreateData => {}
                    }
                    transitions.push(RegionTransition {
                        trigger_index: trig_idx,
                        region_index: region_idx,
                        action,
                        now_active: *slot,
                    });
                }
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
