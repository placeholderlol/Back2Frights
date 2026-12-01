use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::File,
    io::BufWriter,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use back2frights_packfile::assets::{
    CollisionQuery, CollisionWorld, CutsceneCameraPose, FogState, SceneLighting,
};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{Window, WindowId},
};

use crate::{
    ViewerError,
    animation::AnimatedModel,
    audio::AudioPlayer,
    collision::build_collision_overlay,
    cutscene::CutscenePlayer,
    inspect::{SceneHit, pick_scene, pick_scene_filtered},
    material::{
        AddressMode, CullMode, DepthTest, DiagnosticMode, FilterMode, MaterialLighting,
        MaterialMode, MaterialSettings, MaterialState, SamplerSettings, ShaderTechnique,
    },
    regions::{RegionRenderOptions, RegionVisibility, build_trigger_wireframe_vertices},
    scene::{GpuVertex, LevelLoadStats, SceneBatch, SceneData, SceneProvenance, SceneTexture},
    skewing::SkewingAnimator,
};

pub const DEFAULT_WIDTH: u32 = 1024;
pub const DEFAULT_HEIGHT: u32 = 768;
pub const DEFAULT_YAW_DEG: f32 = 35.0;
pub const DEFAULT_PITCH_DEG: f32 = 15.0;

const FOV_DEG: f32 = 40.0;
const CLEAR_COLOR: wgpu::Color = wgpu::Color {
    r: 0.04,
    g: 0.05,
    b: 0.08,
    a: 1.0,
};

/// Options controlling original PC lighting, distance fog, and frustum culling.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LightingOptions {
    /// Disable distance fog (`g_v4FogParams = 0`).
    pub no_fog: bool,
    /// Use preview studio hemisphere + rim lighting instead of original PC SH + 3-light shaders.
    pub studio_light: bool,
    /// Disable 6-plane AABB frustum culling (`Scooby.exe` `0x4bcb10` / `0x4a87e0`).
    pub no_cull: bool,
}

const MAX_GPU_DIR_ZONES: usize = 4;
const MAX_GPU_DYN_LIGHTS: usize = 8;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FrameUniforms {
    view_proj: [[f32; 4]; 4],
    camera_pos: [f32; 4],
    view_z_row: [f32; 4],
    fog_params: [f32; 4],
    fog_colour: [f32; 4],
    light_ambient: [f32; 4],
    light_direction: [f32; 4],
    light_diffuse: [f32; 4],
    dir_zone_aabb_center: [[f32; 4]; MAX_GPU_DIR_ZONES],
    dir_zone_aabb_extent: [[f32; 4]; MAX_GPU_DIR_ZONES],
    dir_zone_ambient: [[f32; 4]; MAX_GPU_DIR_ZONES],
    dir_zone_dir: [[f32; 4]; MAX_GPU_DIR_ZONES],
    dir_zone_col: [[f32; 4]; MAX_GPU_DIR_ZONES],
    dyn_light_pos: [[f32; 4]; MAX_GPU_DYN_LIGHTS],
    dyn_light_dir: [[f32; 4]; MAX_GPU_DYN_LIGHTS],
    dyn_light_col: [[f32; 4]; MAX_GPU_DYN_LIGHTS],
    dyn_light_dist_atten: [[f32; 4]; MAX_GPU_DYN_LIGHTS],
    dyn_light_ang_atten: [[f32; 4]; MAX_GPU_DYN_LIGHTS],
    dyn_light_aabb_center: [[f32; 4]; MAX_GPU_DYN_LIGHTS],
    dyn_light_aabb_extent: [[f32; 4]; MAX_GPU_DYN_LIGHTS],
    diagnostic: u32,
    time_sec: f32,
    fade_alpha: f32,
    _padding: u32,
}

fn default_pc_lighting_defaults() -> ([f32; 3], [f32; 3], [f32; 3], FogState) {
    // Matches Scooby.exe FUN_004ad930 fallback when param_2 == NULL:
    // ambient = 0xff1a1a1a, diffuse = 0xffe5e5e5, toward-light dir = [0, 1, 0].
    let ambient = 0x1a as f32 / 255.0;
    let diffuse = 0xe5 as f32 / 255.0;
    (
        [ambient, ambient, ambient],
        [0.0, 1.0, 0.0],
        [diffuse, diffuse, diffuse],
        FogState::default(),
    )
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MaterialUniforms {
    diffuse_color: [f32; 4],
    uv_anim: [f32; 4],
    specular_params: [f32; 4],
    mode: u32,
    cutout_threshold: f32,
    discard_zero_alpha: u32,
    lighting: u32,
    missing_texture: u32,
    shader_kind: u32,
    reflectivity: f32,
    sky_follow_camera: u32,
}

fn sanitize_f32(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

impl MaterialUniforms {
    fn new(diffuse_color: [f32; 4], state: MaterialState, missing_texture: bool) -> Self {
        // These IDs match the constants in shader.wgsl.
        let (mode, cutout_threshold) = match state.mode {
            MaterialMode::Legacy => (0, 0.25),
            MaterialMode::Opaque => (1, 0.0),
            MaterialMode::Cutout { threshold } => {
                let threshold = if threshold.is_finite() {
                    threshold.clamp(0.0, 1.0).max(0.0)
                } else {
                    0.25
                };
                (2, threshold)
            }
            MaterialMode::AlphaBlend => (3, 0.0),
            MaterialMode::Additive => (4, 0.0),
            MaterialMode::Premultiplied => (5, 0.0),
            MaterialMode::Multiply => (6, 0.0),
            MaterialMode::ReverseSubtract => (7, 0.0),
        };
        let uv_anim = [
            sanitize_f32(state.uv_scroll[0], 0.0),
            sanitize_f32(state.uv_scroll[1], 0.0),
            sanitize_f32(state.uv_step[0], 0.0).max(0.0),
            sanitize_f32(state.uv_step[1], 0.0).max(0.0),
        ];
        let specular_params = [
            sanitize_f32(state.specular_color[0], 1.0),
            sanitize_f32(state.specular_color[1], 1.0),
            sanitize_f32(state.specular_color[2], 1.0),
            (sanitize_f32(state.specular_power, 3.0) * 4.0).max(0.0),
        ];
        let shader_kind = match state.shader {
            ShaderTechnique::Standard => 0,
            ShaderTechnique::UvAnim => 1,
            ShaderTechnique::Sky => 2,
            ShaderTechnique::Specular => 3,
            ShaderTechnique::WaterWii => 4,
        };
        Self {
            diffuse_color,
            uv_anim,
            specular_params,
            mode,
            cutout_threshold,
            discard_zero_alpha: u32::from(state.discard_zero_alpha),
            lighting: state.lighting as u32,
            missing_texture: u32::from(missing_texture),
            shader_kind,
            reflectivity: sanitize_f32(state.reflectivity, 0.4),
            sky_follow_camera: u32::from(state.sky_follow_camera),
        }
    }
}

const WALK_CAPSULE_RADIUS: f32 = 0.35;
const WALK_CAPSULE_HEIGHT: f32 = 1.6;
const WALK_EYE_HEIGHT: f32 = 1.35;
const WALK_DEFAULT_SPEED: f32 = 5.5;
const WALK_GRAVITY: f32 = 18.0;
const WALK_JUMP_SPEED: f32 = 6.5;

/// Collision geometry visualization mode.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CollisionRenderMode {
    #[default]
    Off,
    Overlay,
    Only,
}

/// Camera interaction mode.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CameraMode {
    #[default]
    Orbit,
    FreeFly,
    Walk,
}

/// Configuration for initializing a viewer camera.
#[derive(Clone, Debug)]
pub struct CameraOptions {
    pub mode: CameraMode,
    pub yaw_deg: f32,
    pub pitch_deg: f32,
    pub eye: Option<[f32; 3]>,
    pub move_speed: Option<f32>,
}

impl Default for CameraOptions {
    fn default() -> Self {
        Self {
            mode: CameraMode::Orbit,
            yaw_deg: DEFAULT_YAW_DEG,
            pitch_deg: DEFAULT_PITCH_DEG,
            eye: None,
            move_speed: None,
        }
    }
}

/// Initial orbit target and zoom relative to the scene-framing distance.
#[derive(Clone, Copy, Debug)]
pub struct OrbitOptions {
    pub target: Option<[f32; 3]>,
    pub zoom: f32,
}

impl Default for OrbitOptions {
    fn default() -> Self {
        Self {
            target: None,
            zoom: 1.0,
        }
    }
}

/// Compute a unit forward vector in D3D9 left-handed coordinates (`+Y` up, `+Z` forward at 0,0).
pub fn forward_from_angles(yaw_deg: f32, pitch_deg: f32) -> Vec3 {
    let yaw = yaw_deg.to_radians();
    let pitch = pitch_deg.to_radians();
    Vec3::new(
        pitch.cos() * yaw.sin(),
        pitch.sin(),
        pitch.cos() * yaw.cos(),
    )
    .normalize()
}

/// Compute the screen-right unit vector in D3D9 left-handed view space (`Vec3::Y x forward`).
pub fn right_from_forward(forward: Vec3) -> Vec3 {
    Vec3::Y.cross(forward).normalize_or(Vec3::X)
}

/// Recover `(yaw_deg, pitch_deg)` from a view direction vector.
pub fn angles_from_forward(forward: Vec3) -> (f32, f32) {
    let dir = forward.normalize_or(Vec3::Z);
    let pitch_deg = dir
        .y
        .clamp(-1.0, 1.0)
        .asin()
        .to_degrees()
        .clamp(-89.0, 89.0);
    let yaw_deg = dir.x.atan2(dir.z).to_degrees();
    (yaw_deg, pitch_deg)
}

/// Orbit, Free-Fly, and grounded Walk camera in Direct3D 9 left-handed coordinates.
#[derive(Clone, Debug)]
pub struct Camera {
    mode: CameraMode,
    center: Vec3,
    radius: f32,
    yaw_deg: f32,
    pitch_deg: f32,
    zoom: f32,
    fly_eye: Vec3,
    fly_yaw_deg: f32,
    fly_pitch_deg: f32,
    fly_speed: f32,
    walk_velocity_y: f32,
    walk_grounded: bool,
    initial_mode: CameraMode,
    initial_center: Vec3,
    initial_yaw_deg: f32,
    initial_pitch_deg: f32,
    initial_zoom: f32,
    initial_fly_eye: Vec3,
    initial_fly_yaw_deg: f32,
    initial_fly_pitch_deg: f32,
    initial_fly_speed: f32,
    turntable: bool,
    cutscene_override: Option<CutsceneCameraPose>,
    fade_alpha: f32,
}

impl Camera {
    /// Create an orbit camera targeting `scene.center`.
    pub fn new(scene: &SceneData, yaw_deg: f32, pitch_deg: f32) -> Self {
        Self::from_options(
            scene,
            &CameraOptions {
                yaw_deg,
                pitch_deg,
                ..Default::default()
            },
        )
    }

    /// Create a camera configured by [`CameraOptions`].
    pub fn from_options(scene: &SceneData, options: &CameraOptions) -> Self {
        Self::from_options_with_orbit(scene, options, &OrbitOptions::default())
    }

    /// Create a camera with an optional orbit target and a custom initial zoom.
    pub fn from_options_with_orbit(
        scene: &SceneData,
        options: &CameraOptions,
        orbit: &OrbitOptions,
    ) -> Self {
        let center = Vec3::from_array(orbit.target.unwrap_or(scene.center));
        let radius = scene.radius.max(1e-3);
        let clamped_pitch = options.pitch_deg.clamp(-89.0, 89.0);
        let zoom = orbit.zoom.clamp(0.15, 8.0);
        let default_orbit_eye = orbit_eye_for(center, radius, options.yaw_deg, clamped_pitch, zoom);
        let (mut fly_eye, fly_yaw_deg, mut fly_pitch_deg) = if let Some(eye) = options.eye {
            (Vec3::from_array(eye), options.yaw_deg, clamped_pitch)
        } else {
            let dir = (center - default_orbit_eye).normalize_or(Vec3::Z);
            let (yaw, pitch) = angles_from_forward(dir);
            (default_orbit_eye, yaw, pitch)
        };
        let mut walk_grounded = false;
        if options.mode == CameraMode::Walk {
            if options.eye.is_none() {
                fly_pitch_deg = 0.0;
            }
            if let Some(world) = &scene.collision_world {
                if let Some(eye) = options.eye {
                    if let Some(hit) = world.ground_height_at([eye[0], eye[1] + 0.5, eye[2]], 4.0) {
                        fly_eye = Vec3::new(eye[0], hit.height + WALK_EYE_HEIGHT, eye[2]);
                        walk_grounded = true;
                    }
                } else {
                    let probe_top = scene.bounds_max[1] + 2.0;
                    let max_drop = (scene.bounds_max[1] - scene.bounds_min[1]).max(4.0) + 4.0;
                    if let Some(hit) =
                        world.ground_height_at([center.x, probe_top, center.z], max_drop)
                    {
                        fly_eye = Vec3::new(center.x, hit.height + WALK_EYE_HEIGHT, center.z);
                        walk_grounded = true;
                    }
                }
            }
        }
        let fly_speed = options.move_speed.unwrap_or_else(|| {
            if options.mode == CameraMode::Walk {
                WALK_DEFAULT_SPEED
            } else {
                (radius * 0.25).clamp(4.0, 40.0)
            }
        });

        Self {
            mode: options.mode,
            center,
            radius,
            yaw_deg: options.yaw_deg,
            pitch_deg: clamped_pitch,
            zoom,
            fly_eye,
            fly_yaw_deg,
            fly_pitch_deg,
            fly_speed,
            walk_velocity_y: 0.0,
            walk_grounded,
            initial_mode: options.mode,
            initial_center: center,
            initial_yaw_deg: options.yaw_deg,
            initial_pitch_deg: clamped_pitch,
            initial_zoom: zoom,
            initial_fly_eye: fly_eye,
            initial_fly_yaw_deg: fly_yaw_deg,
            initial_fly_pitch_deg: fly_pitch_deg,
            initial_fly_speed: fly_speed,
            turntable: false,
            cutscene_override: None,
            fade_alpha: 0.0,
        }
    }

