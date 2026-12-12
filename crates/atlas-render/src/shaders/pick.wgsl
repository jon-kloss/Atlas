// Atlas pick pass (#109): what is under one pixel.
//
// Draws a handful of batches into a 1 x 1 `Rgba32Uint` target through a pick
// matrix that makes the cursor pixel fill the target. Red is the instance's
// pick word (`atlas_scene::pick`: kind << 28 | index), green the floor
// band under the pixel plus one (0 on roofs, blocks and plain facades).
// Cleared to 0: nothing there.
//
// The geometry repeats `vs_building` and `vs_block` of `scene.wgsl` (inset,
// lens height, hall eaves, facade share) so a pick hits exactly what the
// frame drew. Keep the two in step.

struct PickGlobals {
    // The frame's view-projection with the pick matrix in front.
    view_proj: mat4x4<f32>,
    // x: lens blend, y: plot inset fraction, z: facade floors factor (floors
    // are reported only while drawn), w: flat (0 the 3D map, 1 the 2D map).
    params: vec4<f32>,
    // x: scale of the 2D class lifts.
    view_mode: vec4<f32>,
};

struct Draw {
    // xyz: batch origin minus camera eye, cells. w: 1 for a plate draw.
    offset: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: PickGlobals;
// The floor table (#99, #107): word i at texel (i % 2048, i / 2048).
@group(0) @binding(1) var floor_table: texture_2d<u32>;
@group(1) @binding(0) var<uniform> draw: Draw;

const FACE_TOP: u32 = 1u;
const FACE_EAVE: u32 = 2u;
const HALL_ROOF_RISE: f32 = 0.25;
// The 2D map's class lifts (#115), as in `scene.wgsl`.
const FLAT_LIFT_PLATE: f32 = 0.05;
const FLAT_LIFT_BLOCK: f32 = 0.1;
const FLAT_LIFT_BUILDING: f32 = 0.15;
const SHAPE_HALL: u32 = 2u;
const SHAPE_TILE: u32 = 3u;
const SHAPE_SLAB: u32 = 5u;
const SHAPE_GHOST: u32 = 6u;
const FLOOR_TABLE_WIDTH: u32 = 2048u;
const FLOOR_END_MASK: u32 = 0xFFFFu;

struct BuildingIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) face: u32,
    @location(4) local_xy: vec2<f32>,
    @location(5) footprint: f32,
    @location(6) height_a: f32,
    @location(7) height_b: f32,
    @location(10) flags: u32,
    @location(11) strip: u32,
    @location(12) id: u32,
};

struct PickOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat, either) id: u32,
    @location(1) @interpolate(flat, either) strip: u32,
    // Height on a facade as a share of the eave height, 0 at the ground.
    @location(2) facade: f32,
};

@vertex
fn vs_pick_building(v: BuildingIn) -> PickOut {
    let blend = globals.params.x;
    let inset = v.footprint * globals.params.y;
    let side = v.footprint - 2.0 * inset;
    let flat = globals.params.w;
    let drawn = mix(v.height_a, v.height_b, blend) * (1.0 - flat);
    let rise = min(HALL_ROOF_RISE * side, 0.5 * drawn);
    var z = v.position.z * drawn;
    if ((v.face & FACE_EAVE) != 0u) {
        z -= rise;
    }
    let lift = FLAT_LIFT_BUILDING * globals.view_mode.x * flat;
    let local = vec3<f32>(v.local_xy + vec2<f32>(inset) + v.position.xy * side, z + lift);
    let shape = v.flags & 7u;
    var out: PickOut;
    out.clip = globals.view_proj * vec4<f32>(local + draw.offset.xyz, 1.0);
    out.id = v.id;
    var strip = v.strip;
    if ((v.face & FACE_TOP) != 0u || shape == SHAPE_TILE || shape == SHAPE_SLAB
        || shape == SHAPE_GHOST) {
        strip = 0u;
    }
    out.strip = strip;
    var eave = drawn;
    if (shape == SHAPE_HALL) {
        eave = drawn - rise;
    }
    out.facade = z / max(eave, 1e-6);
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
    @location(10) id: u32,
};

@vertex
fn vs_pick_block(v: BlockIn) -> PickOut {
    let flat = globals.params.w;
    let height = mix(v.height_a, v.height_b, globals.params.x);
    var lift = FLAT_LIFT_BLOCK;
    if (draw.offset.w > 0.5) {
        lift = FLAT_LIFT_PLATE;
    }
    let z = v.position.z * height * (1.0 - flat) + lift * globals.view_mode.x * flat;
    let local = vec3<f32>(v.local_xy + v.position.xy * v.size, z);
    var out: PickOut;
    out.clip = globals.view_proj * vec4<f32>(local + draw.offset.xyz, 1.0);
    out.id = v.id;
    out.strip = 0u;
    out.facade = 0.0;
    return out;
}

fn floor_word(i: u32) -> u32 {
    let at = vec2<i32>(i32(i % FLOOR_TABLE_WIDTH), i32(i / FLOOR_TABLE_WIDTH));
    return textureLoad(floor_table, at, 0).r;
}

// Band of `strip` at `v` (share of the facade height from the top), plus
// one; 0 for a strip past the table. The same search as `facade_floors`.
fn floor_band(strip: u32, v: f32) -> u32 {
    let offset = strip >> 8u;
    let count = strip & 0xFFu;
    let dims = textureDimensions(floor_table);
    if (count == 0u || offset + count > dims.x * dims.y) {
        return 0u;
    }
    let t = u32(v * 65535.0);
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
    return min(lo, count - 1u) + 1u;
}

@fragment
fn fs_pick(in: PickOut) -> @location(0) vec4<u32> {
    var floor = 0u;
    if (globals.params.z > 0.0 && in.strip != 0u) {
        floor = floor_band(in.strip, 1.0 - clamp(in.facade, 0.0, 1.0));
    }
    return vec4<u32>(in.id, floor, 0u, 0u);
}
