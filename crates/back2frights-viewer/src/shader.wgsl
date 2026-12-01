struct FrameUniforms {
    view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
    view_z_row: vec4<f32>,
    fog_params: vec4<f32>,
    fog_colour: vec4<f32>,
    light_ambient: vec4<f32>,
    light_direction: vec4<f32>,
    light_diffuse: vec4<f32>,
    dir_zone_aabb_center: array<vec4<f32>, 4>,
    dir_zone_aabb_extent: array<vec4<f32>, 4>,
    dir_zone_ambient: array<vec4<f32>, 4>,
    dir_zone_dir: array<vec4<f32>, 4>,
    dir_zone_col: array<vec4<f32>, 4>,
    dyn_light_pos: array<vec4<f32>, 8>,
    dyn_light_dir: array<vec4<f32>, 8>,
    dyn_light_col: array<vec4<f32>, 8>,
    dyn_light_dist_atten: array<vec4<f32>, 8>,
    dyn_light_ang_atten: array<vec4<f32>, 8>,
    dyn_light_aabb_center: array<vec4<f32>, 8>,
    dyn_light_aabb_extent: array<vec4<f32>, 8>,
    diagnostic: u32,
    time_sec: f32,
    fade_alpha: f32,
    _pad1: u32,
};

struct MaterialUniforms {
    diffuse_color: vec4<f32>,
    uv_anim: vec4<f32>,
    specular_params: vec4<f32>,
    mode: u32,
    cutout_threshold: f32,
    discard_zero_alpha: u32,
    lighting: u32,
    missing_texture: u32,
    shader_kind: u32,
    reflectivity: f32,
    sky_follow_camera: u32,
};

const MATERIAL_LEGACY = 0u;
const MATERIAL_CUTOUT = 2u;
const MATERIAL_BLEND = 3u;

const SHADER_STANDARD = 0u;
const SHADER_UV_ANIM = 1u;
const SHADER_SKY = 2u;
const SHADER_SPECULAR = 3u;
const SHADER_WATER_WII = 4u;

const VIEW_LIT = 0u;
const VIEW_UNLIT = 1u;
const VIEW_NORMALS = 2u;
const VIEW_BATCHES = 3u;
const VIEW_VERTEX_COLORS = 4u;
const VIEW_UV = 5u;
const VIEW_DEPTH = 6u;
const VIEW_MISSING_TEXTURES = 7u;
const VIEW_BLEND = 8u;

@group(0) @binding(0)
var<uniform> frame: FrameUniforms;

@group(1) @binding(0)
var<uniform> material: MaterialUniforms;

@group(1) @binding(1)
var diffuse_tex: texture_2d<f32>;

@group(1) @binding(2)
var diffuse_sampler: sampler;

@group(1) @binding(3)
var secondary_tex: texture_2d<f32>;

struct VertexInput {
    @builtin(instance_index) batch_index: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) @interpolate(flat) batch_index: u32,
    @location(5) fog_factor: f32,
};

fn fmod_signed(x: vec2<f32>, period: f32) -> vec2<f32> {
    return x - trunc(x / period) * period;
}

fn quantize_uv(uv: vec2<f32>, step_uv: vec2<f32>) -> vec2<f32> {
    let qx = select(uv.x, floor(uv.x / step_uv.x) * step_uv.x, step_uv.x > 0.0);
    let qy = select(uv.y, floor(uv.y / step_uv.y) * step_uv.y, step_uv.y > 0.0);
    return vec2<f32>(qx, qy);
}

fn compute_fog_factor(world_pos: vec3<f32>) -> f32 {
    let fog_type = frame.fog_params.w;
    let inv_range = frame.fog_params.z;
    if fog_type < 0.5 || inv_range <= 0.0 {
        return 0.0;
    }
    // Matches diffuse.fxo vs_2_0 @ 0xb310: view_z = dot(world_pos, g_m44View[2])
    let view_z = dot(vec4<f32>(world_pos, 1.0), frame.view_z_row);
    if fog_type < 1.5 {
        return clamp((view_z - frame.fog_params.x) * inv_range, 0.0, 1.0);
    }
    let d = max(view_z, 0.0) * inv_range;
    if fog_type < 2.5 {
        return clamp(1.0 - exp(-d), 0.0, 1.0);
    }
    return clamp(1.0 - exp(-d * d), 0.0, 1.0);
}