    /// Override the active camera with a skeleton-evaluated cutscene camera pose (or clear it).
    pub fn set_cutscene_pose(&mut self, pose: Option<CutsceneCameraPose>) {
        self.cutscene_override = pose;
    }

    /// Set fullscreen black fade-in/fade-out opacity (`0.0` = visible, `1.0` = solid black).
    pub fn set_fade_alpha(&mut self, fade_alpha: f32) {
        self.fade_alpha = if fade_alpha.is_finite() {
            fade_alpha.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    pub fn mode(&self) -> CameraMode {
        self.mode
    }

    pub fn eye(&self) -> Vec3 {
        if let Some(pose) = self.cutscene_override {
            return Vec3::from_array(pose.eye);
        }
        match self.mode {
            CameraMode::Orbit => self.orbit_eye_and_distance().0,
            CameraMode::FreeFly | CameraMode::Walk => self.fly_eye,
        }
    }

    pub fn center(&self) -> Vec3 {
        self.center
    }

    pub fn yaw_deg(&self) -> f32 {
        match self.mode {
            CameraMode::Orbit => self.yaw_deg,
            CameraMode::FreeFly | CameraMode::Walk => self.fly_yaw_deg,
        }
    }

    pub fn pitch_deg(&self) -> f32 {
        match self.mode {
            CameraMode::Orbit => self.pitch_deg,
            CameraMode::FreeFly | CameraMode::Walk => self.fly_pitch_deg,
        }
    }

    pub fn fly_speed(&self) -> f32 {
        self.fly_speed
    }

    pub fn is_walk_airborne(&self) -> bool {
        self.mode == CameraMode::Walk && (!self.walk_grounded || self.walk_velocity_y.abs() > 1e-4)
    }

    pub fn forward(&self) -> Vec3 {
        if let Some(pose) = self.cutscene_override {
            return Vec3::from_array(pose.forward).normalize_or(Vec3::Z);
        }
        match self.mode {
            CameraMode::Orbit => (self.center - self.eye()).normalize_or(Vec3::Z),
            CameraMode::FreeFly | CameraMode::Walk => {
                forward_from_angles(self.fly_yaw_deg, self.fly_pitch_deg)
            }
        }
    }

    pub fn right(&self) -> Vec3 {
        right_from_forward(self.forward())
    }

    /// Reset the camera to its initial mode, pose, and speed.
    pub fn reset(&mut self) {
        self.mode = self.initial_mode;
        self.center = self.initial_center;
        self.yaw_deg = self.initial_yaw_deg;
        self.pitch_deg = self.initial_pitch_deg;
        self.zoom = self.initial_zoom;
        self.fly_eye = self.initial_fly_eye;
        self.fly_yaw_deg = self.initial_fly_yaw_deg;
        self.fly_pitch_deg = self.initial_fly_pitch_deg;
        self.fly_speed = self.initial_fly_speed;
        self.walk_velocity_y = 0.0;
        self.walk_grounded = false;
        self.turntable = false;
    }

    /// Toggle between [`CameraMode::Orbit`] and [`CameraMode::FreeFly`] without jumping the view.
    ///
    /// When switching `FreeFly -> Orbit`, updates `center` to `eye + forward * orbit_distance`
    /// and derives orbit `(yaw_deg, pitch_deg)` from `-forward` so the view remains continuous.
    pub fn toggle_mode(&mut self) {
        match self.mode {
            CameraMode::Orbit => {
                let (eye, _) = self.orbit_eye_and_distance();
                let dir = (self.center - eye).normalize_or(Vec3::Z);
                let (yaw, pitch) = angles_from_forward(dir);
                self.fly_eye = eye;
                self.fly_yaw_deg = yaw;
                self.fly_pitch_deg = pitch;
                self.turntable = false;
                self.mode = CameraMode::FreeFly;
            }
            CameraMode::FreeFly | CameraMode::Walk => {
                let (_, orbit_distance) = self.orbit_eye_and_distance();
                let forward = forward_from_angles(self.fly_yaw_deg, self.fly_pitch_deg);
                self.center = self.fly_eye + forward * orbit_distance;
                let (yaw, pitch) = angles_from_forward(-forward);
                self.yaw_deg = yaw;
                self.pitch_deg = pitch;
                self.walk_velocity_y = 0.0;
                self.mode = CameraMode::Orbit;
            }
        }
    }

    /// Switch between grounded [`CameraMode::Walk`] and [`CameraMode::FreeFly`].
    pub fn toggle_walk_mode(&mut self, collision_world: Option<&CollisionWorld>) {
        if self.mode == CameraMode::Walk {
            self.walk_velocity_y = 0.0;
            self.mode = CameraMode::FreeFly;
            return;
        }
        if self.mode == CameraMode::Orbit {
            self.toggle_mode();
        }
        self.walk_velocity_y = 0.0;
        self.walk_grounded = false;
        if let Some(world) = collision_world {
            let eye = self.fly_eye;
            if let Some(hit) = world.ground_height_at([eye.x, eye.y + 0.5, eye.z], 10.0) {
                self.fly_eye.y = hit.height + WALK_EYE_HEIGHT;
                self.walk_grounded = true;
            }
        }
        self.mode = CameraMode::Walk;
    }

    /// Advance Free-Fly camera position based on held movement keys and elapsed seconds `dt`.
    pub fn apply_free_fly_movement(&mut self, keys: &HashSet<KeyCode>, dt: f32) -> bool {
        if self.mode != CameraMode::FreeFly || dt <= 0.0 {
            return false;
        }
        let forward = forward_from_angles(self.fly_yaw_deg, self.fly_pitch_deg);
        let right = right_from_forward(forward);

        let mut move_dir = Vec3::ZERO;
        if keys.contains(&KeyCode::KeyW) {
            move_dir += forward;
        }
        if keys.contains(&KeyCode::KeyS) {
            move_dir -= forward;
        }
        if keys.contains(&KeyCode::KeyD) {
            move_dir += right;
        }
        if keys.contains(&KeyCode::KeyA) {
            move_dir -= right;
        }
        if keys.contains(&KeyCode::KeyE) || keys.contains(&KeyCode::Space) {
            move_dir += Vec3::Y;
        }
        if keys.contains(&KeyCode::KeyQ)
            || keys.contains(&KeyCode::ControlLeft)
            || keys.contains(&KeyCode::ControlRight)
        {
            move_dir -= Vec3::Y;
        }

        if move_dir.length_squared() <= 0.0 {
            return false;
        }

        let boost = if keys.contains(&KeyCode::ShiftLeft) || keys.contains(&KeyCode::ShiftRight) {
            3.0
        } else {
            1.0
        };
        self.fly_eye += move_dir.normalize() * (self.fly_speed * boost * dt);
        true
    }

    /// Advance grounded Walk camera using [`CollisionWorld::move_grounded_capsule`].
    pub fn apply_walk_movement(
        &mut self,
        keys: &HashSet<KeyCode>,
        dt: f32,
        collision_world: Option<&CollisionWorld>,
    ) -> bool {
        if self.mode != CameraMode::Walk || dt <= 0.0 {
            return false;
        }
        let yaw = self.fly_yaw_deg.to_radians();
        let forward_xz = Vec3::new(yaw.sin(), 0.0, yaw.cos());
        let right_xz = Vec3::new(yaw.cos(), 0.0, -yaw.sin());

        let mut horiz = Vec3::ZERO;
        if keys.contains(&KeyCode::KeyW) {
            horiz += forward_xz;
        }
        if keys.contains(&KeyCode::KeyS) {
            horiz -= forward_xz;
        }
        if keys.contains(&KeyCode::KeyD) {
            horiz += right_xz;
        }
        if keys.contains(&KeyCode::KeyA) {
            horiz -= right_xz;
        }

        let boost = if keys.contains(&KeyCode::ShiftLeft) || keys.contains(&KeyCode::ShiftRight) {
            2.5
        } else {
            1.0
        };
        let speed = self.fly_speed.min(25.0) * boost;
        let horiz_delta = if horiz.length_squared() > 0.0 {
            horiz.normalize() * (speed * dt)
        } else {
            Vec3::ZERO
        };

        if self.walk_grounded && keys.contains(&KeyCode::Space) {
            self.walk_velocity_y = WALK_JUMP_SPEED;
            self.walk_grounded = false;
        }

        let has_world = collision_world.is_some_and(|w| !w.is_empty());
        if has_world {
            self.walk_velocity_y = (self.walk_velocity_y - WALK_GRAVITY * dt).max(-30.0);
        } else {
            self.walk_velocity_y = 0.0;
        }
        let dy = if self.walk_grounded && self.walk_velocity_y <= 0.0 {
            -0.05
        } else {
            self.walk_velocity_y * dt
        };

        if let Some(world) = collision_world.filter(|w| !w.is_empty()) {
            let foot = [
                self.fly_eye.x,
                self.fly_eye.y - WALK_EYE_HEIGHT,
                self.fly_eye.z,
            ];
            let sweep = world.move_grounded_capsule(
                foot,
                [horiz_delta.x, dy, horiz_delta.z],
                WALK_CAPSULE_RADIUS,
                WALK_CAPSULE_HEIGHT,
            );
            let new_eye = Vec3::new(
                sweep.position[0],
                sweep.position[1] + WALK_EYE_HEIGHT,
                sweep.position[2],
            );
            let moved = (new_eye - self.fly_eye).length_squared() > 1e-10
                || sweep.grounded != self.walk_grounded;
            self.fly_eye = new_eye;
            self.walk_grounded = sweep.grounded;
            if sweep.grounded && self.walk_velocity_y < 0.0 {
                self.walk_velocity_y = 0.0;
            }
            moved
        } else {
            if horiz_delta.length_squared() <= 0.0 {
                return false;
            }
            self.fly_eye += horiz_delta;
            true
        }
    }

    /// Apply pointer drag delta `(dx, dy)` in pixels for the active camera mode.
    pub fn apply_mouse_drag(&mut self, dx: f32, dy: f32) {
        match self.mode {
            CameraMode::Orbit => {
                // In left-handed view space (+X is screen left at yaw=0),
                // increasing yaw orbits the camera left so dragging right spins the model right.
                self.yaw_deg += dx * 0.4;
                self.pitch_deg = (self.pitch_deg + dy * 0.4).clamp(-89.0, 89.0);
            }
            CameraMode::FreeFly | CameraMode::Walk => {
                self.fly_yaw_deg += dx * 0.25;
                self.fly_pitch_deg = (self.fly_pitch_deg - dy * 0.25).clamp(-89.0, 89.0);
            }
        }
    }

    /// Apply mouse wheel delta for zoom (`Orbit`) or movement speed (`FreeFly`/`Walk`).
    pub fn apply_mouse_wheel(&mut self, scroll: f32) {
        match self.mode {
            CameraMode::Orbit => {
                self.zoom = (self.zoom * (1.0 - scroll * 0.1)).clamp(0.15, 8.0);
            }
            CameraMode::FreeFly | CameraMode::Walk => {
                let scale = (1.0 + scroll * 0.15).clamp(0.25, 4.0);
                self.fly_speed = (self.fly_speed * scale).clamp(0.5, 500.0);
            }
        }
    }

    fn orbit_eye_and_distance(&self) -> (Vec3, f32) {
        let half_fov = (FOV_DEG * 0.5).to_radians();
        let base_distance = (self.radius / half_fov.sin()) * 1.15;
        let distance = base_distance * self.zoom;
        let eye = orbit_eye_for(
            self.center,
            self.radius,
            self.yaw_deg,
            self.pitch_deg,
            self.zoom,
        );
        (eye, distance)
    }

    /// Compute the D3D9 left-handed view matrix.
    pub fn view_matrix(&self) -> Mat4 {
        if let Some(pose) = self.cutscene_override {
            let eye = Vec3::from_array(pose.eye);
            let forward = Vec3::from_array(pose.forward).normalize_or(Vec3::Z);
            let up = Vec3::from_array(pose.up).normalize_or(Vec3::Y);
            return Mat4::look_at_lh(eye, eye + forward, up);
        }
        match self.mode {
            CameraMode::Orbit => {
                let (eye, _) = self.orbit_eye_and_distance();
                Mat4::look_at_lh(eye, self.center, Vec3::Y)
            }
            CameraMode::FreeFly | CameraMode::Walk => {
                let forward = forward_from_angles(self.fly_yaw_deg, self.fly_pitch_deg);
                Mat4::look_at_lh(self.fly_eye, self.fly_eye + forward, Vec3::Y)
            }
        }
    }

    /// Compute the D3D9 left-handed perspective projection matrix.
    pub fn proj_matrix(&self, width: u32, height: u32) -> Mat4 {
        let aspect = (width.max(1) as f32) / (height.max(1) as f32);
        if let Some(pose) = self.cutscene_override {
            let near = 0.1;
            let far = (self.radius * 8.0).max(2000.0);
            return Mat4::perspective_lh(pose.fov_y_deg.to_radians(), aspect, near, far);
        }
        let (near, far) = match self.mode {
            CameraMode::Orbit => {
                let (_, distance) = self.orbit_eye_and_distance();
                let near = (distance - self.radius * 2.0)
                    .max(self.radius * 0.01)
                    .max(0.001);
                let far = distance + self.radius * 4.0 + 10.0;
                (near, far)
            }
            CameraMode::FreeFly | CameraMode::Walk => {
                let near = (self.radius * 0.002).clamp(0.05, 0.5);
                let far = (self.radius * 8.0).max(2000.0);
                (near, far)
            }
        };
        Mat4::perspective_lh(FOV_DEG.to_radians(), aspect, near, far)
    }

    /// Extract the 6 normalized view-frustum planes `(nx, ny, nz, d)` from `proj * view`
    /// in left-handed D3D9 `[0, 1]` clip-Z space, matching `Scooby.exe` `0x4bcb10` / `0x4a87e0`.
    pub fn frustum_planes(&self, width: u32, height: u32) -> [[f32; 4]; 6] {
        let vp = self.proj_matrix(width, height) * self.view_matrix();
        let r0 = vp.row(0);
        let r1 = vp.row(1);
        let r2 = vp.row(2);
        let r3 = vp.row(3);
        let raw = [
            r3 + r0, // left
            r3 - r0, // right
            r3 + r1, // bottom
            r3 - r1, // top
            r2,      // near (z >= 0)
            r3 - r2, // far (z <= w)
        ];
        raw.map(|p| {
            let n = Vec3::new(p.x, p.y, p.z);
            let len = n.length();
            if len > 1e-8 {
                [p.x / len, p.y / len, p.z / len, p.w / len]
            } else {
                [0.0, 0.0, 0.0, 1.0]
            }
        })
    }

    fn uniforms(
        &self,
        width: u32,
        height: u32,
        diagnostic: DiagnosticMode,
        time_sec: f32,
        scene_lighting: Option<&SceneLighting>,
        lighting_options: LightingOptions,
    ) -> FrameUniforms {
        let eye = self.eye();
        let view = self.view_matrix();
        let proj = self.proj_matrix(width, height);
        let view_proj = proj * view;
        let view_z_row = view.row(2).to_array();
        let safe_time = if time_sec.is_finite() { time_sec } else { 0.0 };

        let (default_ambient, default_toward, default_diffuse, fog) =
            if let Some(l) = scene_lighting {
                let d = l.defaults.directional_dir_d3d9;
                let toward = Vec3::new(-d[0], -d[1], -d[2]).normalize_or(Vec3::Y);
                (
                    l.defaults.ambient_rgb,
                    toward.to_array(),
                    l.defaults.directional_rgb,
                    l.defaults.fog,
                )
            } else {
                default_pc_lighting_defaults()
            };

        let fog_params = if lighting_options.no_fog {
            [0.0; 4]
        } else {
            fog.to_shader_params()
        };
        let fog_colour = fog.colour_rgba;
        let use_original = if lighting_options.studio_light {
            0.0
        } else {
            1.0
        };
        let light_ambient = [
            default_ambient[0],
            default_ambient[1],
            default_ambient[2],
            use_original,
        ];
        let light_direction = [default_toward[0], default_toward[1], default_toward[2], 0.0];
        let light_diffuse = [
            default_diffuse[0],
            default_diffuse[1],
            default_diffuse[2],
            0.0,
        ];

        // Reference point for selecting the closest zones/lights (actual containment is
        // evaluated per-fragment at world_pos in shader.wgsl so camera motion never flickers).
        let focus_pos = (eye + self.forward() * 5.0).to_array();
        let mut dir_zone_aabb_center = [[0.0; 4]; MAX_GPU_DIR_ZONES];
        let mut dir_zone_aabb_extent = [[0.0; 4]; MAX_GPU_DIR_ZONES];
        let mut dir_zone_ambient = [[0.0; 4]; MAX_GPU_DIR_ZONES];
        let mut dir_zone_dir = [[0.0; 4]; MAX_GPU_DIR_ZONES];
        let mut dir_zone_col = [[0.0; 4]; MAX_GPU_DIR_ZONES];
        if let Some(l) = scene_lighting {
            for (i, z) in l
                .collect_directional_zones(focus_pos, MAX_GPU_DIR_ZONES)
                .into_iter()
                .enumerate()
            {
                let d = z.direction_d3d9;
                let toward = Vec3::new(-d[0], -d[1], -d[2]).normalize_or(Vec3::Y);
                dir_zone_aabb_center[i] = [
                    z.aabb_center_d3d9[0],
                    z.aabb_center_d3d9[1],
                    z.aabb_center_d3d9[2],
                    1.0,
                ];
                dir_zone_aabb_extent[i] = [
                    z.aabb_half_extents[0],
                    z.aabb_half_extents[1],
                    z.aabb_half_extents[2],
                    0.0,
                ];
                dir_zone_ambient[i] = [z.ambient_rgb[0], z.ambient_rgb[1], z.ambient_rgb[2], 0.0];
                dir_zone_dir[i] = [toward.x, toward.y, toward.z, 0.0];
                dir_zone_col[i] = [
                    z.directional_rgb[0],
                    z.directional_rgb[1],
                    z.directional_rgb[2],
                    0.0,
                ];
            }
        }

        let mut dyn_light_pos = [[0.0; 4]; MAX_GPU_DYN_LIGHTS];
        let mut dyn_light_dir = [[0.0; 4]; MAX_GPU_DYN_LIGHTS];
        let mut dyn_light_col = [[0.0; 4]; MAX_GPU_DYN_LIGHTS];
        let mut dyn_light_dist_atten = [[1.0, 0.0, 0.0, 0.0]; MAX_GPU_DYN_LIGHTS];
        let mut dyn_light_ang_atten = [[1.0, 0.0, 0.0, 0.0]; MAX_GPU_DYN_LIGHTS];
        let mut dyn_light_aabb_center = [[0.0; 4]; MAX_GPU_DYN_LIGHTS];
        let mut dyn_light_aabb_extent = [[0.0; 4]; MAX_GPU_DYN_LIGHTS];
        if let Some(l) = scene_lighting {
            for (i, slot) in l
                .collect_dynamic_lights(focus_pos, safe_time, MAX_GPU_DYN_LIGHTS)
                .into_iter()
                .enumerate()
            {
                dyn_light_pos[i] = [slot.position[0], slot.position[1], slot.position[2], 0.0];
                dyn_light_dir[i] = [slot.direction[0], slot.direction[1], slot.direction[2], 0.0];
                dyn_light_col[i] = [
                    slot.colour[0],
                    slot.colour[1],
                    slot.colour[2],
                    if slot.lights_level { 1.0 } else { 0.0 },
                ];
                dyn_light_dist_atten[i] = [
                    slot.dist_attenuation[0],
                    slot.dist_attenuation[1],
                    slot.dist_attenuation[2],
                    0.0,
                ];
                dyn_light_ang_atten[i] = [
                    slot.ang_attenuation[0],
                    slot.ang_attenuation[1],
                    slot.ang_attenuation[2],
                    0.0,
                ];
                dyn_light_aabb_center[i] = [
                    slot.aabb_center[0],
                    slot.aabb_center[1],
                    slot.aabb_center[2],
                    1.0,
                ];
                dyn_light_aabb_extent[i] = [
                    slot.aabb_half_extents[0],
                    slot.aabb_half_extents[1],
                    slot.aabb_half_extents[2],
                    0.0,
                ];
            }
        }

        FrameUniforms {
            view_proj: view_proj.to_cols_array_2d(),
            camera_pos: [eye.x, eye.y, eye.z, 1.0],
            view_z_row,
            fog_params,
            fog_colour,
            light_ambient,
            light_direction,
            light_diffuse,
            dir_zone_aabb_center,
            dir_zone_aabb_extent,
            dir_zone_ambient,
            dir_zone_dir,
            dir_zone_col,
            dyn_light_pos,
            dyn_light_dir,
            dyn_light_col,
            dyn_light_dist_atten,
            dyn_light_ang_atten,
            dyn_light_aabb_center,
            dyn_light_aabb_extent,
            diagnostic: diagnostic as u32,
            time_sec: safe_time,
            fade_alpha: self.fade_alpha.clamp(0.0, 1.0),
            _padding: 0,
        }
    }

    /// Command-line arguments that recreate this camera's current view in the same scene.
    pub fn reproduction_args(&self) -> String {
        let yaw = self.yaw_deg();
        let pitch = self.pitch_deg();
        match self.mode {
            CameraMode::Orbit => {
                let [x, y, z] = self.center.to_array();
                format!(
                    "--camera orbit --orbit-target={x},{y},{z} --orbit-zoom={} --yaw={yaw} --pitch={pitch}",
                    self.zoom
                )
            }
            CameraMode::FreeFly => {
                let [x, y, z] = self.fly_eye.to_array();
                format!(
                    "--camera fly --eye={x},{y},{z} --yaw={yaw} --pitch={pitch} --move-speed={}",
                    self.fly_speed
                )
            }
            CameraMode::Walk => {
                let [x, y, z] = self.fly_eye.to_array();
                format!(
                    "--camera walk --eye={x},{y},{z} --yaw={yaw} --pitch={pitch} --move-speed={}",
                    self.fly_speed
                )
            }
        }
    }

    /// Find the indexed triangle hit by a ray through the center of the current view.
    pub fn pick_center<'scene>(&self, scene: &'scene SceneData) -> Option<SceneHit<'scene>> {
        pick_scene(scene, self.eye().to_array(), self.forward().to_array())
    }
}

