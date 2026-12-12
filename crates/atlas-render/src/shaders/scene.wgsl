// Atlas renderer core: instanced buildings of seven shapes and blocks over a
// flat ground plane.
//
// Every position reaching this shader is relative to the camera eye, in f32.
// The CPU subtracts the eye from each batch origin in f64 and passes the
// result as `draw.offset`, so precision does not depend on how far the city
// stretches from the world origin.

struct Globals {
    view_proj: mat4x4<f32>,
    // xyz: unit vector towards the light, world space.
    light_dir: vec4<f32>,
    // x: lens blend (0 = set a, 1 = set b), y: plot inset fraction,
    // z: half side of the ground quad in cells, w: 1 when the target has no
    // sRGB view and the shader must encode sRGB itself.
    params: vec4<f32>,
    // Linear ground colour.
    ground: vec4<f32>,
    // x: facade floors factor, 0 off (levels 1 to 3) to 1 fully drawn.
    floors: vec4<f32>,
};

struct Draw {
    // Batch origin minus camera eye, cells.
    offset: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
// The floor table (#99, #107): word i at texel (i % 2048, i / 2048).
@group(0) @binding(1) var floor_table: texture_2d<u32>;
@group(1) @binding(0) var<uniform> draw: Draw;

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

fn output(linear: vec3<f32>) -> vec4<f32> {
    if (globals.params.w > 0.5) {
        return vec4<f32>(linear_to_srgb(linear), 1.0);
    }
    return vec4<f32>(linear, 1.0);
}

// Mesh vertex (`MeshVertex`): unit-square shape, 0 to 1 high.
// `face`: bit 0 top face (roof), bit 1 hall eave (lowered by the roof rise).
const FACE_TOP: u32 = 1u;
const FACE_EAVE: u32 = 2u;

// Instance `flags` (`building_flags` in `instance.rs`): bits 0 to 2 shape, bit 3 hatched
// roof, bits 8 to 15 badges (not read here).
const FLAG_HATCHED_ROOF: u32 = 8u;

// A hall's roof rises this fraction of the building side from eaves to ridge
// (at most half the lens height), so it stays shallow on a tall hall.
const HALL_ROOF_RISE: f32 = 0.25;

// Hatched roof: stripes per roof diagonal, and how dark the dark stripes are.
const HATCH_STRIPES: f32 = 6.0;
const HATCH_DARK: f32 = 0.35;

// Ghost edges, in pixels.
const GHOST_EDGE_PX: f32 = 1.5;

struct BuildingIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) face: u32,
    @location(4) local_xy: vec2<f32>,
    @location(5) footprint: f32,
    @location(6) height_a: f32,
    @location(7) height_b: f32,
    @location(8) color_a: u32,
    @location(9) color_b: u32,
    @location(10) flags: u32,
    @location(11) strip: u32,
};

struct BuildingOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) rel_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) uv: vec2<f32>,
    // Bit 0: top face. Bit 1: hatched roof.
    @location(4) @interpolate(flat, either) mode: u32,
    // Floor strip reference on a facade; 0 on roofs and shapes without one.
    @location(5) @interpolate(flat, either) strip: u32,
};

@vertex
fn vs_building(v: BuildingIn) -> BuildingOut {
    let blend = globals.params.x;
    let inset = v.footprint * globals.params.y;
    let side = v.footprint - 2.0 * inset;
    let height = mix(v.height_a, v.height_b, blend);
    let rise = min(HALL_ROOF_RISE * side, 0.5 * height);
    var z = v.position.z * height;
    if ((v.face & FACE_EAVE) != 0u) {
        z -= rise;
    }
    // A hall's roof slope: the mesh normal assumes the full rise; recompute
    // it for the rise used, which is less on a hall lower than half its side.
    var normal = v.normal;
    if ((v.face & FACE_TOP) != 0u && v.normal.y != 0.0) {
        normal = normalize(vec3<f32>(0.0, sign(v.normal.y) * rise, 0.5 * side));
    }
    let local = vec3<f32>(v.local_xy + vec2<f32>(inset) + v.position.xy * side, z);
    let rel = local + draw.offset.xyz;

    let ca = srgb_to_linear(unpack4x8unorm(v.color_a).rgb);
    let cb = srgb_to_linear(unpack4x8unorm(v.color_b).rgb);

    var out: BuildingOut;
    out.clip = globals.view_proj * vec4<f32>(rel, 1.0);
    out.rel_pos = rel;
    out.normal = normal;
    out.color = mix(ca, cb, blend);
    out.uv = v.uv;
    var mode = v.face & FACE_TOP;
    if ((v.flags & FLAG_HATCHED_ROOF) != 0u) {
        mode |= 2u;
    }
    out.mode = mode;
    out.strip = facade_strip(v.strip, v.face, v.flags);
    return out;
}

