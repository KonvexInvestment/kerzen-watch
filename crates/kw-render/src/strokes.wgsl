// Kantengeglättete Linien (durchgezogen oder gestrichelt) und Punkte als
// Instanzen in physischen Pixeln.
// Je Instanz: Endpunkte (x0, y0, x1, y1), Stil (width, dash, gap, 0),
// lineare RGBA-Farbe und Clip-Rechteck (x0, y0, x1, y1).

struct Screen {
    size: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> screen: Screen;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) @interpolate(flat) metrics: vec4<f32>,
    @location(2) @interpolate(flat) color: vec4<f32>,
    @location(3) @interpolate(flat) clip: vec4<f32>,
};

@vertex
fn vs(
    @builtin(vertex_index) vi: u32,
    @location(0) endpoints: vec4<f32>,
    @location(1) style: vec4<f32>,
    @location(2) color: vec4<f32>,
    @location(3) clip: vec4<f32>,
) -> VsOut {
    let p0 = endpoints.xy;
    let p1 = endpoints.zw;
    let delta = p1 - p0;
    let len = length(delta);
    let dir = select(vec2<f32>(1.0, 0.0), delta / len, len > 1e-4);
    let norm = vec2<f32>(-dir.y, dir.x);
    let half_w = max(style.x, 0.5) * 0.5;
    let pad = half_w + 1.0;

    let sx = f32(vi & 1u);
    let sy = f32(vi >> 1u) * 2.0 - 1.0;
    let along = mix(-pad, len + pad, sx);
    let perp = sy * pad;
    let px = p0 + dir * along + norm * perp;
    let ndc = vec2<f32>(px.x / screen.size.x * 2.0 - 1.0, 1.0 - px.y / screen.size.y * 2.0);

    var out: VsOut;
    out.pos = vec4<f32>(ndc, 0.0, 1.0);
    out.local = vec2<f32>(along, perp);
    out.metrics = vec4<f32>(len, half_w, style.y, style.z);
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
    let len = in.metrics.x;
    let half_w = in.metrics.y;
    let dash = in.metrics.z;
    let gap = in.metrics.w;

    var cov: f32;
    if len <= 1e-4 {
        let dist = length(in.local);
        cov = 1.0 - smoothstep(half_w - 0.5, half_w + 0.5, dist);
    } else {
        let perp_cov = 1.0 - smoothstep(half_w - 0.5, half_w + 0.5, abs(in.local.y));
        let cap_cov = smoothstep(-0.5, 0.5, in.local.x)
            * smoothstep(-0.5, 0.5, len - in.local.x);
        cov = perp_cov * cap_cov;
        if dash > 0.0 && gap > 0.0 {
            let period = dash + gap;
            let phase = in.local.x - floor(in.local.x / period) * period;
            let sd_dash = select(
                -min(phase - dash, period - phase),
                min(phase, dash - phase),
                phase <= dash,
            );
            let eff_sd = select(sd_dash, dash - phase, in.local.x < dash * 0.5);
            cov = cov * smoothstep(-0.5, 0.5, eff_sd);
        }
    }

    let alpha = in.color.a * cov;
    if alpha <= 0.001 {
        discard;
    }
    return vec4<f32>(in.color.rgb, alpha);
}