fn orbit_eye_for(center: Vec3, radius: f32, yaw_deg: f32, pitch_deg: f32, zoom: f32) -> Vec3 {
    let half_fov = (FOV_DEG * 0.5).to_radians();
    let base_distance = (radius / half_fov.sin()) * 1.15;
    let distance = base_distance * zoom;
    center + forward_from_angles(yaw_deg, pitch_deg) * distance
}

fn is_free_fly_movement_key(code: KeyCode) -> bool {
    matches!(
        code,
        KeyCode::KeyW
            | KeyCode::KeyS
            | KeyCode::KeyA
            | KeyCode::KeyD
            | KeyCode::KeyE
            | KeyCode::KeyQ
            | KeyCode::Space
            | KeyCode::ControlLeft
            | KeyCode::ControlRight
    )
}

fn has_free_fly_movement_key(keys: &HashSet<KeyCode>) -> bool {
    keys.iter().copied().any(is_free_fly_movement_key)
}

/// Test an axis-aligned bounding box against 6 frustum planes using the exact
/// `Scooby.exe` `FUN_004bcb10` / `FUN_004a87e0` half-extent projection test.
pub fn aabb_intersects_frustum(
    center: [f32; 3],
    half_extents: [f32; 3],
    planes: &[[f32; 4]; 6],
) -> bool {
    for p in planes {
        let dist = center[0] * p[0] + center[1] * p[1] + center[2] * p[2] + p[3];
        let radius = half_extents[0] * p[0].abs()
            + half_extents[1] * p[1].abs()
            + half_extents[2] * p[2].abs();
        if dist < -radius {
            return false;
        }
    }
    true
}

struct GpuBatch {
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    index_count: u32,
    pipeline: PipelineKey,
    material_binding: usize,
    center: Vec3,
    half_extents: Vec3,
    skip_frustum_cull: bool,
    region_index: Option<usize>,
}