struct BlockIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(4) local_xy: vec2<f32>,
    @location(5) size: vec2<f32>,
    @location(6) height_a: f32,
    @location(7) height_b: f32,
    @location(8) color_a: u32,
    @location(9) color_b: u32,
};

// A merged block or a plate: the rectangle exactly as given, no inset.
@vertex
fn vs_block(v: BlockIn) -> BuildingOut {
    let blend = globals.params.x;
    let height = mix(v.height_a, v.height_b, blend);
    let local = vec3<f32>(v.local_xy + v.position.xy * v.size, v.position.z * height);
    let rel = local + draw.offset.xyz;

    let ca = srgb_to_linear(unpack4x8unorm(v.color_a).rgb);
    let cb = srgb_to_linear(unpack4x8unorm(v.color_b).rgb);

    var out: BuildingOut;
    out.clip = globals.view_proj * vec4<f32>(rel, 1.0);
    out.rel_pos = rel;
    out.normal = v.normal;
    out.color = mix(ca, cb, blend);
    out.uv = vec2<f32>(0.0);
    out.mode = 0u;
    out.strip = 0u;
    return out;
}

fn shade(color: vec3<f32>, normal: vec3<f32>, rel_pos: vec3<f32>) -> vec3<f32> {
    let n = normalize(normal);
    let to_eye = normalize(-rel_pos);
    let lambert = max(dot(n, globals.light_dir.xyz), 0.0);
    let rim = pow(1.0 - max(dot(n, to_eye), 0.0), 3.0);
    return color * (0.3 + 0.7 * lambert) + color * rim * 0.5;
}

@fragment
fn fs_building(in: BuildingOut) -> @location(0) vec4<f32> {
    var color = in.color;
    // Derivatives are taken in uniform control flow, before any branch.
    let t = (in.uv.x + in.uv.y) * HATCH_STRIPES;
    let aa = max(fwidth(t), 1e-4);
    let floor_dv = max(fwidth(in.uv.y), 1e-7);
    if (in.mode == 3u) {
        // Diagonal stripes: a triangle wave, edges smoothed over one pixel.
        let d = abs(fract(t) - 0.5) - 0.25;
        let light = smoothstep(-0.5 * aa, 0.5 * aa, d);
        color = mix(color * HATCH_DARK, color, light);
    }
    var lit = shade(color, in.normal, in.rel_pos);
    // A uniform: far views (floors off) pay nothing for the lookup.
    if (globals.floors.x > 0.0 && in.strip != 0u) {
        lit = facade_floors(lit, in.color, in.strip, 1.0 - in.uv.y, floor_dv);
    }
    return output(lit);
}

// ---- Facade floors (#107, SDD 4.1 "Floors are real", 18.5) ----
//
// A strip reference is `offset << 8 | count`; each of its `count` words packs
// the band's end (bits 0 to 15, share of the facade height from the top,
// 0 to 65535) and flags (bits 16 to 23), top band first
// (`atlas_scene::floors`).

const FLOOR_TABLE_WIDTH: u32 = 2048u;
const FLOOR_END_MASK: u32 = 0xFFFFu;
const FLOOR_CLASS_BREAK: u32 = 1u;
const FLOOR_LIT: u32 = 2u;
const FLOOR_GAP: u32 = 8u;
// Shapes with no facade floors (`Shape` index): tile, slab, ghost.
const SHAPE_TILE: u32 = 3u;
const SHAPE_SLAB: u32 = 5u;
const SHAPE_GHOST: u32 = 6u;
const SHAPE_BITS: u32 = 7u;
// Line above a band, pixels, and how much it darkens; heavier above a class.
const FLOOR_LINE_PX: f32 = 1.5;
const FLOOR_LINE_DARK: f32 = 0.4;
const FLOOR_CLASS_LINE_PX: f32 = 2.5;
const FLOOR_CLASS_LINE_DARK: f32 = 0.2;
// Bands fade out between these thicknesses, pixels: no shimmer far away.
const FLOOR_FADE_FROM_PX: f32 = 2.0;
const FLOOR_FADE_TO_PX: f32 = 3.0;
// Emissive: a lit band glows in the accent colour, others faintly in the
// building colour; gap bands stay plain. The accent is fixed until themes
// (#108) set it.
const FLOOR_ACCENT: vec3<f32> = vec3<f32>(1.0, 0.62, 0.16);
const FLOOR_LIT_GLOW: f32 = 0.55;
const FLOOR_BAND_GLOW: f32 = 0.06;

