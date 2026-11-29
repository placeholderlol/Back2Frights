struct FrameUniforms {
    view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
    diagnostic: u32,
};

struct MaterialUniforms {
    diffuse_color: vec4<f32>,
    mode: u32,
    cutout_threshold: f32,
    discard_zero_alpha: u32,
    lighting: u32,
    missing_texture: u32,
};

const MATERIAL_LEGACY = 0u;
const MATERIAL_CUTOUT = 2u;
const MATERIAL_BLEND = 3u;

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
};

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = frame.view_proj * vec4<f32>(in.position, 1.0);
    out.world_pos = in.position;
    out.normal = in.normal;
    out.uv = in.uv;
    out.color = in.color;
    out.batch_index = in.batch_index;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let tex = textureSample(diffuse_tex, diffuse_sampler, in.uv);
    let texture_alpha = tex.a * material.diffuse_color.a;
    let authored_alpha = clamp(texture_alpha * in.color.a, 0.0, 1.0);
    if (material.mode == MATERIAL_LEGACY && texture_alpha < material.cutout_threshold)
        || (material.mode == MATERIAL_CUTOUT && authored_alpha < material.cutout_threshold)
        || (material.discard_zero_alpha != 0u && authored_alpha <= 0.0) {
        discard;
    }
    let output_alpha = select(1.0, authored_alpha, material.mode >= MATERIAL_BLEND);

    let albedo = tex.rgb * material.diffuse_color.rgb * in.color.rgb;
    if frame.diagnostic == VIEW_UNLIT || (frame.diagnostic == VIEW_LIT && material.lighting != 0u) {
        return vec4<f32>(albedo, output_alpha);
    }

    let n_len = length(in.normal);
    let n = select(vec3<f32>(0.0, 1.0, 0.0), in.normal / n_len, n_len > 1e-5);
    if frame.diagnostic == VIEW_NORMALS {
        return vec4<f32>(n * 0.5 + 0.5, output_alpha);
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
        return vec4<f32>(fract(in.uv), 0.0, output_alpha);
    }
    if frame.diagnostic == VIEW_DEPTH {
        let depth = sqrt(sqrt(max(1.0 - in.clip_position.z, 0.0)));
        return vec4<f32>(vec3<f32>(depth), output_alpha);
    }
    if frame.diagnostic == VIEW_MISSING_TEXTURES {
        let color = select(vec3<f32>(0.15), vec3<f32>(1.0, 0.0, 1.0), material.missing_texture != 0u);
        return vec4<f32>(color, output_alpha);
    }
    if frame.diagnostic == VIEW_BLEND {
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

    let v = normalize(frame.camera_pos.xyz - in.world_pos);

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
    let rim_light = vec3<f32>(0.75, 0.85, 1.0) * (rim_factor * 0.22);

    let lit = albedo * (hemi + key_light + fill_light) + rim_light;
    return vec4<f32>(lit, output_alpha);
}
