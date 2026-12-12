//! The wasm-bindgen API. WebAssembly only.

use atlas_layout::SyntheticParams;
use atlas_render::synthetic::synthetic_scene;
use atlas_render::{
    MapRenderer, PhysicalSize, RenderQuality, RenderTarget, Renderer, RendererOptions,
};
use js_sys::{Object, Reflect};
use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

fn now_ms() -> f64 {
    web_sys::window()
        .and_then(|w| w.performance())
        .map_or(0.0, |p| p.now())
}

fn set(obj: &Object, key: &str, value: impl Into<JsValue>) {
    // Setting a plain property on a fresh object cannot fail.
    let _ = Reflect::set(obj, &JsValue::from_str(key), &value.into());
}

/// The city on a canvas, ready to fly the path.
#[wasm_bindgen]
pub struct WebMap {
    map: MapRenderer,
    extent: (u32, u32),
    size: (u32, u32),
    frames: u32,
    buildings: u32,
    seed: u64,
    generate_ms: f64,
    scene_build_ms: f64,
    renderer_start_ms: f64,
    upload_ms: f64,
    instance_bytes: f64,
    quality: RenderQuality,
}

#[wasm_bindgen]
impl WebMap {
    /// Generates `buildings` buildings with `seed` (a decimal or `0x` hex
    /// string, empty for the generator's default), builds the scene, opens
    /// the GPU on `canvas` at its current backing size (`canvas.width` by
    /// `canvas.height`, device pixels) and uploads the scene. The path has
    /// `frames` frames.
    pub async fn start(
        canvas: HtmlCanvasElement,
        buildings: u32,
        seed: &str,
        frames: u32,
        quality: &str,
    ) -> Result<WebMap, JsError> {
        let quality = crate::quality::parse(quality).map_err(|e| JsError::new(&e))?;
        let seed = parse_seed(seed).map_err(|e| JsError::new(&e))?;
        if frames == 0 {
            return Err(JsError::new("frames must be at least 1"));
        }
        // The city through the scene worker, run synchronously: there are
        // no threads here (#106).
        let built = synthetic_scene(buildings, seed);
        let generate_ms = built.generate_ms;
        let scene_build_ms = built.build_ms;
        let extent = built.extent;
        let batches = built.batches;

        let size = (canvas.width(), canvas.height());
        let t = now_ms();
        let options = RendererOptions {
            gpu_timing: true,
            quality,
            ..RendererOptions::default()
        };
        let renderer = Renderer::new(
            RenderTarget::Canvas(canvas),
            PhysicalSize::new(size.0, size.1),
            options,
        )
        .await
        .map_err(|e| JsError::new(&e.to_string()))?;
        let renderer_start_ms = now_ms() - t;
        let t = now_ms();
        let mut map = MapRenderer::new(renderer);
        for b in &batches {
            map.apply(b, 0.0)
                .map_err(|e| JsError::new(&e.to_string()))?;
        }
        drop(batches);
        let upload_ms = now_ms() - t;
        let instance_bytes = map.instance_bytes() as f64;
        Ok(WebMap {
            map,
            extent,
            size,
            frames,
            buildings,
            seed,
            generate_ms,
            scene_build_ms,
            renderer_start_ms,
            upload_ms,
            instance_bytes,
            quality,
        })
    }

    /// Forgets the previous frame's selection, as the native benchmark does
    /// at the start of each pass.
    pub fn restart(&mut self) {
        self.map.forget_selection();
    }

    /// Selects and draws path frame `index` (wrapped into the path). Returns
    /// `{ instances, plate_instances, draw_calls, select_ms, encode_ms,
    /// frame_ms, frame_number, skipped }`: `frame_ms` is the whole call in
    /// WebAssembly (selection, batching, encoding and submitting);
    /// `frame_number` matches the numbers of `take_gpu_times` (-1 if skipped); `skipped` is
    /// the reason when nothing was drawn, else `null`.
    pub fn frame(&mut self, index: u32) -> Object {
        let start = now_ms();
        let camera = crate::path::camera(self.extent, self.size, index % self.frames, self.frames);
        let select_ms = self.map.prepare_at(&camera, start);
        let stats = self.map.draw(&camera, start).render;
        let out = Object::new();
        set(&out, "instances", stats.instances);
        set(&out, "plate_instances", stats.plate_instances);
        set(&out, "draw_calls", stats.draw_calls);
        set(&out, "select_ms", select_ms);
        set(&out, "encode_ms", stats.cpu_encode_ms);
        // The number `take_gpu_times` reports for this frame; -1 when the
        // frame was skipped (nothing drawn, no GPU time of its own).
        let frame_number = if stats.skipped.is_some() {
            -1.0
        } else {
            self.map.renderer().frames_drawn().saturating_sub(1) as f64
        };
        set(&out, "frame_number", frame_number);
        set(
            &out,
            "skipped",
            stats
                .skipped
                .map_or(JsValue::NULL, |s| JsValue::from_str(&format!("{s:?}"))),
        );
        set(&out, "frame_ms", now_ms() - start);
        out
    }