fn material_blend(mode: MaterialMode) -> Option<wgpu::BlendState> {
    use wgpu::{BlendComponent, BlendFactor, BlendOperation, BlendState};

    let preserve_alpha = BlendComponent {
        src_factor: BlendFactor::Zero,
        dst_factor: BlendFactor::One,
        operation: BlendOperation::Add,
    };
    let color = match mode {
        MaterialMode::Legacy | MaterialMode::Opaque | MaterialMode::Cutout { .. } => return None,
        MaterialMode::AlphaBlend => return Some(BlendState::ALPHA_BLENDING),
        MaterialMode::Premultiplied => return Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        MaterialMode::Additive => BlendComponent {
            src_factor: BlendFactor::SrcAlpha,
            dst_factor: BlendFactor::One,
            operation: BlendOperation::Add,
        },
        MaterialMode::Multiply => BlendComponent {
            src_factor: BlendFactor::Dst,
            dst_factor: BlendFactor::Zero,
            operation: BlendOperation::Add,
        },
        MaterialMode::ReverseSubtract => BlendComponent {
            src_factor: BlendFactor::One,
            dst_factor: BlendFactor::One,
            operation: BlendOperation::ReverseSubtract,
        },
    };
    Some(BlendState {
        color,
        alpha: preserve_alpha,
    })
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct PipelineKey {
    blend: Option<wgpu::BlendState>,
    cull: Option<wgpu::Face>,
    depth_compare: wgpu::CompareFunction,
    depth_write: bool,
}

impl PipelineKey {
    fn new(state: MaterialState) -> Self {
        let blend = material_blend(state.mode);
        Self {
            blend,
            cull: match state.cull {
                CullMode::None => None,
                CullMode::Front => Some(wgpu::Face::Front),
                CullMode::Back => Some(wgpu::Face::Back),
            },
            depth_compare: match state.depth_test {
                DepthTest::Less => wgpu::CompareFunction::Less,
                DepthTest::LessEqual => wgpu::CompareFunction::LessEqual,
                DepthTest::Always | DepthTest::Disabled => wgpu::CompareFunction::Always,
            },
            depth_write: state.depth_test != DepthTest::Disabled
                && state.depth_write.unwrap_or(blend.is_none()),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct MaterialBindingKey {
    texture_index: Option<usize>,
    secondary_texture_index: Option<usize>,
    sampler: SamplerSettings,
    uniform_bits: [u32; 20],
}

#[derive(Default)]
struct DrawQueue {
    solid: Vec<usize>,
    transparent: Vec<(usize, f32)>,
}

struct GpuCollisionOverlay {
    fill_vertex_buffer: wgpu::Buffer,
    fill_index_buffer: wgpu::Buffer,
    fill_index_count: u32,
    wireframe_vertex_buffer: wgpu::Buffer,
    wireframe_index_buffer: wgpu::Buffer,
    wireframe_index_count: u32,
    overlay_fill_pipeline: wgpu::RenderPipeline,
    solid_fill_pipeline: wgpu::RenderPipeline,
    wireframe_pipeline: wgpu::RenderPipeline,
    overlay_fill_bind_group: wgpu::BindGroup,
    solid_fill_bind_group: wgpu::BindGroup,
    wireframe_bind_group: wgpu::BindGroup,
}

struct GpuRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipelines: HashMap<PipelineKey, wgpu::RenderPipeline>,
    wireframe_pipeline: wgpu::RenderPipeline,
    trigger_wireframe_vb: Option<(wgpu::Buffer, u32)>,
    material_bindings: Vec<wgpu::BindGroup>,
    frame_uniform_buffer: wgpu::Buffer,
    frame_bind_group: wgpu::BindGroup,
    batches: Vec<GpuBatch>,
    draw_queues: BTreeMap<i32, DrawQueue>,
    collision_overlay: Option<GpuCollisionOverlay>,
    uploaded_textures: usize,
    texture_bytes: usize,
    has_animated_materials: bool,
}

impl GpuRenderer {
    fn new_with_materials(
        device: wgpu::Device,
        queue: wgpu::Queue,
        scene: &SceneData,
        color_format: wgpu::TextureFormat,
        materials: &MaterialSettings,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("viewer-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });

        let frame_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("frame-bind-group-layout"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            });

        let material_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("material-bind-group-layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                ],
            });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("viewer-pipeline-layout"),
            bind_group_layouts: &[&frame_bind_group_layout, &material_bind_group_layout],
            push_constant_ranges: &[],
        });

        let vertex_layouts = [wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<GpuVertex>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[
                wgpu::VertexAttribute {
                    offset: 0,
                    shader_location: 0,
                    format: wgpu::VertexFormat::Float32x3,
                },
                wgpu::VertexAttribute {
                    offset: 12,
                    shader_location: 1,
                    format: wgpu::VertexFormat::Float32x3,
                },
                wgpu::VertexAttribute {
                    offset: 24,
                    shader_location: 2,
                    format: wgpu::VertexFormat::Float32x2,
                },
                wgpu::VertexAttribute {
                    offset: 32,
                    shader_location: 3,
                    format: wgpu::VertexFormat::Float32x4,
                },
            ],
        }];

        let make_pipeline = |key: PipelineKey| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("viewer-pipeline"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    buffers: &vertex_layouts,
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: Some(key.blend.unwrap_or(wgpu::BlendState::REPLACE)),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    strip_index_format: None,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: key.cull,
                    polygon_mode: wgpu::PolygonMode::Fill,
                    unclipped_depth: false,
                    conservative: false,
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: key.depth_write,
                    depth_compare: key.depth_compare,
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };

        let wireframe_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("wireframe-pipeline-layout"),
                bind_group_layouts: &[&frame_bind_group_layout],
                push_constant_ranges: &[],
            });
        let wireframe_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("trigger-wireframe-pipeline"),
            layout: Some(&wireframe_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_wireframe"),
                buffers: &vertex_layouts,
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_wireframe"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::LineList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let initial_uniforms = FrameUniforms::zeroed();
        let frame_uniform_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("frame-uniform-buffer"),
            contents: bytemuck::bytes_of(&initial_uniforms),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let frame_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame-bind-group"),
            layout: &frame_bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: frame_uniform_buffer.as_entire_binding(),
            }],
        });

        let fallback_view = upload_texture(
            &device,
            &queue,
            &SceneTexture {
                name: "<white-fallback>".to_owned(),
                width: 1,
                height: 1,
                mips: vec![vec![255, 255, 255, 255]],
            },
        );

        let mut texture_views = vec![None; scene.textures.len()];
        let mut uploaded_textures = 0;
        let mut texture_bytes = 4;
        let mut pipelines = HashMap::new();
        let mut samplers = HashMap::new();
        let mut material_keys = HashMap::new();
        let mut material_bindings = Vec::new();
        let mut draw_queues = BTreeMap::<i32, DrawQueue>::new();
        let mut has_animated_materials = false;
        let batches = scene
            .batches
            .iter()
            .enumerate()
            .map(|(idx, batch)| {
                let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(&format!("batch-vb-{idx}")),
                    contents: bytemuck::cast_slice(&batch.vertices),
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                });
                let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(&format!("batch-ib-{idx}")),
                    contents: bytemuck::cast_slice(&batch.indices),
                    usage: wgpu::BufferUsages::INDEX,
                });
                let state = materials
                    .batch_overrides
                    .get(&idx)
                    .copied()
                    .unwrap_or_default();
                has_animated_materials |= state.is_animated();
                let pipeline = PipelineKey::new(state);
                pipelines
                    .entry(pipeline)
                    .or_insert_with(|| make_pipeline(pipeline));

                let texture_index = batch
                    .texture_index
                    .filter(|&index| index < texture_views.len());
                let secondary_texture_index = state
                    .secondary_texture_index
                    .filter(|&index| index < texture_views.len());
                let missing_texture = texture_index.is_none() && batch.texture_stem.is_some();
                let material_uniform =
                    MaterialUniforms::new(batch.diffuse_color, state, missing_texture);
                let key = MaterialBindingKey {
                    texture_index,
                    secondary_texture_index,
                    sampler: state.sampler,
                    uniform_bits: bytemuck::cast(material_uniform),
                };
                let material_binding = *material_keys.entry(key).or_insert_with(|| {
                    let material_buffer =
                        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                            label: Some("material-uniform-buffer"),
                            contents: bytemuck::bytes_of(&material_uniform),
                            usage: wgpu::BufferUsages::UNIFORM,
                        });
                    for tex_idx in [key.texture_index, key.secondary_texture_index]
                        .into_iter()
                        .flatten()
                    {
                        if texture_views[tex_idx].is_none() {
                            let decoded = &scene.textures[tex_idx];
                            uploaded_textures += 1;
                            texture_bytes += decoded.mips.iter().map(Vec::len).sum::<usize>();
                            texture_views[tex_idx] = Some(upload_texture(&device, &queue, decoded));
                        }
                    }
                    let texture = key
                        .texture_index
                        .and_then(|idx| texture_views[idx].as_ref())
                        .unwrap_or(&fallback_view);
                    let secondary_texture = key
                        .secondary_texture_index
                        .and_then(|idx| texture_views[idx].as_ref())
                        .unwrap_or(&fallback_view);
                    let sampler = samplers
                        .entry(key.sampler)
                        .or_insert_with(|| make_sampler(&device, key.sampler));
                    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("material-bind-group"),
                        layout: &material_bind_group_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: material_buffer.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::TextureView(texture),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: wgpu::BindingResource::Sampler(sampler),
                            },
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: wgpu::BindingResource::TextureView(secondary_texture),
                            },
                        ],
                    });
                    let binding = material_bindings.len();
                    material_bindings.push(bind_group);
                    binding
                });

                let queue = draw_queues.entry(state.render_order).or_default();
                let (center, half_extents) = batch_bounds(batch);
                if pipeline.blend.is_none() {
                    queue.solid.push(idx);
                } else {
                    queue.transparent.push((idx, 0.0));
                }

                GpuBatch {
                    vertex_buffer,
                    index_buffer,
                    index_count: batch.indices.len() as u32,
                    pipeline,
                    material_binding,
                    center,
                    half_extents,
                    skip_frustum_cull: state.sky_follow_camera
                        || state.shader == ShaderTechnique::Sky,
                    region_index: batch.region_index,
                }
            })
            .collect();

        let collision_overlay = scene
            .collision_world
            .as_ref()
            .and_then(build_collision_overlay)
            .map(|overlay| {
                build_gpu_collision_overlay(
                    &device,
                    &shader,
                    &pipeline_layout,
                    &material_bind_group_layout,
                    &vertex_layouts,
                    color_format,
                    &fallback_view,
                    samplers
                        .values()
                        .next()
                        .cloned()
                        .unwrap_or_else(|| make_sampler(&device, SamplerSettings::default())),
                    &overlay,
                )
            });

        Self {
            device,
            queue,
            pipelines,
            wireframe_pipeline,
            trigger_wireframe_vb: None,
            material_bindings,
            frame_uniform_buffer,
            frame_bind_group,
            batches,
            draw_queues,
            collision_overlay,
            uploaded_textures,
            texture_bytes,
            has_animated_materials,
        }
    }

    fn update_trigger_wireframes(&mut self, scene: &SceneData, visibility: &RegionVisibility) {
        let Some(graph) = &scene.region_graph else {
            self.trigger_wireframe_vb = None;
            return;
        };
        if graph.triggers.is_empty() {
            self.trigger_wireframe_vb = None;
            return;
        }
        let vertices = build_trigger_wireframe_vertices(
            graph,
            visibility.active_triggers(),
            visibility.inside_triggers(),
        );
        let vertex_count = vertices.len() as u32;
        if let Some((buf, count)) = &mut self.trigger_wireframe_vb
            && *count == vertex_count
        {
            self.queue
                .write_buffer(buf, 0, bytemuck::cast_slice(&vertices));
            return;
        }
        let buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("trigger-wireframe-vb"),
                contents: bytemuck::cast_slice(&vertices),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            });
        self.trigger_wireframe_vb = Some((buffer, vertex_count));
    }

    fn pipeline_count(&self) -> usize {
        self.pipelines.len()
    }

    fn material_binding_count(&self) -> usize {
        self.material_bindings.len()
    }

    fn update_vertices(&mut self, scene: &SceneData, dirty_batches: &[usize]) {
        for &idx in dirty_batches {
            let Some(scene_batch) = scene.batches.get(idx) else {
                continue;
            };
            let Some(gpu_batch) = self.batches.get_mut(idx) else {
                continue;
            };
            let bytes = bytemuck::cast_slice(&scene_batch.vertices);
            if !bytes.is_empty() && bytes.len() as u64 <= gpu_batch.vertex_buffer.size() {
                self.queue.write_buffer(&gpu_batch.vertex_buffer, 0, bytes);
            }
            let (center, half_extents) = batch_bounds(scene_batch);
            gpu_batch.center = center;
            gpu_batch.half_extents = half_extents;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_with_options_and_collision(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        color_view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
        camera: &Camera,
        [width, height]: [u32; 2],
        diagnostic: DiagnosticMode,
        time_sec: f32,
        visibility: &RegionVisibility,
        show_triggers: bool,
        scene_lighting: Option<&SceneLighting>,
        lighting_options: LightingOptions,
        collision_mode: CollisionRenderMode,
    ) {
        if collision_mode != CollisionRenderMode::Only {
            let forward = camera.forward();
            let eye = camera.eye();
            for queue in self.draw_queues.values_mut() {
                for (index, depth) in &mut queue.transparent {
                    *depth = forward.dot(self.batches[*index].center - eye);
                }
                queue
                    .transparent
                    .sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            }
        }

        let uniforms = camera.uniforms(
            width,
            height,
            diagnostic,
            time_sec,
            scene_lighting,
            lighting_options,
        );
        let frustum_planes =
            (!lighting_options.no_cull).then(|| camera.frustum_planes(width, height));
        self.encode_pass(
            encoder,
            color_view,
            depth_view,
            &uniforms,
            visibility,
            show_triggers,
            frustum_planes.as_ref(),
            collision_mode,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        color_view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
        uniforms: &FrameUniforms,
        visibility: &RegionVisibility,
        show_triggers: bool,
        frustum_planes: Option<&[[f32; 4]; 6]>,
        collision_mode: CollisionRenderMode,
    ) {
        self.queue
            .write_buffer(&self.frame_uniform_buffer, 0, bytemuck::bytes_of(uniforms));

        let clear_scale = f64::from(1.0 - uniforms.fade_alpha.clamp(0.0, 1.0));
        let clear_color = wgpu::Color {
            r: CLEAR_COLOR.r * clear_scale,
            g: CLEAR_COLOR.g * clear_scale,
            b: CLEAR_COLOR.b * clear_scale,
            a: CLEAR_COLOR.a,
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("viewer-render-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear_color),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });

        pass.set_bind_group(0, &self.frame_bind_group, &[]);
        if collision_mode != CollisionRenderMode::Only {
            let mut current_pipeline = None;
            let mut current_binding = None;
            let indices = self.draw_queues.values().flat_map(|queue| {
                queue
                    .solid
                    .iter()
                    .copied()
                    .chain(queue.transparent.iter().map(|&(index, _)| index))
            });
            for index in indices {
                let batch = &self.batches[index];
                if !visibility.is_batch_visible(batch.region_index) {
                    continue;
                }
                if let Some(planes) = frustum_planes
                    && !batch.skip_frustum_cull
                    && !aabb_intersects_frustum(
                        batch.center.to_array(),
                        batch.half_extents.to_array(),
                        planes,
                    )
                {
                    continue;
                }
                if current_pipeline != Some(batch.pipeline) {
                    pass.set_pipeline(&self.pipelines[&batch.pipeline]);
                    current_pipeline = Some(batch.pipeline);
                }
                if current_binding != Some(batch.material_binding) {
                    pass.set_bind_group(1, &self.material_bindings[batch.material_binding], &[]);
                    current_binding = Some(batch.material_binding);
                }
                pass.set_vertex_buffer(0, batch.vertex_buffer.slice(..));
                pass.set_index_buffer(batch.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
                let instance = index as u32;
                pass.draw_indexed(0..batch.index_count, 0, instance..instance + 1);
            }
        }

        if show_triggers && let Some((vb, vertex_count)) = &self.trigger_wireframe_vb {
            pass.set_pipeline(&self.wireframe_pipeline);
            pass.set_vertex_buffer(0, vb.slice(..));
            pass.draw(0..*vertex_count, 0..1);
        }

        if collision_mode != CollisionRenderMode::Off
            && let Some(overlay) = &self.collision_overlay
        {
            let (fill_pipeline, fill_binding) = if collision_mode == CollisionRenderMode::Only {
                (&overlay.solid_fill_pipeline, &overlay.solid_fill_bind_group)
            } else {
                (
                    &overlay.overlay_fill_pipeline,
                    &overlay.overlay_fill_bind_group,
                )
            };
            pass.set_pipeline(fill_pipeline);
            pass.set_bind_group(1, fill_binding, &[]);
            pass.set_vertex_buffer(0, overlay.fill_vertex_buffer.slice(..));
            pass.set_index_buffer(
                overlay.fill_index_buffer.slice(..),
                wgpu::IndexFormat::Uint32,
            );
            pass.draw_indexed(0..overlay.fill_index_count, 0, 0..1);

            if overlay.wireframe_index_count > 0 {
                pass.set_pipeline(&overlay.wireframe_pipeline);
                pass.set_bind_group(1, &overlay.wireframe_bind_group, &[]);
                pass.set_vertex_buffer(0, overlay.wireframe_vertex_buffer.slice(..));
                pass.set_index_buffer(
                    overlay.wireframe_index_buffer.slice(..),
                    wgpu::IndexFormat::Uint32,
                );
                pass.draw_indexed(0..overlay.wireframe_index_count, 0, 0..1);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_gpu_collision_overlay(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    pipeline_layout: &wgpu::PipelineLayout,
    material_bind_group_layout: &wgpu::BindGroupLayout,
    vertex_layouts: &[wgpu::VertexBufferLayout<'_>],
    color_format: wgpu::TextureFormat,
    fallback_view: &wgpu::TextureView,
    sampler: wgpu::Sampler,
    overlay: &crate::collision::CollisionOverlayGeometry,
) -> GpuCollisionOverlay {
    let fill_vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("collision-fill-vb"),
        contents: bytemuck::cast_slice(&overlay.fill_batch.vertices),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let fill_index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("collision-fill-ib"),
        contents: bytemuck::cast_slice(&overlay.fill_batch.indices),
        usage: wgpu::BufferUsages::INDEX,
    });
    let wireframe_vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("collision-wire-vb"),
        contents: bytemuck::cast_slice(&overlay.wireframe_batch.vertices),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let wireframe_index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("collision-wire-ib"),
        contents: bytemuck::cast_slice(&overlay.wireframe_batch.indices),
        usage: wgpu::BufferUsages::INDEX,
    });

    let make_collision_pipeline = |label: &str,
                                   topology: wgpu::PrimitiveTopology,
                                   blend: wgpu::BlendState,
                                   depth_write: bool,
                                   depth_compare: wgpu::CompareFunction,
                                   bias: wgpu::DepthBiasState| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(pipeline_layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs_main"),
                buffers: vertex_layouts,
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: depth_write,
                depth_compare,
                stencil: wgpu::StencilState::default(),
                bias,
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        })
    };

    let overlay_fill_pipeline = make_collision_pipeline(
        "collision-overlay-fill-pipeline",
        wgpu::PrimitiveTopology::TriangleList,
        wgpu::BlendState::ALPHA_BLENDING,
        false,
        wgpu::CompareFunction::LessEqual,
        wgpu::DepthBiasState {
            constant: -2,
            slope_scale: -1.0,
            clamp: 0.0,
        },
    );
    let solid_fill_pipeline = make_collision_pipeline(
        "collision-solid-fill-pipeline",
        wgpu::PrimitiveTopology::TriangleList,
        wgpu::BlendState::REPLACE,
        true,
        wgpu::CompareFunction::Less,
        wgpu::DepthBiasState::default(),
    );
    let wireframe_pipeline = make_collision_pipeline(
        "collision-wireframe-pipeline",
        wgpu::PrimitiveTopology::LineList,
        wgpu::BlendState::ALPHA_BLENDING,
        false,
        wgpu::CompareFunction::LessEqual,
        wgpu::DepthBiasState {
            constant: -4,
            slope_scale: -1.5,
            clamp: 0.0,
        },
    );

    let make_bind_group =
        |label: &str, alpha: f32, mode: MaterialMode, lighting: MaterialLighting| {
            let state = MaterialState {
                mode,
                lighting,
                ..Default::default()
            };
            let uniform = MaterialUniforms::new([1.0, 1.0, 1.0, alpha], state, false);
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: bytemuck::bytes_of(&uniform),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: material_bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(fallback_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(fallback_view),
                    },
                ],
            })
        };

    let overlay_fill_bind_group = make_bind_group(
        "collision-overlay-fill-bg",
        0.30,
        MaterialMode::AlphaBlend,
        MaterialLighting::Preview,
    );
    let solid_fill_bind_group = make_bind_group(
        "collision-solid-fill-bg",
        1.0,
        MaterialMode::Opaque,
        MaterialLighting::Preview,
    );
    let wireframe_bind_group = make_bind_group(
        "collision-wire-bg",
        0.95,
        MaterialMode::AlphaBlend,
        MaterialLighting::Unlit,
    );

    GpuCollisionOverlay {
        fill_vertex_buffer,
        fill_index_buffer,
        fill_index_count: overlay.fill_batch.indices.len() as u32,
        wireframe_vertex_buffer,
        wireframe_index_buffer,
        wireframe_index_count: overlay.wireframe_batch.indices.len() as u32,
        overlay_fill_pipeline,
        solid_fill_pipeline,
        wireframe_pipeline,
        overlay_fill_bind_group,
        solid_fill_bind_group,
        wireframe_bind_group,
    }
}

fn batch_bounds(batch: &SceneBatch) -> (Vec3, Vec3) {
    let mut positions = batch.indices.iter().filter_map(|&index| {
        let position = Vec3::from_array(batch.vertices.get(index as usize)?.position);
        position.is_finite().then_some(position)
    });
    let Some(first) = positions.next() else {
        return (Vec3::ZERO, Vec3::ZERO);
    };
    let (min, max) = positions.fold((first, first), |(min, max), position| {
        (min.min(position), max.max(position))
    });
    let center = (min + max) * 0.5;
    let half_extents = (max - min) * 0.5;
    (center, half_extents)
}

fn make_sampler(device: &wgpu::Device, settings: SamplerSettings) -> wgpu::Sampler {
    let address_mode = |mode| match mode {
        AddressMode::Repeat => wgpu::AddressMode::Repeat,
        AddressMode::Clamp => wgpu::AddressMode::ClampToEdge,
        AddressMode::MirrorRepeat => wgpu::AddressMode::MirrorRepeat,
    };
    let filter = match settings.filter {
        FilterMode::Linear => wgpu::FilterMode::Linear,
        FilterMode::Nearest => wgpu::FilterMode::Nearest,
    };
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("diffuse-sampler"),
        address_mode_u: address_mode(settings.address_u),
        address_mode_v: address_mode(settings.address_v),
        address_mode_w: wgpu::AddressMode::Repeat,
        mag_filter: filter,
        min_filter: filter,
        mipmap_filter: filter,
        ..Default::default()
    })
}