struct DirectionalSample {
    ambient: vec3<f32>,
    toward_light: vec3<f32>,
    colour: vec3<f32>,
};

fn evaluate_directional_zone(world_pos: vec3<f32>) -> DirectionalSample {
    var best0 = -1;
    var best1 = -1;
    var d0 = 1e30;
    var d1 = 1e30;
    for (var i = 0; i < 4; i = i + 1) {
        if frame.dir_zone_aabb_center[i].w < 0.5 {
            continue;
        }
        let delta = world_pos - frame.dir_zone_aabb_center[i].xyz;
        if all(abs(delta) <= frame.dir_zone_aabb_extent[i].xyz) {
            let d = dot(delta, delta);
            if d < d0 {
                d1 = d0;
                best1 = best0;
                d0 = d;
                best0 = i;
            } else if d < d1 {
                d1 = d;
                best1 = i;
            }
        }
    }
    if best0 < 0 {
        return DirectionalSample(
            frame.light_ambient.rgb,
            frame.light_direction.xyz,
            frame.light_diffuse.rgb,
        );
    }
    if best1 < 0 {
        return DirectionalSample(
            frame.dir_zone_ambient[best0].rgb,
            frame.dir_zone_dir[best0].xyz,
            frame.dir_zone_col[best0].rgb,
        );
    }
    // Matches Scooby.exe 0x4b6a30: 50/50 colour blend and 90/10 direction blend.
    let blended_dir = normalize(frame.dir_zone_dir[best0].xyz * 0.9 + frame.dir_zone_dir[best1].xyz * 0.1);
    return DirectionalSample(
        mix(frame.dir_zone_ambient[best0].rgb, frame.dir_zone_ambient[best1].rgb, 0.5),
        blended_dir,
        mix(frame.dir_zone_col[best0].rgb, frame.dir_zone_col[best1].rgb, 0.5),
    );
}

fn evaluate_sh_directional(col: vec3<f32>, l: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    // Exact L2 SH irradiance matching Scooby.exe FUN_004adcf0 and diffuse.fxo vs_2_0 @ 0xb310.
    let s = (4.0 / 17.0)
        + (8.0 / 17.0) * dot(l, n)
        + (15.0 / 17.0) * (l.x * l.z * n.x * n.z + l.z * l.y * n.z * n.y + l.x * l.y * n.x * n.y)
        + (5.0 / 68.0) * (3.0 * l.z * l.z - 1.0) * (3.0 * n.z * n.z - 1.0)
        + (15.0 / 68.0) * (l.x * l.x - l.y * l.y) * (n.x * n.x - n.y * n.y);
    return col * max(s, 0.0);
}

