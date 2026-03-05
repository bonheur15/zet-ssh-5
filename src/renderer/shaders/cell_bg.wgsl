struct Screen {
    width: f32,
    height: f32,
    _pad0: f32,
    _pad1: f32,
}

@group(0) @binding(0)
var<uniform> screen: Screen;

struct VSOut {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
}

@vertex
fn vs_main(
    @builtin(vertex_index) vertex_index: u32,
    @location(0) geom: vec4<f32>,
    @location(1) color: vec4<f32>,
) -> VSOut {
    let x = geom.x;
    let y = geom.y;
    let w = geom.z;
    let h = geom.w;

    var corner = vec2<f32>(0.0, 0.0);
    switch vertex_index {
        case 0u { corner = vec2<f32>(0.0, 0.0); }
        case 1u { corner = vec2<f32>(1.0, 0.0); }
        case 2u { corner = vec2<f32>(0.0, 1.0); }
        case 3u { corner = vec2<f32>(0.0, 1.0); }
        case 4u { corner = vec2<f32>(1.0, 0.0); }
        default { corner = vec2<f32>(1.0, 1.0); }
    }

    let px = x + corner.x * w;
    let py = y + corner.y * h;

    let ndc_x = (px / screen.width) * 2.0 - 1.0;
    let ndc_y = 1.0 - (py / screen.height) * 2.0;

    var out: VSOut;
    out.position = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.color = color;
    return out;
}

@fragment
fn fs_main(in: VSOut) -> @location(0) vec4<f32> {
    return in.color;
}
