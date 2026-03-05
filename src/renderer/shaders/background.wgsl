struct Uniforms {
    time: f32,
    opacity: f32,
    noise_strength: f32,
    _padding: f32,
}

@group(0) @binding(0)
var<uniform> u: Uniforms;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VertexOutput {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var uv = array<vec2<f32>, 3>(
        vec2<f32>(0.0, 1.0),
        vec2<f32>(2.0, 1.0),
        vec2<f32>(0.0, -1.0),
    );

    var out: VertexOutput;
    out.position = vec4<f32>(pos[idx], 0.0, 1.0);
    out.uv = uv[idx];
    return out;
}

fn hash2(p: vec2<f32>) -> f32 {
    let h = dot(p, vec2<f32>(127.1, 311.7));
    return fract(sin(h) * 43758.5453123);
}

@fragment
fn fs_main(v: VertexOutput) -> @location(0) vec4<f32> {
    let uv = v.uv;
    let center = uv - vec2<f32>(0.5, 0.5);

    let band = 0.015 * sin(uv.y * 1200.0 + u.time * 2.1);
    let pulse = 0.012 * sin((uv.x + uv.y) * 17.0 - u.time * 0.7);

    let n = (hash2(uv * 930.0 + vec2<f32>(u.time * 7.0, -u.time * 4.0)) - 0.5) * u.noise_strength;

    let vignette = 1.0 - smoothstep(0.20, 0.75, dot(center, center));

    let navy = vec3<f32>(0.018, 0.040, 0.078);
    let cyan = vec3<f32>(0.040, 0.160, 0.210);
    let amber = vec3<f32>(0.210, 0.130, 0.030);

    let sweep = smoothstep(-0.5, 1.2, uv.x + uv.y * 0.25 + sin(u.time * 0.15) * 0.1);
    let base = mix(navy, cyan, sweep);
    let glow = mix(vec3<f32>(0.0), amber, smoothstep(0.35, 0.95, uv.x) * 0.14);

    let color = (base + glow + band + pulse + n) * (0.88 + vignette * 0.12);
    return vec4<f32>(color, u.opacity);
}
