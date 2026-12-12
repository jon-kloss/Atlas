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
    // The theme (`Theme` in `theme.rs`). x: style (0 Night glass, 1
    // Blueprint ink), y: outline width in physical pixels, z: glass, w: rim.
    style: vec4<f32>,
    // x: ambient, y: fill lift.
    look: vec4<f32>,
    // Linear ink colour of Blueprint outlines.
    ink: vec4<f32>,
    // x: facade floors factor, 0 off (levels 1 to 3) to 1 fully drawn;
    // yzw: linear accent colour of lit floors.
    floors: vec4<f32>,
    // x: flat, 0 for the 3D map to 1 for the 2D map (SDD 17.4). y: scale of
    // the class lifts (1 in 2D; grows with distance in perspective so the
    // classes stay apart in depth when far). z: 1 when alpha carries how
    // strongly the pixel emits, for bloom (#114); else alpha is 1. w unused.
    view_mode: vec4<f32>,
    // x: pick word of the hovered item, y: of the selected item, 0 none.
    highlight: vec4<u32>,
};

struct Draw {
    // xyz: batch origin minus camera eye, cells. w: 1 for a plate draw.
    offset: vec4<f32>,
    // Cross-fade (#112). x: progress t, 0 to 1. y: side, 0 solid, 1 the
    // incoming form, 2 the outgoing form.
    fade: vec4<f32>,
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
    return output_emitting(linear, 0.0);
}

// `emission`, 0 to 1, is how much of the colour feeds the bloom: written to
// alpha when the target is the HDR scene with bloom (#114).
fn output_emitting(linear: vec3<f32>, emission: f32) -> vec4<f32> {
    if (globals.params.w > 0.5) {
        return vec4<f32>(linear_to_srgb(linear), 1.0);
    }
    if (globals.view_mode.z > 0.5) {
        return vec4<f32>(linear, clamp(emission, 0.0, 1.0));
    }
    return vec4<f32>(linear, 1.0);
}

// Hover and selection (#109): an instance carrying the selected pick word
// takes the theme's accent as its colour, a hovered one moves this far
// towards it, so roof, rim and edges glow in the accent. Blueprint fills
// it without the lift towards white (`MODE_HIGHLIGHT`).
const HOVER_MIX: f32 = 0.6;

// 0 plain, 1 hovered, 2 selected.
fn highlight_level(id: u32) -> u32 {
    if (id == 0u) {
        return 0u;
    }
    if (id == globals.highlight.y) {
        return 2u;
    }
    if (id == globals.highlight.x) {
        return 1u;
    }
    return 0u;
}

fn highlight_mix(level: u32) -> f32 {
    return select(select(0.0, HOVER_MIX, level == 1u), 1.0, level == 2u);
}

fn highlight(color: vec3<f32>, id: u32) -> vec3<f32> {
    return mix(color, globals.floors.yzw, highlight_mix(highlight_level(id)));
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
// Stripes fade to their mean colour between these widths, pixels (#272):
// narrower, each pixel would sample a stripe at a different phase every
// frame and the roof would flicker between dark and light as the camera
// moves. Like the facade floor bands (`FLOOR_FADE_FROM_PX`).
const HATCH_FADE_FROM_PX: f32 = 2.0;
const HATCH_FADE_TO_PX: f32 = 3.0;

// Ghost edges, in pixels.
const GHOST_EDGE_PX: f32 = 1.5;

// 2D map (`flat` = 1): every height collapses to a small lift per class so
// plates, merged blocks and buildings never share a depth, and height shows
// as shade: `mix(FLAT_SHADE_LOW, 1, height / FLAT_SHADE_HEIGHT)`.
const FLAT_LIFT_PLATE: f32 = 0.05;
const FLAT_LIFT_BLOCK: f32 = 0.1;
const FLAT_LIFT_BUILDING: f32 = 0.15;
const FLAT_SHADE_LOW: f32 = 0.35;
const FLAT_SHADE_HEIGHT: f32 = 40.0;

fn flat_amount() -> f32 {
    return globals.view_mode.x;
}

// A height `h` (lens height times the vertex's 0 to 1 position) drawn at
// `flat`: the full height at 0, the class lift at 1.
fn flatten(z: f32, lift: f32) -> f32 {
    let f = flat_amount();
    return z * (1.0 - f) + lift * globals.view_mode.y * f;
}

// Height as shade, 0.35 at the ground to 1 at 40 cells and above.
fn height_shade(height: f32) -> f32 {
    return mix(FLAT_SHADE_LOW, 1.0, clamp(height / FLAT_SHADE_HEIGHT, 0.0, 1.0));
}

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
    @location(12) id: u32,
};

