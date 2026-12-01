//! Viewer-side active-region filtering, trigger tracking, and debug wireframe geometry.

use back2frights_packfile::assets::{
    AreaTriggerVolume, RegionAction, RegionController, RegionGraph, RegionTransition,
};

use crate::{
    ViewerError,
    scene::{GpuVertex, SceneData},
};

const OBB_EDGES: [(usize, usize); 12] = [
    (0, 1),
    (2, 3),
    (4, 5),
    (6, 7),
    (0, 2),
    (1, 3),
    (4, 6),
    (5, 7),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
];

/// Viewer options controlling regional visibility and trigger debug visualization.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RegionRenderOptions {
    /// Evaluate `EntityAreaTrigger` volumes dynamically from the camera position.
    pub trigger_regions: bool,
    /// Explicit region names or zero-based indices to keep visible alongside root geometry.
    pub explicit_regions: Vec<String>,
    /// Render color-coded `EntityAreaTrigger` OBB wireframes.
    pub show_triggers: bool,
}

/// Active-region visibility state for a loaded [`SceneData`].
#[derive(Clone, Debug, Default)]
pub enum RegionVisibility {
    /// All loaded batches are visible (default `--level` / `--all-regions`).
    #[default]
    All,
    /// Only root (`region_index == None`) and selected region indices are visible.
    Explicit(Vec<bool>),
    /// Driven dynamically by `EntityAreaTrigger` containment against a [`RegionController`].
    Trigger(RegionController),
}

impl RegionVisibility {
    /// Construct visibility state for `scene` and evaluate initial trigger containment at `initial_eye`.
    pub fn from_scene_and_options(
        scene: &SceneData,
        options: &RegionRenderOptions,
        initial_eye: [f32; 3],
    ) -> Result<Self, ViewerError> {
        if !options.explicit_regions.is_empty() {
            let indices = resolve_explicit_region_indices(
                &scene.region_names,
                scene.region_graph.as_ref(),
                &options.explicit_regions,
            )?;
            let mut active = vec![false; scene.region_names.len()];
            for idx in indices {
                if let Some(slot) = active.get_mut(idx) {
                    *slot = true;
                }
            }
            return Ok(Self::Explicit(active));
        }

        if options.trigger_regions
            && let Some(graph) = scene.region_graph.clone()
        {
            let mut controller = RegionController::new(graph);
            controller.update_position(initial_eye);
            return Ok(Self::Trigger(controller));
        }

        Ok(Self::All)
    }

    /// Update trigger containment from `eye` and return `(transitions, trigger_visual_changed)`.
    pub fn update_eye(&mut self, eye: [f32; 3]) -> (Vec<RegionTransition>, bool) {
        match self {
            Self::Trigger(controller) => {
                let prev_inside = controller.inside_triggers().to_vec();
                let prev_active = controller.active_triggers().to_vec();
                let transitions = controller.update_position(eye);
                let visual_changed = prev_inside != controller.inside_triggers()
                    || prev_active != controller.active_triggers();
                (transitions, visual_changed)
            }
            Self::All | Self::Explicit(_) => (Vec::new(), false),
        }
    }

    /// Return whether a batch with `region_index` should be rendered.
    pub fn is_batch_visible(&self, region_index: Option<usize>) -> bool {
        let Some(idx) = region_index else {
            return true;
        };
        match self {
            Self::All => true,
            Self::Explicit(active) => active.get(idx).copied().unwrap_or(false),
            Self::Trigger(controller) => controller
                .active_regions()
                .get(idx)
                .copied()
                .unwrap_or(false),
        }
    }

    /// Active region mask, when region filtering is enabled.
    pub fn active_regions(&self) -> Option<&[bool]> {
        match self {
            Self::All => None,
            Self::Explicit(active) => Some(active),
            Self::Trigger(controller) => Some(controller.active_regions()),
        }
    }