/// Render `scene` into an offscreen `Rgba8UnormSrgb` buffer using Orbit mode.
pub fn render_offscreen(
    scene: &SceneData,
    width: u32,
    height: u32,
    yaw_deg: f32,
    pitch_deg: f32,
) -> Result<Vec<u8>, ViewerError> {
    render_offscreen_with_options(
        scene,
        width,
        height,
        &CameraOptions {
            yaw_deg,
            pitch_deg,
            ..Default::default()
        },
    )
}

/// Render `scene` into an offscreen `Rgba8UnormSrgb` buffer using the provided [`CameraOptions`].
pub fn render_offscreen_with_options(
    scene: &SceneData,
    width: u32,
    height: u32,
    options: &CameraOptions,
) -> Result<Vec<u8>, ViewerError> {
    render_offscreen_with_materials(scene, width, height, options, &MaterialSettings::default())
}

/// Render an offscreen `Rgba8UnormSrgb` image with explicit per-batch material overrides.
pub fn render_offscreen_with_materials(
    scene: &SceneData,
    width: u32,
    height: u32,
    options: &CameraOptions,
    materials: &MaterialSettings,
) -> Result<Vec<u8>, ViewerError> {
    let camera = Camera::from_options(scene, options);
    render_offscreen_with_camera(
        scene,
        width,
        height,
        &camera,
        materials,
        DiagnosticMode::Lit,
    )
}

/// Render an offscreen `Rgba8UnormSrgb` image with a prepared camera and render settings.
pub fn render_offscreen_with_camera(
    scene: &SceneData,
    width: u32,
    height: u32,
    camera: &Camera,
    materials: &MaterialSettings,
    diagnostic: DiagnosticMode,
) -> Result<Vec<u8>, ViewerError> {
    render_offscreen_with_stats(scene, width, height, camera, materials, diagnostic)
        .map(|(pixels, _)| pixels)
}

/// GPU resource counts for the selected scene and render settings.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RenderStats {
    pub pipeline_count: usize,
    pub material_binding_count: usize,
    /// Referenced scene textures uploaded, excluding the 1×1 fallback.
    pub uploaded_textures: usize,
    /// RGBA8 mip payload bytes uploaded, including the 4-byte fallback.
    pub texture_bytes: usize,
}

/// Render offscreen and report the number of distinct pipelines and material bindings used.
pub fn render_offscreen_with_stats(
    scene: &SceneData,
    width: u32,
    height: u32,
    camera: &Camera,
    materials: &MaterialSettings,
    diagnostic: DiagnosticMode,
) -> Result<(Vec<u8>, RenderStats), ViewerError> {
    render_offscreen_with_stats_at_time(scene, width, height, camera, materials, diagnostic, 0.0)
}

/// Render offscreen at a specific animation `time_sec` and report resource counts.
pub fn render_offscreen_with_stats_at_time(
    scene: &SceneData,
    width: u32,
    height: u32,
    camera: &Camera,
    materials: &MaterialSettings,
    diagnostic: DiagnosticMode,
    time_sec: f32,
) -> Result<(Vec<u8>, RenderStats), ViewerError> {
    render_offscreen_with_region_options(
        scene,
        width,
        height,
        camera,
        materials,
        diagnostic,
        time_sec,
        &RegionRenderOptions::default(),
    )
}

/// Render offscreen with regional visibility filtering and optional trigger wireframes.
#[allow(clippy::too_many_arguments)]
pub fn render_offscreen_with_region_options(
    scene: &SceneData,
    width: u32,
    height: u32,
    camera: &Camera,
    materials: &MaterialSettings,
    diagnostic: DiagnosticMode,
    time_sec: f32,
    region_options: &RegionRenderOptions,
) -> Result<(Vec<u8>, RenderStats), ViewerError> {
    render_offscreen_with_lighting_options(
        scene,
        width,
        height,
        camera,
        materials,
        diagnostic,
        time_sec,
        region_options,
        LightingOptions::default(),
    )
}

/// Render offscreen with optional collision overlay or collision-only visualization.
#[allow(clippy::too_many_arguments)]
pub fn render_offscreen_with_collision(
    scene: &SceneData,
    width: u32,
    height: u32,
    camera: &Camera,
    materials: &MaterialSettings,
    diagnostic: DiagnosticMode,
    time_sec: f32,
    collision_mode: CollisionRenderMode,
) -> Result<(Vec<u8>, RenderStats), ViewerError> {
    render_offscreen_with_all_options(
        scene,
        width,
        height,
        camera,
        materials,
        diagnostic,
        time_sec,
        &RegionRenderOptions::default(),
        LightingOptions::default(),
        collision_mode,
    )
}

