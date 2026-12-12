// Tone-map pass (#113): one full-screen triangle that reads the resolved
// high-dynamic-range scene texel for texel, adds the bloom (#114), maps it
// to 0..1 and, when the
// output has no sRGB view, encodes sRGB. `tone_map` in `quality.rs` is the
// same curve on the CPU, for tests.

struct Post {
    // x: operator (0 filmic, 1 clamp), y: 1 when the output has no sRGB
    // view and this pass must encode sRGB itself, z: weight of the bloom
    // texture (0 when none is drawn).
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> post: Post;
@group(0) @binding(1) var scene: texture_2d<f32>;
// The top of the bloom chain (`bloom.wgsl`), or 1 x 1 black.
@group(0) @binding(2) var bloom: texture_2d<f32>;
@group(0) @binding(3) var bloom_sampler: sampler;

const KNEE: f32 = 0.95;

@vertex
fn vs_post(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    // (-1,-1), (3,-1), (-1,3): covers the viewport with one triangle.
    let x = f32((index << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(index & 2u) * 2.0 - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}

fn filmic(x: vec3<f32>) -> vec3<f32> {
    let t = (x - vec3<f32>(KNEE)) / (1.0 - KNEE);
    let shoulder = vec3<f32>(KNEE) + (1.0 - KNEE) * t / (vec3<f32>(1.0) + t);
    return select(shoulder, x, x <= vec3<f32>(KNEE));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

@fragment
fn fs_post(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let hdr = textureLoad(scene, vec2<i32>(frag.xy), 0).rgb;
    let uv = frag.xy / vec2<f32>(textureDimensions(scene));
    let glow = textureSampleLevel(bloom, bloom_sampler, uv, 0.0).rgb;
    // max() also turns a NaN into 0 on every backend we target.
    let x = max(hdr + glow * post.params.z, vec3<f32>(0.0));
    var mapped: vec3<f32>;
    if (post.params.x > 0.5) {
        mapped = min(x, vec3<f32>(1.0));
    } else {
        mapped = filmic(x);
    }
    if (post.params.y > 0.5) {
        mapped = linear_to_srgb(mapped);
    }
    return vec4<f32>(mapped, 1.0);
}
