// Atlas ribbons (SDD 6, 18.5, #437): one instance per highway, drawn as a
// strip along a curve evaluated here, in the vertex shader. The instance is
// the `Ribbon` record of `atlas_scene::ribbons` as `RibbonSet::to_bytes`
// writes it (record version 1, 84 bytes): plate centres and exits in city
// cells, x east and y south.
//
// The curve: the path is `ends[0]`, the used exits, then `ends[1]`. Each
// interior point is a corner rounded by a quadratic Bezier from the middle
// of the segment before it to the middle of the segment after it (the
// first and last pieces start and end at the plate centres), so the curve
// stays inside the path's hull and never overshoots an exit. In 3D it
// rises in an arc above the buildings; in 2D it lies flat just above them.
//
// Width is in physical pixels, from the record's log-scale width; colour is
// the kind's; Likely ribbons are thinner, Possible ones dashed, Generates
// dotted (SDD 6.1, 6.2). Direction pulses move with a time value (no CPU
// work per frame); with reduced motion they are static arrows (SDD 17.4).
//
// Positions are camera-relative in f32: `origin` is the city origin minus
// the eye, worked out on the CPU in f64.

struct Ribbons {
    view_proj: mat4x4<f32>,
    // xyz: the city origin (column 0, row 0, height 0) minus the eye,
    // cells. w: flat, 0 for the 3D map to 1 for the 2D map.
    origin: vec4<f32>,
    // xy: target size, physical pixels. z: pixels per cell times clip w (a
    // point's pixels per cell is z / clip.w). w: cells per pixel at the
    // camera target.
    viewport: vec4<f32>,
    // x: pulse clock, seconds. y: 1 when pulses move, 0 for static arrows
    // (reduced motion). z: 1 when pulses or arrows are drawn. w: width
    // factor (the ribbon detail).
    motion: vec4<f32>,
    // x: scale of the 2D map's lifts. y: 1 when the shader encodes sRGB.
    // z: 1 when alpha carries emission (bloom). w: style, 0 Night glass,
    // 1 Blueprint ink.
    look: vec4<f32>,
    // Linear colour of each edge kind, by `EdgeKind` value.
    kinds: array<vec4<f32>, 13>,
    // Linear colour of pulses and arrows.
    mark: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Ribbons;

// Kept equal to `passes::ribbons` (tested there).
const SEGMENTS: u32 = 32u;
// Arcs leave their plates steeply, clear the tallest building
// (`LENS_MAX_HEIGHT` is 40 cells) and rise by a share of the distance
// between their ends: the peak is ARC_CLEAR + ARC_RISE * chord, the
// profile 2 sqrt(t (1 - t)), a half ellipse.
const ARC_CLEAR: f32 = 44.0;
const ARC_RISE: f32 = 0.2;
// In the 2D map ribbons lie above every building (whose lift is 0.15).
const FLAT_LIFT_RIBBON: f32 = 0.25;
// Width in pixels: base plus per unit of the record's width, at most max.
const WIDTH_PX_BASE: f32 = 1.0;
const WIDTH_PX_PER: f32 = 0.75;
const WIDTH_PX_MAX: f32 = 12.0;
// Likely: solid and thinner.
const THIN: f32 = 0.55;
// Possible: dashes; Generates: dots. Period in pixels at the target, and
// the share drawn.
const DASH_PX: f32 = 14.0;
const DASH_ON: f32 = 0.6;
const DOT_PX: f32 = 6.0;
const DOT_ON: f32 = 0.4;
// Pulses: a comet every PULSE_PX pixels, moving PULSE_SPEED_PX pixels a
// second, its tail PULSE_TAIL of the period.
const PULSE_PX: f32 = 160.0;
const PULSE_SPEED_PX: f32 = 120.0;
const PULSE_TAIL: f32 = 0.15;
// Static arrows: a chevron every ARROW_PX pixels.
const ARROW_PX: f32 = 40.0;
const ARROW_ON: f32 = 0.16;

const CLASS_THIN: u32 = 1u;
const CLASS_DASHED: u32 = 2u;
const KIND_GENERATES: u32 = 11u;
const DIR_FORWARD: u32 = 0u;
const DIR_BACKWARD: u32 = 1u;

struct RibbonIn {
    @builtin(vertex_index) vertex: u32,
    @location(0) ends: vec4<f32>,
    @location(1) c01: vec4<f32>,
    @location(2) c23: vec4<f32>,
    @location(3) c45: vec4<f32>,
    // Bytes, lowest first: control count, kind, cls, direction.
    @location(4) info: u32,
    @location(5) width: f32,
};

struct RibbonOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) colour: vec3<f32>,
    // Distance along the path from `ends[0]`, cells.
    @location(1) along: f32,
    // -1 to 1 across the strip.
    @location(2) across: f32,
    // Half the strip's width, cells.
    @location(3) half_cells: f32,
    @location(4) @interpolate(flat, either) info: u32,
    @location(5) @interpolate(flat, either) total: f32,
};

