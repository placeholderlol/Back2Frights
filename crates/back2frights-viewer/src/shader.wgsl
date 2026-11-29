struct FrameUniforms {
    view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
};

struct MaterialUniforms {
    diffuse_color: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> frame: FrameUniforms;

@group(1) @binding(0)
var<uniform> material: MaterialUniforms;

@group(1) @binding(1)
var diffuse_tex: texture_2d<f32>;

@group(1) @binding(2)
var diffuse_sampler: sampler;

struct VertexInput {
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
};

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = frame.view_proj * vec4<f32>(in.position, 1.0);
    out.world_pos = in.position;
    out.normal = in.normal;
    out.uv = in.uv;
    out.color = in.color;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let tex = textureSample(diffuse_tex, diffuse_sampler, in.uv);
    let alpha = tex.a * material.diffuse_color.a;
    if alpha < 0.25 {
        discard;
    }

    let albedo = tex.rgb * material.diffuse_color.rgb * in.color.rgb;

    let n_len = length(in.normal);
    let n = select(vec3<f32>(0.0, 1.0, 0.0), in.normal / n_len, n_len > 1e-5);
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
    return vec4<f32>(lit, 1.0);
}
