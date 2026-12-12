// Web map page (#16, decision 0016): the renderer compiled to WebAssembly
// draws the synthetic city into a canvas inside the webview and flies the
// frame benchmark's camera path. Loaded only by `atlas-app --webmap` or
// `atlas-app --bench webmap-frame`; the default shell never loads it and
// keeps drawing the map natively under the webview (SDD 18.8).
//
// The WebAssembly module is built by `pnpm webmap:wasm` into
// `public/webmap/` (not committed).

import "../styles.css";
import "./webmap.css";
import {
  addGpuTimes,
  countAbove,
  type FrameSample,
  type FrameStats,
  resolveConfig,
  timerResolution,
  type WebmapConfig,
} from "./measure";

/** The parts of the wasm-bindgen output this page uses. */
interface WebMapHandle {
  restart(): void;
  frame(index: number): FrameStats;
  take_gpu_times(): Float64Array;
  adapter_info(): Record<string, unknown>;
  facts(): Record<string, unknown>;
}

interface AtlasWebModule {
  default(options: { module_or_path: BufferSource }): Promise<{ memory: WebAssembly.Memory }>;
  WebMap: {
    start(
      canvas: HTMLElement,
      buildings: number,
      seed: string,
      frames: number,
      quality: string,
    ): Promise<WebMapHandle>;
  };
}

declare global {
  interface Window {
    /** Set by the shell's initialization script. */
    __ATLAS_WEBMAP__?: Record<string, unknown>;
    /** The finished results, for headless checks. */
    __ATLAS_WEBMAP_RESULT__?: unknown;
    __TAURI_INTERNALS__?: { invoke(cmd: string, args: unknown): Promise<unknown> };
  }
}

const WASM_JS = "/webmap/atlas_web.js";
const WASM_BIN = "/webmap/atlas_web_bg.wasm";

const statusLine = document.getElementById("status");

function status(text: string): void {
  if (statusLine) statusLine.textContent = text;
  console.log(`atlas-webmap: ${text}`);
}

function nextFrame(): Promise<number> {
  return new Promise((resolve) => requestAnimationFrame(resolve));
}

function config(): WebmapConfig {
  const fromUrl: Record<string, unknown> = {};
  new URLSearchParams(location.search).forEach((v, k) => {
    fromUrl[k] = v;
  });
  return resolveConfig(window.__ATLAS_WEBMAP__ ?? fromUrl);
}

/** Sends the results to the shell, or leaves them on the page in a browser. */
async function deliver(result: Record<string, unknown>): Promise<void> {
  window.__ATLAS_WEBMAP_RESULT__ = result;
  const tauri = window.__TAURI_INTERNALS__;
  if (tauri) {
    await tauri.invoke("webmap_report", { result });
  }
}

function backendName(backend: unknown): string {
  if (backend === "BrowserWebGpu") return "WebGPU";
  if (backend === "Gl") return "WebGL2";
  return String(backend);
}