// The path's points on the ground, world x and y (y north is minus the row).
struct Path {
    p: array<vec2<f32>, 8>,
    n: u32,
};

fn path_of(in: RibbonIn) -> Path {
    var path: Path;
    let count = min(in.info & 0xFFu, 6u);
    let flip = vec2<f32>(1.0, -1.0);
    // Constant indices only: HLSL (FXC) cannot write an array element at
    // an index known only at run time. The far end goes after the used
    // exits.
    let end = in.ends.zw * flip;
    path.p[0] = in.ends.xy * flip;
    path.p[1] = select(in.c01.xy * flip, end, count == 0u);
    path.p[2] = select(in.c01.zw * flip, end, count == 1u);
    path.p[3] = select(in.c23.xy * flip, end, count == 2u);
    path.p[4] = select(in.c23.zw * flip, end, count == 3u);
    path.p[5] = select(in.c45.xy * flip, end, count == 4u);
    path.p[6] = select(in.c45.zw * flip, end, count == 5u);
    path.p[7] = select(vec2<f32>(0.0), end, count == 6u);
    path.n = count + 2u;
    return path;
}

// Piece k (0 to n - 3) of a path with n >= 3 points: start, corner, end.
fn piece(path: Path, k: u32) -> array<vec2<f32>, 3> {
    let c = path.p[k + 1u];
    var a = 0.5 * (path.p[k] + c);
    var b = 0.5 * (c + path.p[k + 2u]);
    if (k == 0u) {
        a = path.p[0];
    }
    if (k + 3u == path.n) {
        b = path.p[path.n - 1u];
    }
    return array<vec2<f32>, 3>(a, c, b);
}

fn piece_length(q: array<vec2<f32>, 3>) -> f32 {
    return distance(q[0], q[1]) + distance(q[1], q[2]);
}

// The point at `t` (0 to 1) along the path, by length, and its direction
// on the ground. xy: position, zw: unit direction.
struct Ground {
    at: vec2<f32>,
    dir: vec2<f32>,
    along: f32,
    total: f32,
};