    /// Current trigger containment mask, when running in trigger mode.
    pub fn inside_triggers(&self) -> Option<&[bool]> {
        match self {
            Self::Trigger(controller) => Some(controller.inside_triggers()),
            Self::All | Self::Explicit(_) => None,
        }
    }

    /// Current trigger active mask, when running in trigger mode.
    pub fn active_triggers(&self) -> Option<&[bool]> {
        match self {
            Self::Trigger(controller) => Some(controller.active_triggers()),
            Self::All | Self::Explicit(_) => None,
        }
    }

    /// Number of currently active child regions.
    pub fn active_region_count(&self, total_regions: usize) -> usize {
        match self.active_regions() {
            Some(mask) => mask.iter().filter(|&&on| on).count(),
            None => total_regions,
        }
    }
}

/// Resolve user-supplied region names or zero-based indices against a level's region list.
pub fn resolve_explicit_region_indices(
    region_names: &[String],
    region_graph: Option<&RegionGraph>,
    specs: &[String],
) -> Result<Vec<usize>, ViewerError> {
    let mut indices = Vec::new();
    for raw in specs {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        let resolved = if let Ok(idx) = token.parse::<usize>() {
            (idx < region_names.len()).then_some(idx)
        } else if let Some(graph) = region_graph {
            graph.find_region_index(token)
        } else {
            region_names
                .iter()
                .position(|name| name.eq_ignore_ascii_case(token))
        };
        let idx = resolved
            .ok_or_else(|| ViewerError::UnknownRegion(token.to_owned(), region_names.to_vec()))?;
        if !indices.contains(&idx) {
            indices.push(idx);
        }
    }
    Ok(indices)
}

/// Select a color-coded RGBA wireframe tint for an `EntityAreaTrigger`.
pub fn trigger_wireframe_color(
    trigger: &AreaTriggerVolume,
    active: bool,
    inside: bool,
) -> [f32; 4] {
    if !active {
        return [0.45, 0.45, 0.48, 0.45];
    }
    if inside {
        return [1.0, 0.92, 0.15, 1.0];
    }
    let has_load = trigger.links.iter().any(|link| {
        matches!(
            link.action,
            RegionAction::Load | RegionAction::CriticalLoad | RegionAction::RefCountLoad
        )
    });
    let has_unload = trigger.links.iter().any(|link| {
        matches!(
            link.action,
            RegionAction::Unload | RegionAction::RefCountUnload
        )
    });
    match (has_load, has_unload) {
        (true, true) => [0.15, 0.88, 0.95, 0.95],
        (true, false) => [0.15, 0.92, 0.35, 0.95],
        (false, true) => [0.98, 0.30, 0.22, 0.95],
        (false, false) => [0.55, 0.65, 1.0, 0.85],
    }
}

/// Build `LineList` wireframe vertices (24 per trigger) for all `EntityAreaTrigger` OBBs in `graph`.
pub fn build_trigger_wireframe_vertices(
    graph: &RegionGraph,
    active_triggers: Option<&[bool]>,
    inside_triggers: Option<&[bool]>,
) -> Vec<GpuVertex> {
    let mut vertices = Vec::with_capacity(graph.triggers.len() * OBB_EDGES.len() * 2);
    for (idx, trigger) in graph.triggers.iter().enumerate() {
        let active = active_triggers
            .and_then(|mask| mask.get(idx).copied())
            .unwrap_or(trigger.active);
        let inside = inside_triggers
            .and_then(|mask| mask.get(idx).copied())
            .unwrap_or(false);
        let color = trigger_wireframe_color(trigger, active, inside);
        let corners = trigger.world_corners();
        for &(a, b) in &OBB_EDGES {
            for corner_idx in [a, b] {
                vertices.push(GpuVertex {
                    position: corners[corner_idx],
                    normal: [0.0, 1.0, 0.0],
                    uv: [0.0, 0.0],
                    color,
                });
            }
        }
    }
    vertices
}

#[cfg(test)]
mod tests {
    use back2frights_packfile::assets::{LevelRegionSpec, TriggerEvent, TriggerRegionLink};

    use super::*;