/// Render offscreen with regional visibility filtering and explicit lighting/fog options.
#[allow(clippy::too_many_arguments)]
pub fn render_offscreen_with_lighting_options(
    scene: &SceneData,
    width: u32,
    height: u32,
    camera: &Camera,
    materials: &MaterialSettings,
    diagnostic: DiagnosticMode,
    time_sec: f32,
    region_options: &RegionRenderOptions,
    lighting_options: LightingOptions,
) -> Result<(Vec<u8>, RenderStats), ViewerError> {
    render_offscreen_with_all_options(
        scene,
        width,
        height,
        camera,
        materials,
        diagnostic,
        time_sec,
        region_options,
        lighting_options,
        CollisionRenderMode::Off,
    )
}

/// Render offscreen with full region, lighting/fog, and collision overlay options.
#[allow(clippy::too_many_arguments)]
pub fn render_offscreen_with_all_options(
    scene: &SceneData,
    width: u32,
    height: u32,
    camera: &Camera,
    materials: &MaterialSettings,
    diagnostic: DiagnosticMode,
    time_sec: f32,
    region_options: &RegionRenderOptions,
    lighting_options: LightingOptions,
    collision_mode: CollisionRenderMode,
) -> Result<(Vec<u8>, RenderStats), ViewerError> {
    if width == 0 || height == 0 {
        return Err(ViewerError::InvalidDimensions { width, height });
    }
    let visibility =
        RegionVisibility::from_scene_and_options(scene, region_options, camera.eye().to_array())?;

    let (_instance, adapter) = create_instance_and_adapter(None)?;
    let (device, queue) = pollster::block_on(adapter.request_device(
        &wgpu::DeviceDescriptor {
            label: Some("back2frights-viewer-offscreen"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            memory_hints: wgpu::MemoryHints::default(),
        },
        None,
    ))?;

    let color_format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut renderer =
        GpuRenderer::new_with_materials(device, queue, scene, color_format, materials);
    if region_options.show_triggers {
        renderer.update_trigger_wireframes(scene, &visibility);
    }

    let color_tex = renderer.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("offscreen-color"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: color_format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let depth_view = create_depth_view(&renderer.device, width, height);

    let unpadded_bytes_per_row = width * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_bytes_per_row = unpadded_bytes_per_row.div_ceil(align) * align;
    let readback_size = u64::from(padded_bytes_per_row) * u64::from(height);

    let readback_buffer = renderer.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("offscreen-readback"),
        size: readback_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut encoder = renderer
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("offscreen-encoder"),
        });
    renderer.encode_with_options_and_collision(
        &mut encoder,
        &color_view,
        &depth_view,
        camera,
        [width, height],
        diagnostic,
        time_sec,
        &visibility,
        region_options.show_triggers,
        scene.scene_lighting.as_ref(),
        lighting_options,
        collision_mode,
    );
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &color_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback_buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_bytes_per_row),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    renderer.queue.submit(Some(encoder.finish()));

    let slice = readback_buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    renderer.device.poll(wgpu::Maintain::Wait);
    rx.recv()
        .map_err(|_| ViewerError::ReadbackChannelClosed)??;

    let mapped = slice.get_mapped_range();
    let mut pixels = Vec::with_capacity((unpadded_bytes_per_row * height) as usize);
    for row in 0..height as usize {
        let start = row * padded_bytes_per_row as usize;
        let end = start + unpadded_bytes_per_row as usize;
        pixels.extend_from_slice(&mapped[start..end]);
    }
    drop(mapped);
    readback_buffer.unmap();

    Ok((
        pixels,
        RenderStats {
            pipeline_count: renderer.pipeline_count(),
            material_binding_count: renderer.material_binding_count(),
            uploaded_textures: renderer.uploaded_textures,
            texture_bytes: renderer.texture_bytes,
        },
    ))
}

/// Write tightly packed RGBA8 pixel data to a PNG file.
pub fn write_png(
    path: impl AsRef<Path>,
    width: u32,
    height: u32,
    rgba_bytes: &[u8],
) -> Result<(), ViewerError> {
    let expected = (width as usize) * (height as usize) * 4;
    if rgba_bytes.len() != expected {
        return Err(ViewerError::PixelBufferSize {
            width,
            height,
            expected,
            actual: rgba_bytes.len(),
        });
    }
    let file = File::create(path)?;
    let writer = BufWriter::new(file);
    let mut encoder = png::Encoder::new(writer, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut png_writer = encoder.write_header()?;
    png_writer.write_image_data(rgba_bytes)?;
    Ok(())
}

/// Open an interactive native window to inspect `scene` in Orbit mode.
pub fn run_window(
    scene: SceneData,
    width: u32,
    height: u32,
    yaw_deg: f32,
    pitch_deg: f32,
    max_frames: Option<u32>,
) -> Result<(), ViewerError> {
    run_window_with_options(
        scene,
        width,
        height,
        &CameraOptions {
            yaw_deg,
            pitch_deg,
            ..Default::default()
        },
        max_frames,
    )
}

/// Open an interactive native window to inspect `scene` with the provided [`CameraOptions`].
pub fn run_window_with_options(
    scene: SceneData,
    width: u32,
    height: u32,
    options: &CameraOptions,
    max_frames: Option<u32>,
) -> Result<(), ViewerError> {
    run_window_with_render_options(
        scene,
        width,
        height,
        &WindowOptions {
            camera: options.clone(),
            max_frames,
            ..Default::default()
        },
    )
}

/// Settings for an interactive viewer session.
#[derive(Clone, Debug, Default)]
pub struct WindowOptions {
    pub camera: CameraOptions,
    pub orbit: OrbitOptions,
    pub max_frames: Option<u32>,
    /// Continuously draw and report frame timings, scene counts, and camera pose.
    pub diagnostics: bool,
    pub materials: MaterialSettings,
    pub provenance: SceneProvenance,
    pub diagnostic_mode: DiagnosticMode,
    pub collision_mode: CollisionRenderMode,
    pub level_stats: Option<LevelLoadStats>,
    pub time_sec: f32,
    pub animation: Option<AnimatedModel>,
    pub skewing: Option<SkewingAnimator>,
    pub cutscene: Option<CutscenePlayer>,
    pub sound_dir: Option<PathBuf>,
    pub regions: RegionRenderOptions,
    pub lighting: LightingOptions,
    pub no_vsync: bool,
}

/// Open an interactive native window with custom camera and diagnostic settings.
pub fn run_window_with_render_options(
    mut scene: SceneData,
    width: u32,
    height: u32,
    options: &WindowOptions,
) -> Result<(), ViewerError> {
    if width == 0 || height == 0 {
        return Err(ViewerError::InvalidDimensions { width, height });
    }
    if let Some(anim) = &options.animation
        && anim.active_clip().is_some()
    {
        anim.apply_to_scene(&mut scene)?;
    }
    if let Some(skewing) = &options.skewing {
        skewing.apply_at_time(&mut scene, options.time_sec);
    }

    let event_loop = EventLoop::new()?;
    let mut app = ViewerApp::new(scene, width, height, options)?;
    event_loop.run_app(&mut app)?;
    if let (Some(diagnostics), Some(state)) = (&mut app.diagnostics, &app.state) {
        diagnostics.report(
            state,
            &app.scene,
            &app.camera,
            app.diagnostic_mode,
            app.level_stats,
            &app.region_visibility,
        );
    }
    if let Some(err) = app.fatal_error {
        return Err(err);
    }
    Ok(())
}

struct WindowState {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    depth_view: wgpu::TextureView,
    renderer: GpuRenderer,
}

/// Counts of geometry and textures submitted by the viewer.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SceneCounts {
    pub draws: usize,
    pub triangles: usize,
    pub vertices: usize,
    pub textures: usize,
}

impl SceneCounts {
    /// Count submitted scene geometry, before GPU clipping and culling.
    pub fn from_scene(scene: &SceneData) -> Self {
        Self::from_scene_with_visibility(scene, &RegionVisibility::All)
    }

    /// Count submitted scene geometry filtered by `visibility`.
    pub fn from_scene_with_visibility(scene: &SceneData, visibility: &RegionVisibility) -> Self {
        let mut draws = 0usize;
        let mut triangles = 0usize;
        let mut vertices = 0usize;
        for batch in &scene.batches {
            if !visibility.is_batch_visible(batch.region_index) {
                continue;
            }
            draws += 1;
            triangles += batch.indices.len() / 3;
            vertices += batch.vertices.len();
        }
        Self {
            draws,
            triangles,
            vertices,
            textures: scene.textures.len(),
        }
    }
}

#[derive(Default)]
struct FrameTiming {
    presented_frames: u32,
    intervals: u32,
    elapsed: std::time::Duration,
    render_elapsed: std::time::Duration,
    last_present: Option<Instant>,
}

impl FrameTiming {
    fn record(&mut self, started: Instant, presented: Instant) {
        self.presented_frames += 1;
        self.render_elapsed += presented.duration_since(started);
        if let Some(last_present) = self.last_present.replace(presented) {
            self.intervals += 1;
            self.elapsed += presented.duration_since(last_present);
        }
    }

    fn take_report(&mut self) -> Option<FrameReport> {
        if self.presented_frames == 0 {
            return None;
        }
        let interval_ms = (self.intervals > 0 && !self.elapsed.is_zero())
            .then(|| self.elapsed.as_secs_f64() * 1_000.0 / f64::from(self.intervals));
        let report = FrameReport {
            frames: self.presented_frames,
            interval_ms,
            render_ms: self.render_elapsed.as_secs_f64() * 1_000.0
                / f64::from(self.presented_frames),
        };
        *self = Self {
            last_present: self.last_present,
            ..Default::default()
        };
        Some(report)
    }
}

struct FrameReport {
    frames: u32,
    interval_ms: Option<f64>,
    render_ms: f64,
}

struct WindowDiagnostics {
    timing: FrameTiming,
}

impl WindowDiagnostics {
    fn new(_scene: &SceneData) -> Self {
        Self {
            timing: FrameTiming::default(),
        }
    }

    fn report(
        &mut self,
        state: &WindowState,
        scene: &SceneData,
        camera: &Camera,
        diagnostic: DiagnosticMode,
        level_stats: Option<&LevelLoadStats>,
        region_visibility: &RegionVisibility,
    ) {
        let Some(report) = self.timing.take_report() else {
            return;
        };
        let fps = report
            .interval_ms
            .map_or_else(|| "n/a".into(), |ms| format!("{:.1}", 1_000.0 / ms));
        let frame_ms = report
            .interval_ms
            .map_or_else(|| "n/a".into(), |ms| format!("{ms:.2}"));
        let SceneCounts {
            draws,
            triangles,
            vertices,
            textures,
        } = SceneCounts::from_scene_with_visibility(scene, region_visibility);
        let name = &scene.model_name;
        let [x, y, z] = camera.eye().to_array();
        let mode = camera.mode();
        let diagnostic = diagnostic.name();
        let (yaw, pitch) = (camera.yaw_deg(), camera.pitch_deg());
        let (width, height) = (state.config.width, state.config.height);
        let pipelines = state.renderer.pipeline_count();
        let material_bindings = state.renderer.material_binding_count();
        let uploaded = state.renderer.uploaded_textures;
        let texture_bytes = state.renderer.texture_bytes;
        let level = level_stats.map_or_else(String::new, |level| {
            let total_regions = scene.region_names.len();
            if total_regions > 0 && region_visibility.active_regions().is_some() {
                let active = region_visibility.active_region_count(total_regions);
                format!(
                    " regions={active}/{total_regions} (loaded={}) placed_instances={}",
                    level.regions_loaded, level.placed_instances
                )
            } else {
                format!(
                    " regions={} placed_instances={}",
                    level.regions_loaded, level.placed_instances
                )
            }
        });
        eprintln!(
            "Viewer frames={} fps={fps} frame_ms={frame_ms} cpu_render_ms={:.2} view={diagnostic} viewport={width}x{height} draws={draws} triangles={triangles} vertices={vertices} textures={textures} uploaded_textures={uploaded} texture_bytes={texture_bytes} pipelines={pipelines} material_bindings={material_bindings}{level} camera={mode:?} eye=({x:.3},{y:.3},{z:.3}) yaw={yaw:.2} pitch={pitch:.2}",
            report.frames, report.render_ms
        );
        state.window.set_title(&format!(
            "Back2Frights Viewer — {name} | {fps} FPS | {draws} draws | {triangles} tris | {mode:?} | {diagnostic}"
        ));
    }
}

struct ViewerApp<'options> {
    scene: SceneData,
    width: u32,
    height: u32,
    camera: Camera,
    max_frames: Option<u32>,
    rendered_frames: u32,
    left_mouse_down: bool,
    right_mouse_down: bool,
    held_keys: HashSet<KeyCode>,
    last_cursor: Option<(f64, f64)>,
    last_tick: Instant,
    diagnostics: Option<WindowDiagnostics>,
    materials: &'options MaterialSettings,
    provenance: &'options SceneProvenance,
    level_stats: Option<&'options LevelLoadStats>,
    diagnostic_mode: DiagnosticMode,
    collision_mode: CollisionRenderMode,
    elapsed_time: f32,
    animation: Option<AnimatedModel>,
    skewing: Option<SkewingAnimator>,
    cutscene: Option<CutscenePlayer>,
    cutscene_audio_started: bool,
    audio: AudioPlayer,
    region_visibility: RegionVisibility,
    show_triggers: bool,
    lighting: LightingOptions,
    no_vsync: bool,
    state: Option<WindowState>,
    fatal_error: Option<ViewerError>,
}