fn ground_at(path: Path, t: f32) -> Ground {
    var g: Ground;
    if (path.n < 3u) {
        let a = path.p[0];
        let b = path.p[1];
        g.total = distance(a, b);
        g.at = mix(a, b, t);
        g.dir = select(vec2<f32>(1.0, 0.0), normalize(b - a), g.total > 0.0);
        g.along = t * g.total;
        return g;
    }
    let pieces = path.n - 2u;
    var total = 0.0;
    for (var k = 0u; k < pieces; k++) {
        total += piece_length(piece(path, k));
    }
    let s = clamp(t, 0.0, 1.0) * total;
    var start = 0.0;
    var k = 0u;
    loop {
        let len = piece_length(piece(path, k));
        if (k + 1u >= pieces || start + len >= s) {
            break;
        }
        start += len;
        k += 1u;
    }
    let q = piece(path, k);
    let len = piece_length(q);
    let u = select(0.0, clamp((s - start) / len, 0.0, 1.0), len > 0.0);
    g.at = (1.0 - u) * (1.0 - u) * q[0] + 2.0 * u * (1.0 - u) * q[1] + u * u * q[2];
    var d = 2.0 * (1.0 - u) * (q[1] - q[0]) + 2.0 * u * (q[2] - q[1]);
    if (dot(d, d) <= 0.0) {
        d = q[2] - q[0];
    }
    g.dir = select(vec2<f32>(1.0, 0.0), normalize(d), dot(d, d) > 0.0);
    g.along = s;
    g.total = total;
    return g;
}