// Fragment `mode` bits.
const MODE_TOP: u32 = 1u;
const MODE_HATCHED: u32 = 2u;
const MODE_PLATE: u32 = 4u;
// Bits 3 to 5: the building shape (`Shape` in atlas-scene), 0 for blocks.
const MODE_SHAPE_SHIFT: u32 = 3u;
// Bits 6 and 7: the highlight level (#109).
const MODE_HIGHLIGHT_SHIFT: u32 = 6u;
const SHAPE_HALL: u32 = 2u;
const SHAPE_DRUM: u32 = 4u;

// A face border is at most this fraction of the face's size on screen, so
// small, far buildings do not turn into solid outline.
const EDGE_MAX_FRACTION: f32 = 0.2;

struct BuildingOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) rel_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) uv: vec2<f32>,
    // `MODE_*` bits.
    @location(4) @interpolate(flat, either) mode: u32,
    // Floor strip reference on a facade; 0 on roofs and shapes without one.
    @location(5) @interpolate(flat, either) strip: u32,
    // Height on a facade as a share of the eave height, 0 at the ground.
    @location(6) facade: f32,
    // The lens height, cells, for the 2D map's shade.
    @location(7) @interpolate(flat, either) height: f32,
};

@vertex
fn vs_building(v: BuildingIn) -> BuildingOut {
    let blend = globals.params.x;
    let inset = v.footprint * globals.params.y;
    let side = v.footprint - 2.0 * inset;
    let height = mix(v.height_a, v.height_b, blend);
    let drawn = height * (1.0 - flat_amount());
    let rise = min(HALL_ROOF_RISE * side, 0.5 * drawn);
    var z = v.position.z * drawn;
    if ((v.face & FACE_EAVE) != 0u) {
        z -= rise;
    }
    // Raised to the class lift on the way to the 2D map.
    let lift = FLAT_LIFT_BUILDING * globals.view_mode.y * flat_amount();
    // A hall's roof slope: the mesh normal assumes the full rise; recompute
    // it for the rise used, which is less on a hall lower than half its side.
    var normal = v.normal;
    if ((v.face & FACE_TOP) != 0u && v.normal.y != 0.0) {
        normal = normalize(vec3<f32>(0.0, sign(v.normal.y) * rise, 0.5 * side));
    }
    let local = vec3<f32>(v.local_xy + vec2<f32>(inset) + v.position.xy * side, z + lift);
    let rel = local + draw.offset.xyz;

    let ca = srgb_to_linear(unpack4x8unorm(v.color_a).rgb);
    let cb = srgb_to_linear(unpack4x8unorm(v.color_b).rgb);

    var out: BuildingOut;
    out.clip = globals.view_proj * vec4<f32>(rel, 1.0);
    out.rel_pos = rel;
    out.normal = normal;
    out.color = highlight(mix(ca, cb, blend), v.id);
    out.uv = v.uv;
    var mode = (v.face & FACE_TOP) | ((v.flags & 7u) << MODE_SHAPE_SHIFT);
    if ((v.flags & FLAG_HATCHED_ROOF) != 0u) {
        mode |= MODE_HATCHED;
    }
    out.mode = mode | (highlight_level(v.id) << MODE_HIGHLIGHT_SHIFT);
    out.strip = facade_strip(v.strip, v.face, v.flags);
    // A hall's walls stop at the eaves; its gable triangles above them
    // (share over 1) belong to the top band. Shares of the drawn height,
    // which shrinks towards the 2D map.
    var eave = drawn;
    if ((v.flags & 7u) == SHAPE_HALL) {
        eave = drawn - rise;
    }
    out.facade = z / max(eave, 1e-6);
    out.height = height;
    return out;
}

struct BlockIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) face: u32,
    @location(4) local_xy: vec2<f32>,
    @location(5) size: vec2<f32>,
    @location(6) height_a: f32,
    @location(7) height_b: f32,
    @location(8) color_a: u32,
    @location(9) color_b: u32,
    @location(10) id: u32,
};

