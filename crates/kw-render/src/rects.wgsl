// Rechtecke in physischen Pixeln als Instanzen (Plan S2.2).
// Je Instanz: Rechteck (x, y, w, h) mit ganzzahligen Kanten und eine Farbe,
// schon linear, damit das sRGB-Ziel genau das gewünschte Byte speichert.

struct Screen {
    size: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> screen: Screen;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(flat) color: vec4<f32>,
};

@vertex
fn vs(
    @builtin(vertex_index) vi: u32,
    @location(0) rect: vec4<f32>,
    @location(1) color: vec4<f32>,
) -> VsOut {
    // Dreiecksstreifen: (0, 0), (1, 0), (0, 1), (1, 1)
    let corner = vec2<f32>(f32(vi & 1u), f32(vi >> 1u));
    let px = rect.xy + corner * rect.zw;
    let ndc = vec2<f32>(px.x / screen.size.x * 2.0 - 1.0, 1.0 - px.y / screen.size.y * 2.0);
    var out: VsOut;
    out.pos = vec4<f32>(ndc, 0.0, 1.0);
    out.color = color;
    return out;
}

@fragment
fn fs(in: VsOut) -> @location(0) vec4<f32> {
    return in.color;
}
