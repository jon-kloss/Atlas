//! The wasm-bindgen API. WebAssembly only.

#[path = "../../atlas-render/examples/scene_glue/mod.rs"]
mod scene_glue;

use atlas_layout::{SyntheticParams, TileTree, generate};
use atlas_render::{BuildingBatch, PhysicalSize, RenderTarget, Renderer, RendererOptions};
use atlas_scene::{Caps, LodParams, SceneData, Selection, select};
use js_sys::{Object, Reflect};
use scene_glue::{LEAF_CELLS, SceneGpu, view_of};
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
    scene: SceneData,
    gpu: SceneGpu,
    renderer: Renderer,
    extent: (u32, u32),
    size: (u32, u32),
    frames: u32,
    previous: Option<Selection>,
    batches: Vec<BuildingBatch>,
    buildings: u32,
    seed: u64,
    generate_ms: f64,
    scene_build_ms: f64,
    renderer_start_ms: f64,
    upload_ms: f64,
    instance_bytes: f64,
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
    ) -> Result<WebMap, JsError> {
        let seed = parse_seed(seed).map_err(|e| JsError::new(&e))?;
        if frames == 0 {
            return Err(JsError::new("frames must be at least 1"));
        }
        let t = now_ms();
        let city = generate(&SyntheticParams {
            buildings,
            seed,
            ..SyntheticParams::default()
        });
        let generate_ms = now_ms() - t;
        let t = now_ms();
        let tree = TileTree::build(
            city.extent,
            &city.buildings,
            &city.modules,
            &city.districts,
            LEAF_CELLS,
        );
        let scene = SceneData::build(&city, tree);
        let scene_build_ms = now_ms() - t;
        let extent = city.extent;
        drop(city);

        let size = (canvas.width(), canvas.height());
        let t = now_ms();
        let options = RendererOptions {
            gpu_timing: true,
            ..RendererOptions::default()
        };
        let mut renderer = Renderer::new(
            RenderTarget::Canvas(canvas),
            PhysicalSize::new(size.0, size.1),
            options,
        )
        .await
        .map_err(|e| JsError::new(&e.to_string()))?;
        let renderer_start_ms = now_ms() - t;
        let t = now_ms();
        let gpu = SceneGpu::upload(&mut renderer, &scene);
        let upload_ms = now_ms() - t;
        let instance_bytes = ((scene.buildings.len()
            + scene.module_blocks.len()
            + scene.district_blocks.len()
            + scene.district_plates.len()
            + scene.module_plates.len())
            * 32) as f64;
        Ok(WebMap {
            scene,
            gpu,
            renderer,
            extent,
            size,
            frames,
            previous: None,
            batches: Vec::new(),
            buildings,
            seed,
            generate_ms,
            scene_build_ms,
            renderer_start_ms,
            upload_ms,
            instance_bytes,
        })
    }

    /// Forgets the previous frame's selection, as the native benchmark does
    /// at the start of each pass.
    pub fn restart(&mut self) {
        self.previous = None;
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
        let t = now_ms();
        let selection = select(
            &self.scene,
            &view_of(&camera),
            Caps::default(),
            &LodParams::default(),
            self.previous.as_ref(),
        );
        let select_ms = now_ms() - t;
        self.gpu.batches(&selection, &mut self.batches);
        let stats = self.renderer.render(&camera, &self.batches);
        self.previous = Some(selection);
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
            self.renderer.frames_drawn().saturating_sub(1) as f64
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
        self.renderer
            .take_gpu_times()
            .into_iter()
            .flat_map(|(frame, ms)| [frame as f64, ms])
            .collect()
    }

    /// The adapter as wgpu reports it: `{ name, vendor, device, device_type,
    /// backend, driver, driver_info }`. `backend` is `BrowserWebGpu` or `Gl`
    /// (WebGL2).
    pub fn adapter_info(&self) -> Object {
        let info = self.renderer.adapter_info();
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
            self.renderer
                .surface_format()
                .map_or_else(|| "none".to_string(), |f| format!("{f:?}")),
        );
        set(
            &out,
            "present_mode",
            self.renderer
                .present_mode()
                .map_or_else(|| "none".to_string(), |p| format!("{p:?}")),
        );
        set(&out, "gpu_timing", self.renderer.gpu_timing_supported());
        set(&out, "generate_ms", self.generate_ms);
        set(&out, "scene_build_ms", self.scene_build_ms);
        set(&out, "renderer_start_ms", self.renderer_start_ms);
        set(&out, "upload_ms", self.upload_ms);
        set(&out, "instance_bytes", self.instance_bytes);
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