@vertex
fn vs_ribbon(in: RibbonIn) -> RibbonOut {
    var out: RibbonOut;
    let path = path_of(in);
    // Two triangles per segment: corners (end, side).
    let seg = in.vertex / 6u;
    let corner = in.vertex % 6u;
    let at_end = select(0u, 1u, corner == 1u || corner == 4u || corner == 5u);
    let side = select(-1.0, 1.0, corner == 2u || corner == 3u || corner == 5u);
    let t = f32(seg + at_end) / f32(SEGMENTS);
    let g = ground_at(path, t);

    // Height: an arc in 3D, a lift in 2D.
    let flatness = globals.origin.w;
    let chord = distance(path.p[0], path.p[path.n - 1u]);
    let peak = ARC_CLEAR + ARC_RISE * chord;
    let z3 = peak * 2.0 * sqrt(max(t * (1.0 - t), 0.0));
    // The slope, kept finite at the ends (nearly vertical there).
    let tc = clamp(t, 0.005, 0.995);
    let dz3 = select(
        0.0,
        peak * (1.0 - 2.0 * tc) / sqrt(tc * (1.0 - tc)) / g.total,
        g.total > 0.0,
    );
    let z = mix(z3, FLAT_LIFT_RIBBON * globals.look.x, flatness);
    let dz = dz3 * (1.0 - flatness);

    let rel = globals.origin.xyz + vec3<f32>(g.at, z);
    var clip = globals.view_proj * vec4<f32>(rel, 1.0);

    let cls = (in.info >> 16u) & 0xFFu;
    var px = min(WIDTH_PX_BASE + WIDTH_PX_PER * in.width, WIDTH_PX_MAX);
    if (cls == CLASS_THIN) {
        px *= THIN;
    }
    px *= globals.motion.w;
    let half_px = 0.5 * px;
    var half_cells = 0.0;
    if (clip.w > 1e-4) {
        // The direction on screen: from a point a few pixels further on.
        let px_per_cell = globals.viewport.z / clip.w;
        let step_cells = 4.0 / max(px_per_cell, 1e-6);
        let ahead = globals.view_proj * vec4<f32>(rel + vec3<f32>(g.dir, dz) * step_cells, 1.0);
        var d = vec2<f32>(1.0, 0.0);
        if (ahead.w > 1e-4) {
            let screen = (ahead.xy / ahead.w - clip.xy / clip.w) * globals.viewport.xy * 0.5;
            if (dot(screen, screen) > 1e-12) {
                d = normalize(screen);
            }
        }
        let n = vec2<f32>(-d.y, d.x);
        clip = vec4<f32>(
            clip.xy + n * side * half_px * 2.0 / globals.viewport.xy * clip.w,
            clip.zw,
        );
        half_cells = half_px / max(px_per_cell, 1e-6);
    }
    out.clip = clip;
    let kind = min((in.info >> 8u) & 0xFFu, 12u);
    out.colour = globals.kinds[kind].rgb;
    out.along = g.along;
    out.across = side;
    out.half_cells = half_cells;
    out.info = in.info;
    out.total = g.total;
    return out;
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

fn output(linear: vec3<f32>, emission: f32) -> vec4<f32> {
    if (globals.look.y > 0.5) {
        return vec4<f32>(linear_to_srgb(linear), 1.0);
    }
    if (globals.look.z > 0.5) {
        return vec4<f32>(linear, clamp(emission, 0.0, 1.0));
    }
    return vec4<f32>(linear, 1.0);
}

// A comet at `x` cells along, moving towards larger x: bright at its head,
// fading behind it.
fn comet(x: f32, cpp: f32) -> f32 {
    let shift = globals.motion.x * PULSE_SPEED_PX * cpp;
    let p = fract((x - shift) / (PULSE_PX * cpp));
    return smoothstep(0.0, PULSE_TAIL, p) * (1.0 - smoothstep(PULSE_TAIL, PULSE_TAIL + 0.03, p));
}

// A chevron pointing towards larger x.
fn chevron(x: f32, across: f32, half_cells: f32, cpp: f32) -> f32 {
    let q = fract((x + abs(across) * half_cells * 1.5) / (ARROW_PX * cpp));
    return select(0.0, 1.0, q < ARROW_ON);
}

// How strongly the direction mark covers this fragment, 0 to 1.
fn mark(in: RibbonOut) -> f32 {
    if (globals.motion.z < 0.5) {
        return 0.0;
    }
    let cpp = max(globals.viewport.w, 1e-6);
    let dir = (in.info >> 24u) & 0xFFu;
    let fwd = in.along;
    let back = in.total - in.along;
    if (globals.motion.y > 0.5) {
        if (dir == DIR_FORWARD) {
            return comet(fwd, cpp);
        }
        if (dir == DIR_BACKWARD) {
            return comet(back, cpp);
        }
        return max(comet(fwd, cpp), comet(back, cpp));
    }
    if (dir == DIR_FORWARD) {
        return chevron(fwd, in.across, in.half_cells, cpp);
    }
    if (dir == DIR_BACKWARD) {
        return chevron(back, in.across, in.half_cells, cpp);
    }
    // Both ways: arrows point out from the middle.
    if (fwd < 0.5 * in.total) {
        return chevron(back, in.across, in.half_cells, cpp);
    }
    return chevron(fwd, in.across, in.half_cells, cpp);
}

fn ribbon_colour(in: RibbonOut) -> vec4<f32> {
    var c = in.colour;
    var emission = 0.35;
    if (globals.look.w < 0.5) {
        // Night: a brighter core.
        let a = abs(in.across);
        c *= 0.8 + 0.4 * (1.0 - a * a);
    }
    let m = mark(in);
    c = mix(c, globals.mark.rgb, 0.85 * m);
    emission = max(emission, m);
    return output(c, emission);
}

// Solid ribbons: no `discard`, so early depth testing stays on.
@fragment
fn fs_ribbon(in: RibbonOut) -> @location(0) vec4<f32> {
    return ribbon_colour(in);
}

// Dashed (Possible) and dotted (Generates) ribbons. Colour first, so the
// derivative-free code above runs in uniform control flow either way.
@fragment
fn fs_ribbon_broken(in: RibbonOut) -> @location(0) vec4<f32> {
    let colour = ribbon_colour(in);
    let cpp = max(globals.viewport.w, 1e-6);
    let cls = (in.info >> 16u) & 0xFFu;
    let kind = (in.info >> 8u) & 0xFFu;
    var period = DOT_PX;
    var on = DOT_ON;
    if (cls == CLASS_DASHED) {
        period = DASH_PX;
        on = DASH_ON;
    } else if (kind != KIND_GENERATES) {
        return colour;
    }
    // Never shorter than three widths, so wide ribbons do not break into
    // squares.
    let cells = max(period * cpp, 6.0 * in.half_cells);
    if (fract(in.along / cells) > on) {
        discard;
    }
    return colour;
}