// A merged block or a plate: the rectangle exactly as given, no inset.
@vertex
fn vs_block(v: BlockIn) -> BuildingOut {
    let blend = globals.params.x;
    let height = mix(v.height_a, v.height_b, blend);
    var lift = FLAT_LIFT_BLOCK;
    if (draw.offset.w > 0.5) {
        lift = FLAT_LIFT_PLATE;
    }
    let z = flatten(v.position.z * height, lift);
    let local = vec3<f32>(v.local_xy + v.position.xy * v.size, z);
    let rel = local + draw.offset.xyz;

    let ca = srgb_to_linear(unpack4x8unorm(v.color_a).rgb);
    let cb = srgb_to_linear(unpack4x8unorm(v.color_b).rgb);

    var out: BuildingOut;
    out.clip = globals.view_proj * vec4<f32>(rel, 1.0);
    out.rel_pos = rel;
    out.normal = v.normal;
    out.color = highlight(mix(ca, cb, blend), v.id);
    out.uv = v.uv;
    var mode = v.face & FACE_TOP;
    if (draw.offset.w > 0.5) {
        mode |= MODE_PLATE;
    }
    out.mode = mode | (highlight_level(v.id) << MODE_HIGHLIGHT_SHIFT);
    out.strip = 0u;
    out.facade = 0.0;
    out.height = height;
    return out;
}

// How much of a pixel lies on a face border, 0 inside to 1 on the border,
// for a border `width_px` physical pixels wide at any zoom, smoothed over one
// pixel. `px` is the uv change per pixel and `r`, `pr` the distance from the
// uv centre and its change per pixel (derivatives are taken by the caller in
// uniform control flow).
//
// Most faces span uv 0 to 1, so the border is where uv reaches 0 or 1. A
// drum's side strip runs u once around the drum, so only its top and bottom
// (v) are borders, and its round roof's border is the rim (r = 0.5). A hall's
// roof slopes meet at the ridge, v = 0.5, which is a border too.
fn edge_cover(uv: vec2<f32>, px: vec2<f32>, r: f32, pr: f32, mode: u32, width_px: f32) -> f32 {
    let shape = (mode >> MODE_SHAPE_SHIFT) & 7u;
    let top = (mode & MODE_TOP) != 0u;
    let to_edge = min(uv, vec2<f32>(1.0) - uv) / px;
    var d = min(to_edge.x, to_edge.y);
    // The face's size on screen, pixels.
    var size = min(1.0 / px.x, 1.0 / px.y);
    if (shape == SHAPE_DRUM) {
        if (top) {
            d = (0.5 - r) / pr;
            size = 1.0 / pr;
        } else {
            d = to_edge.y;
            size = 1.0 / px.y;
        }
    } else if (shape == SHAPE_HALL && top) {
        d = min(d, abs(uv.y - 0.5) / px.y);
    }
    let width = min(width_px, EDGE_MAX_FRACTION * size);
    // Fades out on faces too small for a border of a pixel.
    let fade = clamp(2.0 * width - 1.0, 0.0, 1.0);
    return fade * (1.0 - smoothstep(width - 0.5, width + 0.5, d));
}