// The strip a vertex passes on: none on roofs or shapes without a facade.
fn facade_strip(strip: u32, face: u32, flags: u32) -> u32 {
    let shape = flags & SHAPE_BITS;
    if ((face & FACE_TOP) != 0u || shape == SHAPE_TILE || shape == SHAPE_SLAB
        || shape == SHAPE_GHOST) {
        return 0u;
    }
    return strip;
}

fn floor_word(i: u32) -> u32 {
    let at = vec2<i32>(i32(i % FLOOR_TABLE_WIDTH), i32(i / FLOOR_TABLE_WIDTH));
    return textureLoad(floor_table, at, 0).r;
}

fn floor_end(word: u32) -> f32 {
    return f32(word & FLOOR_END_MASK) / 65535.0;
}

// Pixel coverage of a line `width` pixels thick just below a boundary, for
// a pixel whose centre is `d` pixels below it.
fn floor_line_cover(d: f32, width: f32) -> f32 {
    return clamp(min(width, d + 0.5) - max(0.0, d - 0.5), 0.0, 1.0);
}

// Draws the band of `strip` at `v` (height fraction from the top) over the
// shaded colour. `dv` is how much `v` changes per pixel.
fn facade_floors(shaded: vec3<f32>, base: vec3<f32>, strip: u32, v: f32, dv: f32) -> vec3<f32> {
    let offset = strip >> 8u;
    let count = strip & 0xFFu;
    let t = u32(clamp(v, 0.0, 1.0) * 65535.0);
    // First band whose end is above `t`: at most 8 steps for 255 bands,
    // a fixed bound for WebGL2 drivers.
    var lo = 0u;
    var hi = count;
    for (var k = 0u; k < 8u; k++) {
        if (lo < hi) {
            let mid = (lo + hi) / 2u;
            if ((floor_word(offset + mid) & FLOOR_END_MASK) <= t) {
                lo = mid + 1u;
            } else {
                hi = mid;
            }
        }
    }
    let i = min(lo, count - 1u);
    let word = floor_word(offset + i);
    let flags = (word >> 16u) & 0xFFu;
    var start = 0.0;
    if (i > 0u) {
        start = floor_end(floor_word(offset + i - 1u));
    }
    let band_px = (floor_end(word) - start) / dv;
    let fade = smoothstep(FLOOR_FADE_FROM_PX, FLOOR_FADE_TO_PX, band_px) * globals.floors.x;
    var out = shaded;
    if ((flags & FLOOR_LIT) != 0u) {
        out += FLOOR_ACCENT * (FLOOR_LIT_GLOW * fade);
    } else if ((flags & FLOOR_GAP) == 0u) {
        out += base * (FLOOR_BAND_GLOW * fade);
    }
    if (i > 0u) {
        let heavy = (flags & FLOOR_CLASS_BREAK) != 0u;
        let width = select(FLOOR_LINE_PX, FLOOR_CLASS_LINE_PX, heavy);
        let dark = select(FLOOR_LINE_DARK, FLOOR_CLASS_LINE_DARK, heavy);
        let cover = floor_line_cover((v - start) / dv, width);
        out = mix(out, out * dark, cover * fade);
    }
    return out;
}

// Ghost: only the edges of each face are drawn; the inside is discarded so
// the ground and whatever stands behind show through. Its own pipeline,
// because `discard` turns off early depth testing.
@fragment
fn fs_ghost(in: BuildingOut) -> @location(0) vec4<f32> {
    let px = max(fwidth(in.uv), vec2<f32>(1e-6));
    let to_edge = min(in.uv, vec2<f32>(1.0) - in.uv) / px;
    if (min(to_edge.x, to_edge.y) > GHOST_EDGE_PX) {
        discard;
    }
    return output(in.color);
}

@vertex
fn vs_ground(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    // Triangle strip over the corners (-1,-1), (1,-1), (-1,1), (1,1).
    let corner = vec2<f32>(f32(index & 1u) * 2.0 - 1.0, f32(index >> 1u) * 2.0 - 1.0);
    let rel = vec3<f32>(corner * globals.params.z, 0.0) + draw.offset.xyz;
    return globals.view_proj * vec4<f32>(rel, 1.0);
}

@fragment
fn fs_ground() -> @location(0) vec4<f32> {
    return output(globals.ground.rgb);
}
