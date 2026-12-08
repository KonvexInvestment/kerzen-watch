// Halbtransparente konvexe Vierecke in physischen Pixeln als Instanzen.
// Jede Instanz liefert vier Ecken in Umlaufrichtung (p0, p1, p2, p3), eine
// lineare RGBA-Farbe und ein Clip-Rechteck (x0, y0, x1, y1) in physischen
// Pixeln.

struct Screen {
    size: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> screen: Screen;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(flat) color: vec4<f32>,
    @location(1) @interpolate(flat) clip: vec4<f32>,
};

@vertex
fn vs(
    @builtin(vertex_index) vi: u32,
    @location(0) p01: vec4<f32>,
    @location(1) p23: vec4<f32>,
    @location(2) color: vec4<f32>,
    @location(3) clip: vec4<f32>,
) -> VsOut {
    // Dreiecksstreifen für konvexes Viereck (p0, p1, p2, p3):
    // vi 0 -> p0, vi 1 -> p1, vi 2 -> p3, vi 3 -> p2.
    var px: vec2<f32>;
    switch vi {
        case 0u: { px = p01.xy; }
        case 1u: { px = p01.zw; }
        case 2u: { px = p23.zw; }
        default: { px = p23.xy; }
    }
    let ndc = vec2<f32>(px.x / screen.size.x * 2.0 - 1.0, 1.0 - px.y / screen.size.y * 2.0);
    var out: VsOut;
    out.pos = vec4<f32>(ndc, 0.0, 1.0);
    out.color = color;
    out.clip = clip;
    return out;
}

@fragment
fn fs(in: VsOut) -> @location(0) vec4<f32> {
    if in.pos.x < in.clip.x || in.pos.y < in.clip.y
        || in.pos.x >= in.clip.z || in.pos.y >= in.clip.w
    {
        discard;
    }
    return in.color;
}