fn luminance(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// Night: dark glass in the lens colour, lit by the sun with an ambient floor,
// a rim term towards grazing angles, and face borders glowing in the full
// lens colour, strongest along the roof line. Plates: the unit colour at low
// saturation, no glow. Alpha: how strongly the pixel emits (the rim term
// and the glowing borders), for bloom.
fn shade_glass(color: vec3<f32>, normal: vec3<f32>, rel_pos: vec3<f32>, mode: u32, edge: f32) -> vec4<f32> {
    let glass = globals.style.z;
    let rim_strength = globals.style.w;
    let ambient = globals.look.x;
    let n = normalize(normal);
    let to_eye = normalize(-rel_pos);
    let lambert = max(dot(n, globals.light_dir.xyz), 0.0);
    let light = ambient + (1.0 - ambient) * lambert;
    if ((mode & MODE_PLATE) != 0u) {
        let grey = vec3<f32>(luminance(color));
        return vec4<f32>(mix(grey, color, 0.4) * glass * light, 0.0);
    }
    let rim = pow(1.0 - max(dot(n, to_eye), 0.0), 3.0);
    let body = color * glass * light + color * rim * rim_strength;
    var glow = 0.6 * edge;
    if ((mode & MODE_TOP) != 0u) {
        glow = edge;
    }
    return vec4<f32>(mix(body, color, glow), max(glow, rim * rim_strength));
}

// Blueprint: a flat fill, the lens colour lifted towards white, sides a
// shade darker than roofs, and ink outlines on every face border. Plates:
// the ground with a thin outline in the unit colour.
fn shade_ink(color: vec3<f32>, mode: u32, edge: f32) -> vec3<f32> {
    if ((mode & MODE_PLATE) != 0u) {
        return mix(globals.ground.rgb, color, edge);
    }
    let level = (mode >> MODE_HIGHLIGHT_SHIFT) & 3u;
    var fill = mix(color, vec3<f32>(1.0), globals.look.y * (1.0 - highlight_mix(level)));
    if ((mode & MODE_TOP) == 0u) {
        fill *= globals.look.x;
    }
    return mix(fill, globals.ink.rgb, edge);
}

// Ordered dither for cross-fades: a 4 x 4 Bayer threshold per pixel, in
// (0, 1). The incoming form keeps the pixels whose threshold is below t,
// the outgoing form the others, so together they cover each pixel once.
fn bayer4(p: vec2<u32>) -> f32 {
    let a = (p.x ^ p.y) & 3u;
    let b = p.y & 3u;
    let v = ((a & 1u) << 3u) | ((b & 1u) << 2u) | (a & 2u) | ((b & 2u) >> 1u);
    return (f32(v) + 0.5) / 16.0;
}

// Whether this draw's fade hides the pixel at `frag` (framebuffer coords).
fn faded_out(frag: vec4<f32>) -> bool {
    let side = draw.fade.y;
    if (side < 0.5) {
        return false;
    }
    let keep_in = bayer4(vec2<u32>(frag.xy)) < draw.fade.x;
    return select(!keep_in, keep_in, side > 1.5);
}

fn building_color(in: BuildingOut) -> vec4<f32> {
    var color = in.color;
    // Derivatives are taken in uniform control flow, before any branch.
    let t = (in.uv.x + in.uv.y) * HATCH_STRIPES;
    let aa = max(fwidth(t), 1e-4);
    let px = max(fwidth(in.uv), vec2<f32>(1e-6));
    let r = length(in.uv - vec2<f32>(0.5));
    let pr = max(fwidth(r), 1e-6);
    let edge = edge_cover(in.uv, px, r, pr, in.mode, globals.style.y);
    let floor_dv = max(fwidth(in.facade), 1e-7);
    if ((in.mode & (MODE_TOP | MODE_HATCHED)) == (MODE_TOP | MODE_HATCHED)) {
        // Diagonal stripes: a triangle wave, edges smoothed over one pixel.
        // Half the stripes are light: far away the roof takes that mean.
        let d = abs(fract(t) - 0.5) - 0.25;
        let stripes = smoothstep(HATCH_FADE_FROM_PX, HATCH_FADE_TO_PX, 0.5 / aa);
        let light = mix(0.5, smoothstep(-0.5 * aa, 0.5 * aa, d), stripes);
        color = mix(color * HATCH_DARK, color, light);
    }
    let ink = globals.style.x > 0.5;
    var lit: vec3<f32>;
    // Blueprint emits nothing.
    var emission = 0.0;
    if (ink) {
        lit = shade_ink(color, in.mode, edge);
    } else {
        let glass = shade_glass(color, in.normal, in.rel_pos, in.mode, edge);
        lit = glass.rgb;
        emission = glass.a;
    }
    // A uniform: far views (floors off) pay nothing for the lookup.
    if (globals.floors.x > 0.0 && in.strip != 0u) {
        let floors = facade_floors(lit, in.color, in.strip, 1.0 - clamp(in.facade, 0.0, 1.0), floor_dv, ink);
        lit = floors.rgb;
        emission = max(emission, floors.a);
    }
    let f = flat_amount();
    if (f > 0.0 && (in.mode & MODE_PLATE) == 0u) {
        lit = mix(lit, shade_flat(color, in.height, edge), f);
        // The 2D map's borders glow in the full colour; its fill does not.
        if (!ink) {
            emission = mix(emission, edge, f);
        }
    }
    return output_emitting(lit, emission);
}

// The 2D map: no light, height as shade. Night: the lens colour, lighter
// for taller, with the face borders in the full colour. Blueprint: the
// lifted fill, darker for taller, with ink borders. Plates keep their 3D
// look.
fn shade_flat(color: vec3<f32>, height: f32, edge: f32) -> vec3<f32> {
    let s = height_shade(height);
    if (globals.style.x > 0.5) {
        let fill = mix(color, vec3<f32>(1.0), globals.look.y);
        let dark = FLAT_SHADE_LOW + 1.0 - s;
        return mix(fill * dark, globals.ink.rgb, edge);
    }
    return mix(color * s, color, edge);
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
// Line above a band, pixels, and how strongly it is drawn: darker glass at
// Night, ink in Blueprint. Heavier above a class.
const FLOOR_LINE_PX: f32 = 1.5;
const FLOOR_LINE_DARK: f32 = 0.4;
const FLOOR_LINE_INK: f32 = 0.6;
const FLOOR_CLASS_LINE_PX: f32 = 2.5;
const FLOOR_CLASS_LINE_DARK: f32 = 0.2;
const FLOOR_CLASS_LINE_INK: f32 = 1.0;
// Bands fade out between these thicknesses, pixels: no shimmer far away.
const FLOOR_FADE_FROM_PX: f32 = 2.0;
const FLOOR_FADE_TO_PX: f32 = 3.0;
// A lit band glows in the theme's accent colour (Blueprint: tinted towards
// it); other bands glow faintly in the building colour at Night; gap bands
// stay plain.
const FLOOR_LIT_GLOW: f32 = 0.55;
const FLOOR_LIT_TINT: f32 = 0.5;
const FLOOR_BAND_GLOW: f32 = 0.06;

// The strip a vertex passes on: none on roofs or shapes without a facade.
fn facade_strip(strip: u32, face: u32, flags: u32) -> u32 {
    let shape = flags & 7u;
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
// shaded colour. `dv` is how much `v` changes per pixel. Alpha: how
// strongly a lit band emits at Night, for bloom (0 on its floor line).
fn facade_floors(shaded: vec3<f32>, base: vec3<f32>, strip: u32, v: f32, dv: f32, ink: bool) -> vec4<f32> {
    let offset = strip >> 8u;
    let count = strip & 0xFFu;
    // A strip past the table (more words than the adapter could hold) is
    // left plain rather than read out of bounds.
    let dims = textureDimensions(floor_table);
    if (offset + count > dims.x * dims.y) {
        return vec4<f32>(shaded, 0.0);
    }
    let t = u32(v * 65535.0);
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
    let accent = globals.floors.yzw;
    var out = shaded;
    var emission = 0.0;
    if ((flags & FLOOR_LIT) != 0u) {
        if (ink) {
            out = mix(out, accent, FLOOR_LIT_TINT * fade);
        } else {
            out += accent * (FLOOR_LIT_GLOW * fade);
            emission = fade;
        }
    } else if ((flags & FLOOR_GAP) == 0u && !ink) {
        out += base * (FLOOR_BAND_GLOW * fade);
    }
    if (i > 0u) {
        let heavy = (flags & FLOOR_CLASS_BREAK) != 0u;
        let width = select(FLOOR_LINE_PX, FLOOR_CLASS_LINE_PX, heavy);
        let cover = floor_line_cover((v - start) / dv, width) * fade;
        if (ink) {
            let strength = select(FLOOR_LINE_INK, FLOOR_CLASS_LINE_INK, heavy);
            out = mix(out, globals.ink.rgb, cover * strength);
        } else {
            let dark = select(FLOOR_LINE_DARK, FLOOR_CLASS_LINE_DARK, heavy);
            out = mix(out, out * dark, cover);
        }
        emission *= 1.0 - cover;
    }
    return vec4<f32>(out, emission);
}

@fragment
fn fs_building(in: BuildingOut) -> @location(0) vec4<f32> {
    return building_color(in);
}

// A fading building or block: its own pipeline, because `discard` turns
// off early depth testing. Colour first, so derivatives stay in uniform
// control flow.
@fragment
fn fs_building_fade(in: BuildingOut) -> @location(0) vec4<f32> {
    let color = building_color(in);
    if (faded_out(in.clip)) {
        discard;
    }
    return color;
}

// Ghost: only the edges of each face are drawn; the inside is discarded so
// the ground and whatever stands behind show through. Its own pipeline,
// because `discard` turns off early depth testing.
@fragment
fn fs_ghost(in: BuildingOut) -> @location(0) vec4<f32> {
    let px = max(fwidth(in.uv), vec2<f32>(1e-6));
    let to_edge = min(in.uv, vec2<f32>(1.0) - in.uv) / px;
    if (min(to_edge.x, to_edge.y) > GHOST_EDGE_PX || faded_out(in.clip)) {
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