fn evaluate_dynamic_lights(world_pos: vec3<f32>, n: vec3<f32>, is_level_geometry: bool) -> vec3<f32> {
    // Matches diffuse.fxo vs_2_0 @ 0xb310 dynamic light accumulation, gated per-fragment
    // by each light's authored AABB and m_bLightsLevel flag so camera motion never pops
    // lights on/off globally and entity-only lights never paint static terrain.
    var total = vec3<f32>(0.0);
    for (var i = 0u; i < 8u; i = i + 1u) {
        let col = frame.dyn_light_col[i].rgb;
        if col.r == 0.0 && col.g == 0.0 && col.b == 0.0 {
            continue;
        }
        if is_level_geometry && frame.dyn_light_col[i].w < 0.5 {
            continue;
        }
        if frame.dyn_light_aabb_center[i].w > 0.5
            && !all(abs(world_pos - frame.dyn_light_aabb_center[i].xyz) <= frame.dyn_light_aabb_extent[i].xyz) {
            continue;
        }
        let delta = world_pos - frame.dyn_light_pos[i].xyz;
        let dist_sq = dot(delta, delta);
        if dist_sq <= 1e-12 {
            continue;
        }
        let dist = sqrt(dist_sq);
        let l_from_light = delta / dist;
        let cos_theta = dot(frame.dyn_light_dir[i].xyz, l_from_light);
        let ang_c = frame.dyn_light_ang_atten[i].xyz;
        let ang_atten = max(ang_c.x + ang_c.y * cos_theta + ang_c.z * cos_theta * cos_theta, 0.0);
        let dist_c = frame.dyn_light_dist_atten[i].xyz;
        let denom = dist_c.x + dist_c.y * dist + dist_c.z * dist_sq;
        let dist_atten = select(0.0, 1.0 / denom, denom > 1e-6);
        let ndotl = max(-dot(n, l_from_light), 0.0);
        total += col * (ang_atten * dist_atten * ndotl);
    }
    // D3D9 vs_2_0 clamps oD1 (COLOR1) to [0, 1] before pixel shader interpolation.
    return clamp(total, vec3<f32>(0.0), vec3<f32>(1.0));
}

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var world_pos = in.position;
    var uv = in.uv;

    if material.shader_kind == SHADER_UV_ANIM {
        let scroll = quantize_uv(fmod_signed(frame.time_sec * material.uv_anim.xy, 16.0), material.uv_anim.zw);
        uv = in.uv + scroll;
    } else if material.shader_kind == SHADER_SKY {
        let scroll = fmod_signed(frame.time_sec * material.uv_anim.xy, 16.0);
        uv = quantize_uv(in.uv + scroll, material.uv_anim.zw);
    } else if material.shader_kind == SHADER_WATER_WII {
        // Matches waterwii.fxo VS: waves = (0.10, 0.10, 0.04, 20.0)
        let w_xz = world_pos.xz - trunc(world_pos.xz / 20.0) * 20.0;
        let phase = w_xz * vec2<f32>(0.10, 0.10) * frame.time_sec;
        world_pos.y += 0.04 * (sin(phase.x) + cos(phase.y));
    }

    if material.sky_follow_camera != 0u {
        world_pos = in.position + frame.camera_pos.xyz;
    }
    var clip_pos = frame.view_proj * vec4<f32>(world_pos, 1.0);
    if material.shader_kind == SHADER_SKY {
        clip_pos.z = clip_pos.w * 0.999;
    }

    var out: VertexOutput;
    out.clip_position = clip_pos;
    out.world_pos = world_pos;
    out.normal = in.normal;
    out.uv = uv;
    out.color = in.color;
    out.batch_index = in.batch_index;
    out.fog_factor = select(compute_fog_factor(world_pos), 0.0, material.shader_kind == SHADER_SKY);
    return out;
}

fn diagnostic_overlay(
    in: VertexOutput,
    normal: vec3<f32>,
    uv: vec2<f32>,
    output_alpha: f32,
) -> vec4<f32> {
    if frame.diagnostic == VIEW_NORMALS {
        return vec4<f32>(normal * 0.5 + 0.5, output_alpha);
    }
    if frame.diagnostic == VIEW_BATCHES {
        let hash = (in.batch_index + 1u) * 2654435761u;
        let rgb = vec3<u32>(hash >> 16u, hash >> 8u, hash) & vec3<u32>(255u);
        return vec4<f32>(0.2 + vec3<f32>(rgb) * (0.8 / 255.0), output_alpha);
    }
    if frame.diagnostic == VIEW_VERTEX_COLORS {
        return vec4<f32>(in.color.rgb, output_alpha);
    }
    if frame.diagnostic == VIEW_UV {
        return vec4<f32>(fract(uv), 0.0, output_alpha);
    }
    if frame.diagnostic == VIEW_DEPTH {
        let depth = sqrt(sqrt(max(1.0 - in.clip_position.z, 0.0)));
        return vec4<f32>(vec3<f32>(depth), output_alpha);
    }
    if frame.diagnostic == VIEW_MISSING_TEXTURES {
        let color = select(vec3<f32>(0.15), vec3<f32>(1.0, 0.0, 1.0), material.missing_texture != 0u);
        return vec4<f32>(color, output_alpha);
    }
    let colors = array(
        vec3<f32>(0.50, 0.50, 0.50), // Legacy
        vec3<f32>(0.10, 0.30, 0.95), // Opaque
        vec3<f32>(0.10, 0.85, 0.25), // Cutout
        vec3<f32>(0.80, 0.13, 0.68), // Straight alpha
        vec3<f32>(0.95, 0.53, 0.08), // Additive
        vec3<f32>(0.10, 0.82, 0.83), // Premultiplied
        vec3<f32>(0.48, 0.25, 0.95), // Multiply
        vec3<f32>(0.95, 0.08, 0.08), // Reverse subtract
    );
    return vec4<f32>(colors[material.mode], output_alpha);
}