impl<'options> ViewerApp<'options> {
    fn new(
        scene: SceneData,
        width: u32,
        height: u32,
        options: &'options WindowOptions,
    ) -> Result<Self, ViewerError> {
        let camera = Camera::from_options_with_orbit(&scene, &options.camera, &options.orbit);
        let region_visibility = RegionVisibility::from_scene_and_options(
            &scene,
            &options.regions,
            camera.eye().to_array(),
        )?;
        let diagnostics = options.diagnostics.then(|| WindowDiagnostics::new(&scene));
        Ok(Self {
            scene,
            width,
            height,
            camera,
            max_frames: options.max_frames,
            rendered_frames: 0,
            left_mouse_down: false,
            right_mouse_down: false,
            held_keys: HashSet::new(),
            last_cursor: None,
            last_tick: Instant::now(),
            diagnostics,
            materials: &options.materials,
            provenance: &options.provenance,
            level_stats: options.level_stats.as_ref(),
            diagnostic_mode: options.diagnostic_mode,
            collision_mode: options.collision_mode,
            elapsed_time: if options.time_sec.is_finite() {
                options.time_sec
            } else {
                0.0
            },
            animation: options.animation.clone(),
            skewing: options.skewing.clone(),
            cutscene: options.cutscene.clone(),
            cutscene_audio_started: false,
            audio: AudioPlayer::new(options.sound_dir.clone()),
            region_visibility,
            show_triggers: options.regions.show_triggers,
            lighting: options.lighting,
            no_vsync: options.no_vsync,
            state: None,
            fatal_error: None,
        })
    }

    fn is_dragging(&self) -> bool {
        match self.camera.mode() {
            CameraMode::Orbit => self.left_mouse_down,
            CameraMode::FreeFly | CameraMode::Walk => self.left_mouse_down || self.right_mouse_down,
        }
    }

    fn request_redraw(&self) {
        if let Some(state) = &self.state {
            state.window.request_redraw();
        }
    }

    fn init_window(&mut self, event_loop: &ActiveEventLoop) -> Result<(), ViewerError> {
        let attrs = Window::default_attributes()
            .with_title(self.window_title())
            .with_inner_size(PhysicalSize::new(self.width, self.height));
        let window = Arc::new(event_loop.create_window(attrs)?);

        let (_instance, surface, adapter) = create_surface_and_adapter(window.clone())?;

        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("back2frights-viewer-window"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                memory_hints: wgpu::MemoryHints::default(),
            },
            None,
        ))?;

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(wgpu::TextureFormat::is_srgb)
            .unwrap_or(caps.formats[0]);

        let size = window.inner_size();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: if self.no_vsync {
                wgpu::PresentMode::AutoNoVsync
            } else {
                wgpu::PresentMode::AutoVsync
            },
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        let depth_view = create_depth_view(&device, config.width, config.height);
        let mut renderer = GpuRenderer::new_with_materials(
            device,
            queue,
            &self.scene,
            config.format,
            self.materials,
        );
        if self.show_triggers {
            renderer.update_trigger_wireframes(&self.scene, &self.region_visibility);
        }

        window.request_redraw();
        self.state = Some(WindowState {
            window,
            surface,
            config,
            depth_view,
            renderer,
        });
        Ok(())
    }

    fn resize(&mut self, size: PhysicalSize<u32>) {
        if let Some(state) = &mut self.state {
            let width = size.width.max(1);
            let height = size.height.max(1);
            state.config.width = width;
            state.config.height = height;
            state
                .surface
                .configure(&state.renderer.device, &state.config);
            state.depth_view = create_depth_view(&state.renderer.device, width, height);
            state.window.request_redraw();
        }
    }

    fn render_frame(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32().min(0.1);
        self.last_tick = now;
        self.elapsed_time += dt;
        match self.camera.mode() {
            CameraMode::Orbit if self.camera.turntable => {
                self.camera.yaw_deg = (self.camera.yaw_deg + dt * 45.0) % 360.0;
            }
            CameraMode::FreeFly => {
                self.camera.apply_free_fly_movement(&self.held_keys, dt);
            }
            CameraMode::Walk => {
                self.camera.apply_walk_movement(
                    &self.held_keys,
                    dt,
                    self.scene.collision_world.as_ref(),
                );
            }
            _ => {}
        }

        let (transitions, trigger_visual_changed) = self
            .region_visibility
            .update_eye(self.camera.eye().to_array());
        if !transitions.is_empty() {
            for tr in &transitions {
                let region_name = self
                    .scene
                    .region_names
                    .get(tr.region_index)
                    .map_or("?", String::as_str);
                eprintln!(
                    "Region '{}' {:?} ({:?}) -> {}",
                    region_name,
                    tr.action,
                    tr.event,
                    if tr.now_active { "active" } else { "inactive" }
                );
            }
        }

        let Some(state) = &mut self.state else {
            return;
        };
        if trigger_visual_changed && self.show_triggers {
            state
                .renderer
                .update_trigger_wireframes(&self.scene, &self.region_visibility);
        }

        if let Some(anim) = &mut self.animation
            && anim.advance(dt)
        {
            if let Err(err) = anim.apply_to_scene(&mut self.scene) {
                self.fatal_error = Some(err);
                event_loop.exit();
                return;
            }
            state
                .renderer
                .update_vertices(&self.scene, anim.animated_scene_batches());
        }
        if let Some(skewing) = &self.skewing {
            skewing.apply_at_time(&mut self.scene, self.elapsed_time);
            state
                .renderer
                .update_vertices(&self.scene, skewing.dirty_batches());
        }
        if let Some(cutscene) = &mut self.cutscene {
            if !self.cutscene_audio_started {
                self.cutscene_audio_started = true;
                let audio_path = cutscene
                    .audio_stream_file()
                    .and_then(|filename| self.audio.resolve_stream_file(filename))
                    .or_else(|| self.audio.resolve_by_audio_hash(cutscene.audio_hash()));
                if let Some(path) = audio_path {
                    self.audio.play_file(&path);
                }
            }
            match cutscene.apply_at_time(&mut self.scene, self.elapsed_time) {
                Ok((frame, cam_pose, dirty)) => {
                    self.camera.set_cutscene_pose(Some(cam_pose));
                    self.camera.set_fade_alpha(frame.fade_alpha);
                    if !dirty.is_empty() {
                        state.renderer.update_vertices(&self.scene, &dirty);
                    }
                }
                Err(err) => {
                    self.fatal_error = Some(err);
                    event_loop.exit();
                    return;
                }
            }
        }

        let output = match state.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                state
                    .surface
                    .configure(&state.renderer.device, &state.config);
                state.window.request_redraw();
                return;
            }
            Err(wgpu::SurfaceError::Timeout) => {
                state.window.request_redraw();
                return;
            }
            Err(wgpu::SurfaceError::OutOfMemory | wgpu::SurfaceError::Other) => {
                event_loop.exit();
                return;
            }
        };

        let view = output
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder =
            state
                .renderer
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("window-encoder"),
                });
        state.renderer.encode_with_options_and_collision(
            &mut encoder,
            &view,
            &state.depth_view,
            &self.camera,
            [state.config.width, state.config.height],
            self.diagnostic_mode,
            self.elapsed_time,
            &self.region_visibility,
            self.show_triggers,
            self.scene.scene_lighting.as_ref(),
            self.lighting,
            self.collision_mode,
        );
        state.renderer.queue.submit(Some(encoder.finish()));
        output.present();

        if let Some(diagnostics) = &mut self.diagnostics {
            diagnostics.timing.record(now, Instant::now());
            if diagnostics.timing.elapsed >= std::time::Duration::from_secs(1) {
                diagnostics.report(
                    state,
                    &self.scene,
                    &self.camera,
                    self.diagnostic_mode,
                    self.level_stats,
                    &self.region_visibility,
                );
            }
        }
        self.rendered_frames = self.rendered_frames.saturating_add(1);
        if let Some(limit) = self.max_frames
            && self.rendered_frames >= limit
        {
            event_loop.exit();
            return;
        }
        let keep_animating = match self.camera.mode() {
            CameraMode::Orbit => self.camera.turntable,
            CameraMode::FreeFly => has_free_fly_movement_key(&self.held_keys),
            CameraMode::Walk => {
                has_free_fly_movement_key(&self.held_keys) || self.camera.is_walk_airborne()
            }
        };
        if keep_animating
            || self.cutscene.is_some()
            || state.renderer.has_animated_materials
            || self
                .animation
                .as_ref()
                .is_some_and(AnimatedModel::is_playing)
            || self.max_frames.is_some()
            || self.diagnostics.is_some()
        {
            state.window.request_redraw();
        }
    }

    fn sync_animation_pose(&mut self, event_loop: &ActiveEventLoop) {
        let Some(anim) = &self.animation else {
            return;
        };
        if let Err(err) = anim.apply_to_scene(&mut self.scene) {
            self.fatal_error = Some(err);
            event_loop.exit();
            return;
        }
        let dirty_batches = anim.animated_scene_batches().to_vec();
        let title = (self.diagnostics.is_none()).then(|| self.window_title());
        if let Some(state) = &mut self.state {
            state.renderer.update_vertices(&self.scene, &dirty_batches);
            if let Some(title) = title {
                state.window.set_title(&title);
            }
        }
    }

    fn print_camera(&self) {
        let Some(state) = &self.state else {
            return;
        };
        eprintln!(
            "Camera arguments {} --width={} --height={} --view={}",
            self.camera.reproduction_args(),
            state.config.width,
            state.config.height,
            self.diagnostic_mode.name(),
        );
    }

    fn inspect_camera(&self) {
        print_center_inspection_with_regions(
            &self.camera,
            &self.scene,
            self.materials,
            self.provenance,
            &self.region_visibility,
        );
    }

    fn window_title(&self) -> String {
        let name = &self.scene.model_name;
        let mut title = format!("Back2Frights Viewer — {name}");
        if let Some(anim) = &self.animation
            && let Some(clip) = anim.active_clip()
        {
            let state = if anim.is_playing() {
                "playing"
            } else {
                "paused"
            };
            title.push_str(&format!(" | clip: {} ({state})", clip.name));
        }
        if self.diagnostic_mode != DiagnosticMode::Lit {
            title.push_str(&format!(" | {}", self.diagnostic_mode.name()));
        }
        match self.collision_mode {
            CollisionRenderMode::Off => {}
            CollisionRenderMode::Overlay => title.push_str(" | Collision"),
            CollisionRenderMode::Only => title.push_str(" | CollisionOnly"),
        }
        title
    }
}

/// Report the nearest geometric center-ray hit and its available original draw metadata.
pub fn print_center_inspection(
    camera: &Camera,
    scene: &SceneData,
    materials: &MaterialSettings,
    provenance: &SceneProvenance,
) {
    print_center_inspection_with_regions(
        camera,
        scene,
        materials,
        provenance,
        &RegionVisibility::All,
    );
}

/// Report the nearest visible center-ray hit filtered by `visibility`.
pub fn print_center_inspection_with_regions(
    camera: &Camera,
    scene: &SceneData,
    materials: &MaterialSettings,
    provenance: &SceneProvenance,
    visibility: &RegionVisibility,
) {
    let Some(hit) = pick_scene_filtered(
        scene,
        camera.eye().to_array(),
        camera.forward().to_array(),
        |_, batch| visibility.is_batch_visible(batch.region_index),
    ) else {
        eprintln!("Inspection center ray missed scene geometry");
        return;
    };
    let material = materials
        .batch_overrides
        .get(&hit.batch_index)
        .copied()
        .unwrap_or_default();
    eprintln!("Inspection {hit}, material {material:?}");
    if let Some(source) = provenance.source(hit.batch_index, hit.triangle_index) {
        eprintln!("Source {source}");
    }
}

