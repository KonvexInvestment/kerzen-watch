// Rechtecke in physischen Pixeln als Instanzen (Plan S2.2).
// Je Instanz: Rechteck (x, y, w, h) mit ganzzahligen Kanten und eine Farbe,
// schon linear, damit das sRGB-Ziel genau das gewünschte Byte speichert.

struct Screen {
    size: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> screen: Screen;

struct VsOut {
    @location(1) @interpolate(flat) rect: vec4<f32>,
    @location(2) @interpolate(flat) radius: f32,
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(flat) color: vec4<f32>,
};

@vertex
fn vs(
    @builtin(vertex_index) vi: u32,
    @location(0) rect: vec4<f32>,
    @location(1) color: vec4<f32>,
    @location(2) radius: f32,
) -> VsOut {
    // Dreiecksstreifen: (0, 0), (1, 0), (0, 1), (1, 1)
    let corner = vec2<f32>(f32(vi & 1u), f32(vi >> 1u));
    let px = rect.xy + corner * rect.zw;
    let ndc = vec2<f32>(px.x / screen.size.x * 2.0 - 1.0, 1.0 - px.y / screen.size.y * 2.0);
    var out: VsOut;
    out.pos = vec4<f32>(ndc, 0.0, 1.0);
    out.color = color;
    out.rect = rect;
    out.radius = min(radius, min(rect.z, rect.w) * 0.5);
    return out;
}

@fragment
fn fs(in: VsOut) -> @location(0) vec4<f32> {
    // Kerzen und Achsen unverändert bis an die ganzzahligen Kanten.
    if in.radius == 0.0 { return in.color; }
    let half_size = in.rect.zw * 0.5;
    let q = abs(in.pos.xy - in.rect.xy - half_size) - half_size + vec2<f32>(in.radius);
    let d = length(max(q, vec2<f32>(0.0))) - in.radius;
    return vec4<f32>(in.color.rgb, clamp(0.5 - d, 0.0, 1.0));
}