fn check_alpha_discard(authored_alpha: f32, texture_alpha: f32) {
    if (material.mode == MATERIAL_LEGACY && texture_alpha < material.cutout_threshold)
        || (material.mode == MATERIAL_CUTOUT && authored_alpha < material.cutout_threshold)
        || (material.discard_zero_alpha != 0u && authored_alpha <= 0.0) {
        discard;
    }
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let n_len = length(in.normal);
    let n = select(vec3<f32>(0.0, 1.0, 0.0), in.normal / n_len, n_len > 1e-5);

    if material.shader_kind == SHADER_WATER_WII {
        // Matches waterwii.fxo: layer1_scale=0.02, layer1_scroll=(0.10, -0.015),
        // layer2_scale=0.10, layer2_scroll=(0.027, -0.02) via sin/cos preshader.
        let layer1_uv = in.world_pos.xz * 0.02 + frame.time_sec * vec2<f32>(0.10, -0.015);
        let layer2_uv = vec2<f32>(
            in.world_pos.x * 0.10 + sin(frame.time_sec) * 0.027,
            in.world_pos.z * 0.10 + cos(frame.time_sec) * 0.027,
        );
        let n_tex = textureSample(diffuse_tex, diffuse_sampler, layer2_uv).xyz * 2.0 - 1.0;
        let ref_axis = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.z) > 0.9);
        let t = normalize(cross(ref_axis, n));
        let b = cross(n, t);
        let perturbed_n = normalize(n_tex.x * t + n_tex.y * b + n_tex.z * n);

        let view_vec = normalize(in.world_pos - frame.camera_pos.xyz);
        let refl_dir = reflect(view_vec, perturbed_n);
        let refl_uv = vec2<f32>(refl_dir.x, refl_dir.z) + layer1_uv;
        let refl_tex = textureSample(secondary_tex, diffuse_sampler, refl_uv).rgb * in.color.rgb;

        let water_alpha = clamp((1.0 - abs(refl_dir.y)) * 0.2 + 0.6, 0.0, 1.0);
        check_alpha_discard(water_alpha, water_alpha);

        let output_alpha = select(1.0, water_alpha, material.mode >= MATERIAL_BLEND);
        if frame.diagnostic >= VIEW_NORMALS {
            return diagnostic_overlay(in, perturbed_n, layer1_uv, output_alpha);
        }

        var water_rgb = vec3<f32>(
            refl_tex.r * material.reflectivity,
            refl_tex.g * material.reflectivity,
            min(refl_tex.b * material.reflectivity + 0.02, 1.0),
        );
        if frame.diagnostic == VIEW_LIT {
            water_rgb = mix(water_rgb, frame.fog_colour.rgb, in.fog_factor);
        }
        water_rgb *= 1.0 - clamp(frame.fade_alpha, 0.0, 1.0);
        return vec4<f32>(water_rgb, output_alpha);
    }

    let tex = textureSample(diffuse_tex, diffuse_sampler, in.uv);
    let gloss = textureSample(secondary_tex, diffuse_sampler, in.uv);
    let texture_alpha = tex.a * material.diffuse_color.a;
    let authored_alpha = clamp(texture_alpha * in.color.a, 0.0, 1.0);
    check_alpha_discard(authored_alpha, texture_alpha);

    let output_alpha = select(1.0, authored_alpha, material.mode >= MATERIAL_BLEND);
    let albedo = tex.rgb * material.diffuse_color.rgb * in.color.rgb;
    if frame.diagnostic == VIEW_UNLIT {
        return vec4<f32>(albedo, output_alpha);
    }
    if frame.diagnostic >= VIEW_NORMALS {
        return diagnostic_overlay(in, n, in.uv, output_alpha);
    }
    if material.lighting == 1u {
        // Static unlit geometry (draw.flags & 0x0400 == 0) still receives original distance fog.
        let fogged = mix(albedo, frame.fog_colour.rgb, in.fog_factor);
        let faded = fogged * (1.0 - clamp(frame.fade_alpha, 0.0, 1.0));
        return vec4<f32>(faded, output_alpha);
    }

    let v = normalize(frame.camera_pos.xyz - in.world_pos);
    var lit: vec3<f32>;
    if frame.light_ambient.w > 0.5 {
        // Original PC diffuse.fxo ps_2_0 @ 0x1e3c & diffuse_rim.fxo:
        // Scooby.exe runs D3D9 shading in gamma/sRGB space (no SRGBTEXTURE or SRGBWRITEENABLE).
        // Our wgpu textures and render targets are sRGB-format, so evaluate the exact D3D9
        // equation in gamma space and convert the result back to linear for the sRGB target.
        let dir_zone = evaluate_directional_zone(in.world_pos);
        let sh_rgb = evaluate_sh_directional(dir_zone.colour, dir_zone.toward_light, n);
        let dyn_rgb = evaluate_dynamic_lights(in.world_pos, n, material.lighting == 2u);
        let tex_gamma = pow(max(tex.rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
        let base_light = sh_rgb * in.color.rgb * material.diffuse_color.rgb + dir_zone.ambient;
        var lit_gamma = base_light * tex_gamma + dyn_rgb;
        if material.shader_kind == SHADER_SPECULAR {
            let gloss_gamma = pow(max(gloss.rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
            let half_vec = normalize(dir_zone.toward_light + v);
            let spec = pow(max(dot(half_vec, n), 0.0), max(material.specular_params.w, 1e-4));
            lit_gamma += gloss_gamma * material.specular_params.rgb * spec;
        }
        lit = pow(max(lit_gamma, vec3<f32>(0.0)), vec3<f32>(2.2));
    } else {
        // Preview studio lighting (--studio-light)
        let key_dir = normalize(vec3<f32>(0.45, 0.80, 0.55));
        let fill_dir = normalize(vec3<f32>(-0.60, 0.25, -0.50));
        let ndotl_key = max(dot(n, key_dir), 0.0);
        let ndotl_fill = max(dot(n, fill_dir), 0.0);

        let sky_ambient = vec3<f32>(0.42, 0.45, 0.52);
        let ground_ambient = vec3<f32>(0.22, 0.20, 0.24);
        let hemi = mix(ground_ambient, sky_ambient, n.y * 0.5 + 0.5);

        let key_light = vec3<f32>(0.85, 0.82, 0.78) * ndotl_key;
        let fill_light = vec3<f32>(0.22, 0.26, 0.34) * ndotl_fill;

        let rim_factor = pow(1.0 - max(dot(n, v), 0.0), 3.0);
        let albedo_max = max(albedo.r, max(albedo.g, albedo.b));
        let rim_light = vec3<f32>(0.75, 0.85, 1.0) * (rim_factor * 0.22 * clamp(albedo_max * 2.0, 0.0, 1.0));

        lit = albedo * (hemi + key_light + fill_light) + rim_light;
        if material.shader_kind == SHADER_SPECULAR {
            let half_vec = normalize(key_dir + v);
            let spec = pow(max(dot(half_vec, n), 0.0), max(material.specular_params.w, 1e-4));
            lit += gloss.rgb * material.specular_params.rgb * spec;
        }
    }

    lit = mix(lit, frame.fog_colour.rgb, in.fog_factor);
    lit *= 1.0 - clamp(frame.fade_alpha, 0.0, 1.0);
    return vec4<f32>(lit, output_alpha);
}

struct WireframeOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_wireframe(in: VertexInput) -> WireframeOutput {
    var out: WireframeOutput;
    out.clip_position = frame.view_proj * vec4<f32>(in.position, 1.0);
    out.color = in.color;
    return out;
}

@fragment
fn fs_wireframe(in: WireframeOutput) -> @location(0) vec4<f32> {
    return in.color;
}