async function run(): Promise<void> {
  // Tells the shell the page loaded, so it stops its page-load deadline (#43).
  try {
    await window.__TAURI_INTERNALS__?.invoke("webmap_started", {});
  } catch {
    // Only the shell's deadline depends on this; measuring goes on.
  }
  const cfg = config();
  const canvas = document.getElementById("map");
  if (!canvas) throw new Error("missing #map element");
  // The backing store is set in device pixels; the element's CSS size is
  // that divided by the device pixel ratio, so one canvas pixel is one
  // physical pixel (decision 0002).
  const dpr = window.devicePixelRatio || 1;
  canvas.setAttribute("width", String(cfg.width));
  canvas.setAttribute("height", String(cfg.height));
  canvas.style.width = `${cfg.width / dpr}px`;
  canvas.style.height = `${cfg.height / dpr}px`;

  const resolution = timerResolution(() => performance.now());

  status("Loading WebAssembly");
  const tLoad = performance.now();
  let mod: AtlasWebModule;
  let bytes: ArrayBuffer;
  try {
    // A full URL, so the dev server leaves the import alone: the module is a
    // static file from public/, not a source module.
    const jsUrl = new URL(WASM_JS, location.href).href;
    mod = (await import(/* @vite-ignore */ jsUrl)) as AtlasWebModule;
    const response = await fetch(new URL(WASM_BIN, location.href).href);
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    bytes = await response.arrayBuffer();
  } catch (e) {
    throw new Error(
      `the WebAssembly module is missing (${String(e)}); build it with \`pnpm --dir ui webmap:wasm\``,
    );
  }
  const exports = await mod.default({ module_or_path: bytes });
  const wasmLoadMs = performance.now() - tLoad;

  status(`Generating ${cfg.buildings.toLocaleString("en")} buildings in WebAssembly`);
  await nextFrame();
  const map = await mod.WebMap.start(
    canvas,
    cfg.buildings,
    cfg.seed,
    cfg.frames,
    cfg.quality,
  );
  const adapter = map.adapter_info();
  const facts = map.facts();
  const backend = backendName(adapter.backend);
  console.log(`atlas-webmap: backend ${backend}, adapter ${String(adapter.name)}`);

  map.frame(0);
  const firstFrameMs = performance.now();
  const memoryAfterSetup = exports.memory.buffer.byteLength;
  status(`${backend} (${String(adapter.name)})`);

  const common = {
    version: 1,
    webview: {
      user_agent: navigator.userAgent,
      device_pixel_ratio: dpr,
      cross_origin_isolated: window.crossOriginIsolated === true,
      timer_resolution_ms: resolution,
      inner_width: window.innerWidth,
      inner_height: window.innerHeight,
    },
    adapter,
    facts,
    backend,
    wasm_bytes: bytes.byteLength,
    wasm_load_ms: wasmLoadMs,
    load_to_first_frame_ms: firstFrameMs,
    wasm_memory_after_setup_bytes: memoryAfterSetup,
  };

  if (!cfg.bench) {
    // View mode: fly the path forever.
    for (let i = 1; ; i++) {
      await nextFrame();
      map.frame(i);
    }
  }

  // Warm-up pass, then the measured pass, one frame per animation frame.
  status(`${backend}: warm-up pass`);
  for (let i = 1; i < cfg.frames; i++) {
    await nextFrame();
    map.frame(i);
  }
  map.take_gpu_times();
  map.restart();
  status(`${backend}: measuring ${cfg.frames} frames`);

  const samples: FrameSample[] = [];
  const frameNumbers: number[] = [];
  const gpu = new Map<number, number>();
  let skipped = 0;
  let last = await nextFrame();
  for (let i = 0; i < cfg.frames; i++) {
    const t0 = performance.now();
    const s = map.frame(i);
    const cpu = performance.now() - t0;
    addGpuTimes(gpu, map.take_gpu_times());
    if (s.skipped !== null) {
      // As the native frame suite does: a frame not drawn during the
      // measured pass makes the pass invalid, rather than a fast sample.
      skipped++;
      throw new Error(`measured frame ${i} was not drawn (${s.skipped}); run abandoned`);
    }
    const ts = await nextFrame();
    samples.push({
      interval_ms: ts - last,
      cpu_ms: cpu,
      wasm_frame_ms: s.frame_ms,
      select_ms: s.select_ms,
      encode_ms: s.encode_ms,
      gpu_ms: null,
      instances: s.instances,
      plate_instances: s.plate_instances,
      draw_calls: s.draw_calls,
    });
    frameNumbers.push(s.frame_number);
    last = ts;
  }
  // Late timestamp read-backs.
  for (let i = 0; i < 30; i++) {
    await nextFrame();
    addGpuTimes(gpu, map.take_gpu_times());
  }
  samples.forEach((s, i) => {
    s.gpu_ms = frameNumbers[i] >= 0 ? (gpu.get(frameNumbers[i]) ?? null) : null;
  });

  const result = {
    ...common,
    frames_skipped: skipped,
    wasm_memory_end_bytes: exports.memory.buffer.byteLength,
    samples,
  };
  status(
    `${backend}: done, ${countAbove(samples, 16.7)} frames over 16.7 ms, ` +
      `${countAbove(samples, 33.3)} over 33.3 ms`,
  );
  await deliver(result);
}

run().catch(async (e: unknown) => {
  const message = e instanceof Error ? e.message : String(e);
  status(`Web map failed: ${message}`);
  console.error(e);
  if (config().bench) {
    await deliver({ version: 1, error: message, user_agent: navigator.userAgent }).catch(
      console.error,
    );
  }
});
