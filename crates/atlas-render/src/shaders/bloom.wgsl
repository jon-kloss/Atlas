// Bloom (#114, SDD 4.4 Night "soft bloom"). Runs on the resolved HDR scene
// texture, whose alpha channel holds how strongly each pixel emits (rims,
// glowing edges, lit floors; 0 for the ground and plain glass).
//
// - fs_prefilter: the first level down. 13 bilinear taps of colour x
//   emission, then a soft threshold.
// - fs_down: each further level down, the same 13 taps.
// - fs_up: each level back up: this level's own value plus a 3 x 3 tent
//   over the level below it (already summed), into a separate texture, so
//   no blending is needed.
// The tone-map pass adds the top level of the up chain to the scene.
//
// Full-screen triangles only, no compute, no storage: WebGL2 runs it.

struct Bloom {
    // xy: the tap step in uv (one source texel, or two when the first
    // level is a quarter of the scene). z: threshold, w: knee.
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> bloom: Bloom;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var linear_clamp: sampler;
// fs_up only: this level's own downsampled value.
@group(0) @binding(3) var own: texture_2d<f32>;

struct FullScreen {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_bloom(@builtin(vertex_index) index: u32) -> FullScreen {
    // (-1,-1), (3,-1), (-1,3): covers the viewport with one triangle.
    let x = f32((index << 1u) & 2u);
    let y = f32(index & 2u);
    var out: FullScreen;
    out.position = vec4<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2<f32>(x, 1.0 - y);
    return out;
}

fn tap(uv: vec2<f32>, emissive: bool) -> vec3<f32> {
    let c = textureSampleLevel(source, linear_clamp, uv, 0.0);
    // max() also drops NaN and negative values.
    let rgb = max(c.rgb, vec3<f32>(0.0));
    if (emissive) {
        return rgb * clamp(c.a, 0.0, 1.0);
    }
    return rgb;
}

// 13 taps: a 4 x 4 texel box in the middle and four 2 x 2 texel boxes
// around it, weighted 0.5 and 0.125 x 4; bilinear filtering reads 36 texels
// with them.
fn down13(uv: vec2<f32>, emissive: bool) -> vec3<f32> {
    let t = bloom.params.xy;
    let a = tap(uv + t * vec2<f32>(-2.0, -2.0), emissive);
    let b = tap(uv + t * vec2<f32>(0.0, -2.0), emissive);
    let c = tap(uv + t * vec2<f32>(2.0, -2.0), emissive);
    let d = tap(uv + t * vec2<f32>(-2.0, 0.0), emissive);
    let e = tap(uv, emissive);
    let f = tap(uv + t * vec2<f32>(2.0, 0.0), emissive);
    let g = tap(uv + t * vec2<f32>(-2.0, 2.0), emissive);
    let h = tap(uv + t * vec2<f32>(0.0, 2.0), emissive);
    let i = tap(uv + t * vec2<f32>(2.0, 2.0), emissive);
    let j = tap(uv + t * vec2<f32>(-1.0, -1.0), emissive);
    let k = tap(uv + t * vec2<f32>(1.0, -1.0), emissive);
    let l = tap(uv + t * vec2<f32>(-1.0, 1.0), emissive);
    let m = tap(uv + t * vec2<f32>(1.0, 1.0), emissive);
    var sum = (j + k + l + m) * 0.125;
    sum += (a + b + d + e) * 0.03125;
    sum += (b + c + e + f) * 0.03125;
    sum += (d + e + g + h) * 0.03125;
    sum += (e + f + h + i) * 0.03125;
    return sum;
}

// Keeps what is above the threshold, with a quadratic knee below it so
// the bloom fades in rather than switching on.
fn threshold(c: vec3<f32>) -> vec3<f32> {
    let t = bloom.params.z;
    let knee = max(bloom.params.w, 1e-4);
    let brightness = max(c.r, max(c.g, c.b));
    var soft = clamp(brightness - t + knee, 0.0, 2.0 * knee);
    soft = soft * soft / (4.0 * knee);
    let keep = max(soft, brightness - t) / max(brightness, 1e-4);
    return c * keep;
}

@fragment
fn fs_prefilter(in: FullScreen) -> @location(0) vec4<f32> {
    return vec4<f32>(threshold(down13(in.uv, true)), 1.0);
}

@fragment
fn fs_down(in: FullScreen) -> @location(0) vec4<f32> {
    return vec4<f32>(down13(in.uv, false), 1.0);
}

@fragment
fn fs_up(in: FullScreen) -> @location(0) vec4<f32> {
    let t = bloom.params.xy;
    var sum = textureSampleLevel(source, linear_clamp, in.uv, 0.0).rgb * 4.0;
    sum += textureSampleLevel(source, linear_clamp, in.uv + t * vec2<f32>(-1.0, 0.0), 0.0).rgb * 2.0;
    sum += textureSampleLevel(source, linear_clamp, in.uv + t * vec2<f32>(1.0, 0.0), 0.0).rgb * 2.0;
    sum += textureSampleLevel(source, linear_clamp, in.uv + t * vec2<f32>(0.0, -1.0), 0.0).rgb * 2.0;
    sum += textureSampleLevel(source, linear_clamp, in.uv + t * vec2<f32>(0.0, 1.0), 0.0).rgb * 2.0;
    sum += textureSampleLevel(source, linear_clamp, in.uv + t * vec2<f32>(-1.0, -1.0), 0.0).rgb;
    sum += textureSampleLevel(source, linear_clamp, in.uv + t * vec2<f32>(1.0, -1.0), 0.0).rgb;
    sum += textureSampleLevel(source, linear_clamp, in.uv + t * vec2<f32>(-1.0, 1.0), 0.0).rgb;
    sum += textureSampleLevel(source, linear_clamp, in.uv + t * vec2<f32>(1.0, 1.0), 0.0).rgb;
    let mine = textureSampleLevel(own, linear_clamp, in.uv, 0.0).rgb;
    return vec4<f32>(mine + sum / 16.0, 1.0);
}