impl ApplicationHandler for ViewerApp<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_none()
            && let Err(err) = self.init_window(event_loop)
        {
            self.fatal_error = Some(err);
            event_loop.exit();
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => self.resize(size),
            WindowEvent::RedrawRequested => self.render_frame(event_loop),
            WindowEvent::Focused(false) => {
                self.held_keys.clear();
                self.left_mouse_down = false;
                self.right_mouse_down = false;
                self.last_cursor = None;
            }
            WindowEvent::MouseInput { state, button, .. } => {
                match button {
                    MouseButton::Left => self.left_mouse_down = state == ElementState::Pressed,
                    MouseButton::Right => self.right_mouse_down = state == ElementState::Pressed,
                    _ => {}
                }
                if !self.is_dragging() {
                    self.last_cursor = None;
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if self.is_dragging() {
                    if let Some((prev_x, prev_y)) = self.last_cursor {
                        let dx = (position.x - prev_x) as f32;
                        let dy = (position.y - prev_y) as f32;
                        self.camera.apply_mouse_drag(dx, dy);
                        self.request_redraw();
                    }
                    self.last_cursor = Some((position.x, position.y));
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let scroll = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(pos) => (pos.y as f32) / 40.0,
                };
                self.camera.apply_mouse_wheel(scroll);
                self.request_redraw();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else {
                    return;
                };
                match event.state {
                    ElementState::Pressed => {
                        let was_moving = has_free_fly_movement_key(&self.held_keys);
                        self.held_keys.insert(code);
                        match code {
                            KeyCode::Escape => event_loop.exit(),
                            KeyCode::KeyI if !event.repeat => self.inspect_camera(),
                            KeyCode::KeyP if !event.repeat => self.print_camera(),
                            KeyCode::F3 if !event.repeat => {
                                if self.diagnostics.take().is_none() {
                                    self.diagnostics = Some(WindowDiagnostics::new(&self.scene));
                                } else if let Some(state) = &self.state {
                                    state.window.set_title(&self.window_title());
                                }
                                self.request_redraw();
                            }
                            KeyCode::KeyV if !event.repeat => {
                                self.diagnostic_mode = self.diagnostic_mode.next();
                                if self.diagnostics.is_none()
                                    && let Some(state) = &self.state
                                {
                                    state.window.set_title(&self.window_title());
                                }
                                self.request_redraw();
                            }
                            KeyCode::KeyT if !event.repeat => {
                                self.show_triggers = !self.show_triggers;
                                if self.show_triggers
                                    && let Some(state) = &mut self.state
                                {
                                    state.renderer.update_trigger_wireframes(
                                        &self.scene,
                                        &self.region_visibility,
                                    );
                                }
                                self.request_redraw();
                            }
                            KeyCode::KeyC if !event.repeat => {
                                self.collision_mode = match self.collision_mode {
                                    CollisionRenderMode::Off => CollisionRenderMode::Overlay,
                                    CollisionRenderMode::Overlay | CollisionRenderMode::Only => {
                                        CollisionRenderMode::Off
                                    }
                                };
                                if self.diagnostics.is_none()
                                    && let Some(state) = &self.state
                                {
                                    state.window.set_title(&self.window_title());
                                }
                                self.request_redraw();
                            }
                            KeyCode::KeyG if !event.repeat => {
                                self.camera
                                    .toggle_walk_mode(self.scene.collision_world.as_ref());
                                self.last_tick = Instant::now();
                                self.last_cursor = None;
                                self.request_redraw();
                            }
                            KeyCode::KeyR if !event.repeat => {
                                self.camera.reset();
                                self.request_redraw();
                            }
                            KeyCode::Tab if !event.repeat => {
                                self.camera.toggle_mode();
                                self.last_tick = Instant::now();
                                self.last_cursor = None;
                                self.request_redraw();
                            }
                            KeyCode::Space if !event.repeat => {
                                if let Some(anim) = &mut self.animation
                                    && anim.has_clips()
                                {
                                    let playing = anim.toggle_playing();
                                    if let Some(clip) = anim.active_clip() {
                                        eprintln!(
                                            "Animation {} ({}) {}",
                                            clip.name,
                                            if playing { "playing" } else { "paused" },
                                            anim.time_sec()
                                        );
                                    }
                                    self.sync_animation_pose(event_loop);
                                    self.last_tick = Instant::now();
                                    self.request_redraw();
                                } else if self.camera.mode() == CameraMode::Orbit {
                                    self.camera.turntable = !self.camera.turntable;
                                    self.last_tick = Instant::now();
                                    self.request_redraw();
                                }
                            }
                            KeyCode::BracketLeft if !event.repeat => {
                                if let Some(anim) = &mut self.animation
                                    && let Some(clip) = anim.cycle_clip(-1)
                                {
                                    eprintln!(
                                        "Selected clip '{}' ({:.3}s, {} tracks)",
                                        clip.name,
                                        clip.duration_sec,
                                        clip.tracks.len()
                                    );
                                    self.sync_animation_pose(event_loop);
                                    self.last_tick = Instant::now();
                                    self.request_redraw();
                                }
                            }
                            KeyCode::BracketRight if !event.repeat => {
                                if let Some(anim) = &mut self.animation
                                    && let Some(clip) = anim.cycle_clip(1)
                                {
                                    eprintln!(
                                        "Selected clip '{}' ({:.3}s, {} tracks)",
                                        clip.name,
                                        clip.duration_sec,
                                        clip.tracks.len()
                                    );
                                    self.sync_animation_pose(event_loop);
                                    self.last_tick = Instant::now();
                                    self.request_redraw();
                                }
                            }
                            _ => {}
                        }
                        let anim_uses_space = self
                            .animation
                            .as_ref()
                            .is_some_and(AnimatedModel::has_clips);
                        if matches!(self.camera.mode(), CameraMode::FreeFly | CameraMode::Walk)
                            && is_free_fly_movement_key(code)
                            && !(anim_uses_space && code == KeyCode::Space)
                        {
                            if !was_moving {
                                self.last_tick = Instant::now();
                            }
                            self.request_redraw();
                        }
                    }
                    ElementState::Released => {
                        self.held_keys.remove(&code);
                    }
                }
            }
            _ => {}
        }
    }
}

fn create_surface_and_adapter(
    window: Arc<Window>,
) -> Result<(wgpu::Instance, wgpu::Surface<'static>, wgpu::Adapter), ViewerError> {
    let vulkan_instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..Default::default()
    });
    if let Ok(surface) = vulkan_instance.create_surface(window.clone())
        && let Some(adapter) = request_adapter(&vulkan_instance, Some(&surface))
    {
        return Ok((vulkan_instance, surface, adapter));
    }

    let primary_instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY,
        ..Default::default()
    });
    let surface = primary_instance.create_surface(window)?;
    let adapter =
        request_adapter(&primary_instance, Some(&surface)).ok_or(ViewerError::NoAdapter)?;
    Ok((primary_instance, surface, adapter))
}

fn create_instance_and_adapter(
    surface: Option<&wgpu::Surface<'_>>,
) -> Result<(wgpu::Instance, wgpu::Adapter), ViewerError> {
    let vulkan_instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..Default::default()
    });
    if let Some(adapter) = request_adapter(&vulkan_instance, surface) {
        return Ok((vulkan_instance, adapter));
    }

    let primary_instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY,
        ..Default::default()
    });
    let adapter = request_adapter(&primary_instance, surface).ok_or(ViewerError::NoAdapter)?;
    Ok((primary_instance, adapter))
}

fn request_adapter(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
) -> Option<wgpu::Adapter> {
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: surface,
        force_fallback_adapter: false,
    }))?;
    log_adapter(&adapter);
    Some(adapter)
}

fn log_adapter(adapter: &wgpu::Adapter) {
    let info = adapter.get_info();
    eprintln!(
        "GPU adapter: {} ({:?}, {:?})",
        info.name, info.device_type, info.backend
    );
}

fn create_depth_view(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("viewer-depth"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    tex.create_view(&wgpu::TextureViewDescriptor::default())
}

fn upload_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &SceneTexture,
) -> wgpu::TextureView {
    let mip_level_count = (tex.mips.len() as u32).max(1);
    let gpu_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(&tex.name),
        size: wgpu::Extent3d {
            width: tex.width,
            height: tex.height,
            depth_or_array_layers: 1,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    for (level, rgba) in tex.mips.iter().enumerate() {
        let mip_w = (tex.width >> level).max(1);
        let mip_h = (tex.height >> level).max(1);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &gpu_tex,
                mip_level: level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(mip_w * 4),
                rows_per_image: Some(mip_h),
            },
            wgpu::Extent3d {
                width: mip_w,
                height: mip_h,
                depth_or_array_layers: 1,
            },
        );
    }

    gpu_tex.create_view(&wgpu::TextureViewDescriptor::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_scene() -> SceneData {
        SceneData {
            model_name: "Dummy".to_owned(),
            batches: vec![],
            textures: vec![],
            bounds_min: [-2.0, -2.0, -2.0],
            bounds_max: [2.0, 2.0, 2.0],
            center: [0.0, 0.0, 0.0],
            radius: 10.0,
            missing_textures: vec![],
            region_graph: None,
            region_names: vec![],
            scene_lighting: None,
            collision_world: None,
        }
    }

    #[test]
    fn custom_orbit_camera_preserves_pose_and_projection_at_reset() {
        let scene = dummy_scene();
        let mut camera = Camera::from_options_with_orbit(
            &scene,
            &CameraOptions::default(),
            &OrbitOptions {
                target: Some([-2.5, 3.0, 1.0]),
                zoom: 0.75,
            },
        );
        let view = camera.view_matrix();
        let projection = camera.proj_matrix(1280, 720);
        let flags = "--camera orbit --orbit-target=-2.5,3,1 --orbit-zoom=0.75 --yaw=35 --pitch=15";
        assert_eq!(camera.reproduction_args(), flags);

        camera.apply_mouse_wheel(3.0);
        camera.apply_mouse_drag(5.0, 2.0);
        assert_ne!(camera.view_matrix(), view);
        assert_ne!(camera.proj_matrix(1280, 720), projection);
        camera.reset();
        assert_eq!(camera.view_matrix(), view);
        assert_eq!(camera.proj_matrix(1280, 720), projection);
        assert_eq!(camera.reproduction_args(), flags);
    }

    #[test]
    fn timing_reports_render_cost_and_actual_present_intervals() {
        use std::time::Duration;

        let start = Instant::now();
        let mut timing = FrameTiming::default();
        assert!(timing.take_report().is_none());

        timing.record(start, start + Duration::from_millis(2));
        let report = timing.take_report().unwrap();
        assert_eq!(report.frames, 1);
        assert_eq!(report.interval_ms, None);
        assert!((report.render_ms - 2.0).abs() < 1e-9);

        timing.record(
            start + Duration::from_millis(15),
            start + Duration::from_millis(18),
        );
        timing.record(
            start + Duration::from_millis(30),
            start + Duration::from_millis(34),
        );
        let report = timing.take_report().unwrap();
        assert_eq!(report.frames, 2);
        assert!((report.interval_ms.unwrap() - 16.0).abs() < 1e-9);
        assert!((report.render_ms - 3.5).abs() < 1e-9);
        assert!(timing.take_report().is_none());
    }

    #[test]
    fn free_fly_default_eye_targets_scene_center() {
        let scene = dummy_scene();
        let cam = Camera::from_options(
            &scene,
            &CameraOptions {
                mode: CameraMode::FreeFly,
                yaw_deg: DEFAULT_YAW_DEG,
                pitch_deg: DEFAULT_PITCH_DEG,
                eye: None,
                move_speed: None,
            },
        );
        let to_center = (Vec3::from_array(scene.center) - cam.eye()).normalize();
        assert!((cam.forward() - to_center).length() < 1e-4);
        assert!((cam.fly_speed() - 4.0).abs() < 1e-5);
    }

    #[test]
    fn free_fly_mouse_look_wheel_and_reset() {
        let scene = dummy_scene();
        let mut cam = Camera::from_options(
            &scene,
            &CameraOptions {
                mode: CameraMode::FreeFly,
                yaw_deg: 0.0,
                pitch_deg: 0.0,
                eye: Some([0.0, 0.0, -10.0]),
                move_speed: Some(8.0),
            },
        );
        // Dragging mouse up (dy < 0) pitches view up (+Y).
        cam.apply_mouse_drag(40.0, -20.0);
        assert!((cam.yaw_deg() - 10.0).abs() < 1e-5);
        assert!((cam.pitch_deg() - 5.0).abs() < 1e-5);
        assert!(cam.forward().y > 0.0);

        cam.apply_mouse_wheel(2.0);
        assert!(cam.fly_speed() > 8.0);
        for _ in 0..4 {
            cam.apply_mouse_wheel(-100.0);
        }
        assert!((cam.fly_speed() - 0.5).abs() < 1e-5);

        let mut keys = HashSet::new();
        keys.insert(KeyCode::KeyS);
        assert!(cam.apply_free_fly_movement(&keys, 1.0));
        assert!(cam.eye().z < -10.0);

        cam.reset();
        assert_eq!(cam.mode(), CameraMode::FreeFly);
        assert!((cam.eye() - Vec3::new(0.0, 0.0, -10.0)).length() < 1e-5);
        assert!((cam.yaw_deg()).abs() < 1e-5);
        assert!((cam.pitch_deg()).abs() < 1e-5);
        assert!((cam.fly_speed() - 8.0).abs() < 1e-5);
    }

    #[test]
    fn frustum_culling_rejects_outside_and_accepts_visible_aabbs() {
        let scene = dummy_scene();
        let cam = Camera::from_options(
            &scene,
            &CameraOptions {
                mode: CameraMode::FreeFly,
                yaw_deg: 0.0,
                pitch_deg: 0.0,
                eye: Some([0.0, 0.0, 0.0]),
                move_speed: None,
            },
        );
        let planes = cam.frustum_planes(1024, 768);
        // Box directly ahead along +Z is visible.
        assert!(aabb_intersects_frustum(
            [0.0, 0.0, 10.0],
            [1.0, 1.0, 1.0],
            &planes
        ));
        // Box directly behind camera (-Z) is culled.
        assert!(!aabb_intersects_frustum(
            [0.0, 0.0, -10.0],
            [1.0, 1.0, 1.0],
            &planes
        ));
        // Box far to the right outside the horizontal FOV is culled.
        assert!(!aabb_intersects_frustum(
            [500.0, 0.0, 10.0],
            [1.0, 1.0, 1.0],
            &planes
        ));
    }
}