    /// Map pass GPU times read back since the last call, as a flat array
    /// `[frame_number, ms, frame_number, ms, ...]`. Empty when the adapter
    /// lacks timestamp queries.
    pub fn take_gpu_times(&mut self) -> Vec<f64> {
        self.map
            .renderer_mut()
            .take_gpu_times()
            .into_iter()
            .flat_map(|(frame, ms)| [frame as f64, ms])
            .collect()
    }

    /// The adapter as wgpu reports it: `{ name, vendor, device, device_type,
    /// backend, driver, driver_info }`. `backend` is `BrowserWebGpu` or `Gl`
    /// (WebGL2).
    pub fn adapter_info(&self) -> Object {
        let info = self.map.renderer().adapter_info();
        let out = Object::new();
        set(&out, "name", info.name.clone());
        set(&out, "vendor", info.vendor);
        set(&out, "device", info.device);
        set(&out, "device_type", format!("{:?}", info.device_type));
        set(&out, "backend", format!("{:?}", info.backend));
        set(&out, "driver", info.driver.clone());
        set(&out, "driver_info", info.driver_info.clone());
        out
    }

    /// Run facts for the report: city, path and set-up times.
    pub fn facts(&self) -> Object {
        let out = Object::new();
        set(&out, "buildings", self.buildings);
        set(&out, "seed", format!("{:#018x}", self.seed));
        set(&out, "frames", self.frames);
        set(&out, "extent_w", self.extent.0);
        set(&out, "extent_h", self.extent.1);
        set(
            &out,
            "path_hash",
            format!("{:#018x}", crate::path::hash(self.extent, self.frames)),
        );
        set(&out, "surface_w", self.size.0);
        set(&out, "surface_h", self.size.1);
        set(
            &out,
            "surface_format",
            self.map
                .renderer()
                .surface_format()
                .map_or_else(|| "none".to_string(), |f| format!("{f:?}")),
        );
        set(
            &out,
            "present_mode",
            self.map
                .renderer()
                .present_mode()
                .map_or_else(|| "none".to_string(), |p| format!("{p:?}")),
        );
        set(
            &out,
            "gpu_timing",
            self.map.renderer().gpu_timing_supported(),
        );
        set(&out, "generate_ms", self.generate_ms);
        set(&out, "scene_build_ms", self.scene_build_ms);
        set(&out, "renderer_start_ms", self.renderer_start_ms);
        set(&out, "upload_ms", self.upload_ms);
        set(&out, "instance_bytes", self.instance_bytes);
        let q = crate::quality::facts(self.map.renderer(), self.quality);
        let render = Object::new();
        set(&render, "aa", q.aa);
        set(&render, "samples", q.samples);
        set(&render, "hdr", q.hdr);
        let caps = Object::new();
        set(&caps, "hdr", q.caps_hdr);
        set(&caps, "msaa4", q.caps_msaa4);
        set(&caps, "msaa4_ldr", q.caps_msaa4_ldr);
        set(&render, "caps", caps);
        // A u64 would arrive as a BigInt; the byte count is far below 2^53.
        set(&render, "target_bytes", q.target_bytes as f64);
        if let Some((aa, hdr)) = q.reduced_from {
            set(&render, "reduced_from", crate::quality::label(&aa, hdr));
        }
        set(&out, "render", render);
        out
    }
}

/// Decimal, or hexadecimal with a `0x` prefix; empty is the default seed.
fn parse_seed(s: &str) -> Result<u64, String> {
    let t = s.trim().replace('_', "");
    if t.is_empty() {
        return Ok(SyntheticParams::default().seed);
    }
    match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => t.parse(),
    }
    .map_err(|_| format!("invalid seed {s:?}: use a decimal or 0x hex number"))
}