    const IDENTITY: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0, //
    ];

    fn sample_graph() -> RegionGraph {
        RegionGraph {
            first_region: Some(0),
            startup_regions: Vec::new(),
            regions: vec![
                LevelRegionSpec {
                    entity_index: 0,
                    filename: "Zone_A".to_owned(),
                    placement_set_filename: Some("Zone_A_Set".to_owned()),
                    create_physics: true,
                    can_start_in: true,
                    first_load_region: false,
                },
                LevelRegionSpec {
                    entity_index: 1,
                    filename: "Zone_B".to_owned(),
                    placement_set_filename: None,
                    create_physics: true,
                    can_start_in: false,
                    first_load_region: false,
                },
            ],
            triggers: vec![AreaTriggerVolume {
                entity_index: 2,
                active: true,
                loop_count: 0,
                loop_count_type: 0,
                transform_d3d9: IDENTITY,
                inv_transform_d3d9: IDENTITY,
                half_extents: [2.0, 2.0, 2.0],
                links: vec![TriggerRegionLink {
                    event: TriggerEvent::Enter,
                    region_index: 1,
                    action: RegionAction::Load,
                }],
            }],
        }
    }

    fn sample_scene(graph: RegionGraph) -> SceneData {
        SceneData {
            model_name: "sample".to_owned(),
            batches: Vec::new(),
            textures: Vec::new(),
            bounds_min: [-10.0; 3],
            bounds_max: [10.0; 3],
            center: [0.0; 3],
            radius: 10.0,
            missing_textures: Vec::new(),
            region_names: graph.regions.iter().map(|r| r.filename.clone()).collect(),
            region_graph: Some(graph),
            scene_lighting: None,
            collision_world: None,
        }
    }

    #[test]
    fn resolves_explicit_names_and_indices_and_rejects_unknown() {
        let scene = sample_scene(sample_graph());
        let opts = RegionRenderOptions {
            explicit_regions: vec!["1".to_owned(), "zone_a_set".to_owned()],
            ..Default::default()
        };
        let vis =
            RegionVisibility::from_scene_and_options(&scene, &opts, [10.0, 0.0, 0.0]).unwrap();
        assert!(vis.is_batch_visible(None));
        assert!(vis.is_batch_visible(Some(0)));
        assert!(vis.is_batch_visible(Some(1)));

        let bad = RegionRenderOptions {
            explicit_regions: vec!["nonexistent".to_owned()],
            ..Default::default()
        };
        let err = RegionVisibility::from_scene_and_options(&scene, &bad, [0.0; 3]).unwrap_err();
        assert!(matches!(err, ViewerError::UnknownRegion(name, _) if name == "nonexistent"));
    }

    #[test]
    fn trigger_mode_filters_batches_and_colors_wireframes() {
        let graph = sample_graph();
        let scene = sample_scene(graph.clone());
        let opts = RegionRenderOptions {
            trigger_regions: true,
            show_triggers: true,
            ..Default::default()
        };
        let mut vis =
            RegionVisibility::from_scene_and_options(&scene, &opts, [10.0, 0.0, 0.0]).unwrap();
        assert!(vis.is_batch_visible(None));
        assert!(vis.is_batch_visible(Some(0)));
        assert!(!vis.is_batch_visible(Some(1)));

        let verts_out =
            build_trigger_wireframe_vertices(&graph, vis.active_triggers(), vis.inside_triggers());
        assert_eq!(verts_out.len(), 24);
        assert_eq!(verts_out[0].color, [0.15, 0.92, 0.35, 0.95]);

        let (transitions, visual_changed) = vis.update_eye([0.0, 0.0, 0.0]);
        assert_eq!(transitions.len(), 1);
        assert!(visual_changed);
        assert!(vis.is_batch_visible(Some(1)));

        let verts_in =
            build_trigger_wireframe_vertices(&graph, vis.active_triggers(), vis.inside_triggers());
        assert_eq!(verts_in[0].color, [1.0, 0.92, 0.15, 1.0]);
    }
}
