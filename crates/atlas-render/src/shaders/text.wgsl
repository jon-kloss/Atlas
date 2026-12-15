// Atlas text pass: instanced glyph quads drawn from a multi-channel signed
// distance field atlas page (#110), over the finished scene, no depth test.
//
// A world anchor arrives relative to the camera eye (f32, computed in f64 on
// the CPU) and is projected here; the glyph quad is then laid out flat on the
// screen in physical pixels. A screen anchor is already in pixels.

struct TextGlobals {
    view_proj: mat4x4<f32>,
    // x, y: target size in physical pixels; z: text scale; w: 1 when the
    // target has no sRGB view and the shader must encode sRGB itself.
    viewport: vec4<f32>,
    // x: distance range in texels; y, z: page width and height in texels.
    atlas: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: TextGlobals;
@group(0) @binding(1) var page: texture_2d<f32>;
@group(0) @binding(2) var page_sampler: sampler;

struct GlyphIn {
    // xyz: world anchor minus eye (cells), or screen pixels in xy;
    // w: 0 world, 1 screen.
    @location(0) anchor: vec4<f32>,
    // Quad top-left and size, pixels, y down, from the anchor at scale 1.
    @location(1) rect: vec4<f32>,
    // u0, v0, u1, v1 on the page.
    @location(2) uv: vec4<f32>,
    // sRGB bytes with straight alpha, r in the low byte.
    @location(3) color: u32,
    @location(4) halo: u32,
};

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) color: vec4<f32>,
    @location(2) @interpolate(flat) halo: vec4<f32>,
};

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

fn unpack_color(c: u32) -> vec4<f32> {
    let v = vec4<f32>(
        f32(c & 0xFFu),
        f32((c >> 8u) & 0xFFu),
        f32((c >> 16u) & 0xFFu),
        f32((c >> 24u) & 0xFFu),
    ) / 255.0;
    return vec4<f32>(srgb_to_linear(v.rgb), v.a);
}

@vertex
fn vs_text(@builtin(vertex_index) vi: u32, g: GlyphIn) -> VsOut {
    var out: VsOut;
    let corner = vec2<f32>(f32(vi & 1u), f32((vi >> 1u) & 1u));
    let size = globals.viewport.xy;
    var base = g.anchor.xy;
    var hidden = false;
    if (g.anchor.w < 0.5) {
        let clip = globals.view_proj * vec4<f32>(g.anchor.xyz, 1.0);
        hidden = clip.w <= 1e-6;
        let ndc = clip.xy / max(clip.w, 1e-6);
        base = vec2<f32>((ndc.x + 1.0) * 0.5 * size.x, (1.0 - ndc.y) * 0.5 * size.y);
    }
    let px = base + (g.rect.xy + corner * g.rect.zw) * globals.viewport.z;
    let ndc = vec2<f32>(px.x / size.x * 2.0 - 1.0, 1.0 - px.y / size.y * 2.0);
    // Behind the eye: outside the clip volume, so nothing is drawn.
    out.position = select(vec4<f32>(ndc, 0.0, 1.0), vec4<f32>(2.0, 2.0, 2.0, 1.0), hidden);
    out.uv = mix(g.uv.xy, g.uv.zw, corner);
    out.color = unpack_color(g.color);
    out.halo = unpack_color(g.halo);
    return out;
}

fn median3(v: vec3<f32>) -> f32 {
    return max(min(v.r, v.g), min(max(v.r, v.g), v.b));
}

@fragment
fn fs_text(in: VsOut) -> @location(0) vec4<f32> {
    // Screen pixels per unit of field distance: the field's range in texels
    // times screen pixels per texel (from the uv derivatives).
    let dx = dpdx(in.uv);
    let dy = dpdy(in.uv);
    let unit_range = vec2<f32>(globals.atlas.x) / globals.atlas.yz;
    let screen_tex = vec2<f32>(1.0) / max(fwidth(in.uv), vec2<f32>(1e-7));
    let px_range = max(0.5 * dot(unit_range, screen_tex), 1.0);
    // A backing box (uv off the page, #604): the fill colour over the whole
    // quad. Checked after the derivatives, which need uniform control flow.
    // A far sentinel: under MSAA a glyph at u = 0 can be shaded a little
    // outside its quad, at a slightly negative u.
    if (in.uv.x < -0.5) {
        var box_rgb = in.color.rgb * in.color.a;
        if (globals.viewport.w > 0.5 && in.color.a > 0.0) {
            box_rgb = linear_to_srgb(in.color.rgb) * in.color.a;
        }
        return vec4<f32>(box_rgb, in.color.a);
    }
    // The halo reaches as far out as the field allows (half its range),
    // at most 2 pixels.
    let halo_px = clamp(0.5 * px_range - 0.5, 0.0, 2.0);
    // Four samples on a rotated grid inside the pixel: small text minifies
    // the page (40 texels per em), and one sample per pixel loses thin
    // stems.
    // Minified, the multi-channel median thins stems; the true distance in
    // alpha keeps their area. Magnified, the median keeps corners sharp.
    let sharp = clamp((px_range - 2.0) * 0.5, 0.0, 1.0);
    var fill = 0.0;
    var halo = 0.0;
    let offsets = array<vec2<f32>, 4>(
        vec2<f32>(-0.125, -0.375),
        vec2<f32>(0.375, -0.125),
        vec2<f32>(0.125, 0.375),
        vec2<f32>(-0.375, 0.125),
    );
    for (var i = 0; i < 4; i++) {
        let uv = in.uv + offsets[i].x * dx + offsets[i].y * dy;
        let s = textureSampleGrad(page, page_sampler, uv, dx, dy);
        let field = mix(s.a, median3(s.rgb), sharp);
        // Signed distance to the outline in screen pixels. Each of the four
        // samples stands for about half a pixel, so its coverage ramps over
        // half a pixel (hence 2.0); the four together ramp over one.
        let dist = px_range * (field - 0.5);
        fill += clamp(2.0 * dist + 0.5, 0.0, 1.0);
        halo += clamp(2.0 * (dist + halo_px) + 0.5, 0.0, 1.0);
    }
    let fill_a = 0.25 * fill * in.color.a;
    let halo_a = 0.25 * halo * in.halo.a;
    // Premultiplied: fill over halo.
    let alpha = fill_a + halo_a * (1.0 - fill_a);
    var rgb = in.color.rgb * fill_a + in.halo.rgb * halo_a * (1.0 - fill_a);
    if (globals.viewport.w > 0.5 && alpha > 0.0) {
        rgb = linear_to_srgb(rgb / alpha) * alpha;
    }
    return vec4<f32>(rgb, alpha);
}
