//! One frame: the batches to draw, the per-frame encode and submit, and the
//! [`FrameStats`] it reports.

use std::ops::Range;

use atlas_scene::{BatchFade, Shape};
use glam::DVec3;

use super::Renderer;
use super::buffers::{BufferId, lookup};
use super::passes::scene::{Animated, Drawn};
use super::passes::text::TextPass;
use super::quality::ToneMap;
use super::target::{AcquiredSurface, PresentFrame};
use crate::camera::MapCamera;

/// One draw: a range of instances from one uploaded buffer, positioned
/// relative to `origin` (world cells, `f64`). The buffer decides what is
/// drawn: buildings from [`Renderer::upload_instances`], blocks or plates
/// from [`Renderer::upload_blocks`].
///
/// Many batches may share one buffer; consecutive batches on the same buffer
/// do not rebind it.
///
/// `shape` picks the mesh a building batch is drawn with (one instanced draw
/// per shape, SDD 18.5); ghosts also take their own pipeline. Block and
/// plate batches ignore it and draw boxes.
///
/// `fade` is the cross-fade side (#112): a fading batch is drawn with an
/// ordered-dither discard so that the incoming and outgoing forms of a tile
/// share its pixels; [`BatchFade::Solid`] draws every pixel and keeps early
/// depth testing.
#[derive(Clone, Debug, PartialEq)]
pub struct BuildingBatch {
    pub buffer: BufferId,
    pub origin: DVec3,
    pub instances: Range<u32>,
    pub shape: Shape,
    pub fade: BatchFade,
}

/// Why a frame was not drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameSkip {
    /// The surface has zero width or height (for example, minimised).
    ZeroSize,
    /// The window is hidden.
    Occluded,
    /// Acquiring the next texture timed out.
    Timeout,
    /// The surface was reconfigured; draw again.
    Reconfigured,
    /// The surface was lost and created again; draw again.
    Recreated,
    /// The surface was lost and could not be created again (logged). Drawing
    /// again will not help until the window changes; do not redraw in a loop.
    SurfaceLost,
    /// wgpu reported a validation error while acquiring the texture.
    Validation,
    /// The last size given to [`Renderer::resize`] exceeds the adapter's
    /// texture limit. The old target is kept; drawing resumes on the next
    /// valid resize.
    Oversize,
}

/// What one call to [`Renderer::render`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameStats {
    /// Building instances drawn (buildings plus merged blocks, decision 0004).
    /// Ground and plates are not counted.
    pub instances: u32,
    /// Plate instances drawn ([`BlockRole::Plate`](crate::BlockRole::Plate)).
    /// Not building instances; their draws count in `draw_calls`.
    pub plate_instances: u32,
    /// Every draw call issued, ground and text included (the 200 cap,
    /// decision 0004).
    pub draw_calls: u32,
    /// Of `draw_calls`, the text pass's: one per font page with glyphs.
    pub text_draw_calls: u32,
    /// Of `draw_calls`, the post passes': 1 (the tone map) with HDR, 0
    /// without (#113), plus the bloom draws.
    pub post_draw_calls: u32,
    /// Of `post_draw_calls`, the bloom passes' (#114): 9 at full bloom, 5
    /// at half, 0 without bloom or in Blueprint.
    pub bloom_draw_calls: u32,
    /// Of `draw_calls`, the pick pass's (#109): the most draws one pick
    /// submitted since the previous frame took, at most
    /// [`PICK_MAX_DRAWS`](crate::PICK_MAX_DRAWS), the room selection keeps
    /// back. Every pick is its own small submission between frames, so a
    /// frame's budget holds one pick; `picks` says how many there were.
    pub pick_draw_calls: u32,
    /// Picks drawn since the previous frame (#109).
    pub picks: u32,
    /// Ribbons drawn (#437): at most 150 (SDD 19). Not building instances.
    pub ribbons: u32,
    /// Of `draw_calls`, the ribbon pass's: at most
    /// [`RIBBON_MAX_DRAWS`](crate::RIBBON_MAX_DRAWS), kept back from
    /// selection while ribbons are held.
    pub ribbon_draw_calls: u32,
    /// Glyph quads drawn. Not building instances: they do not count against
    /// the 4,000-instance cap.
    pub glyphs: u32,
    /// CPU time to write the uniforms, encode the pass and submit it, in
    /// milliseconds. Acquiring and presenting the surface texture are not
    /// included. Measured with
    /// `std::time::Instant` on native targets and `performance.now()` on
    /// WebAssembly, whose resolution the browser sets.
    pub cpu_encode_ms: f64,
    /// Time spent getting the surface texture, in milliseconds. With vsync
    /// this is where a thread that draws faster than the display waits
    /// (#50). Zero for an offscreen target.
    pub acquire_ms: f64,
    /// Time spent presenting the surface texture (and reconfiguring the
    /// surface when acquiring asked for it), in milliseconds.
    pub present_ms: f64,
    /// `Some` when nothing was drawn; the counts above are then zero.
    pub skipped: Option<FrameSkip>,
}

impl FrameStats {
    pub(super) fn skipped(reason: FrameSkip) -> Self {
        Self {
            skipped: Some(reason),
            ..Self::default()
        }
    }
}

/// Elapsed wall-clock time, in milliseconds, on every target.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct Stopwatch(std::time::Instant);
#[cfg(not(target_arch = "wasm32"))]
impl Stopwatch {
    pub(crate) fn start() -> Self {
        Self(std::time::Instant::now())
    }
    pub(crate) fn ms(&self) -> f64 {
        self.0.elapsed().as_secs_f64() * 1000.0
    }
}

/// `performance.now()` in the browser, in milliseconds; its resolution is
/// set by the browser (coarse in WebKit unless the page is cross-origin
/// isolated). 0.0 outside a window context.
#[cfg(target_arch = "wasm32")]
fn now_ms() -> f64 {
    web_sys::window()
        .and_then(|w| w.performance())
        .map_or(0.0, |p| p.now())
}

/// Elapsed wall-clock time, in milliseconds, on every target.
#[cfg(target_arch = "wasm32")]
pub(crate) struct Stopwatch(f64);
#[cfg(target_arch = "wasm32")]
impl Stopwatch {
    pub(crate) fn start() -> Self {
        Self(now_ms())
    }
    pub(crate) fn ms(&self) -> f64 {
        now_ms() - self.0
    }
}

impl Renderer {
    /// Frames drawn so far by [`Renderer::render`]; skipped frames are not
    /// counted. The frame just drawn has number `frames_drawn() - 1`, which
    /// is the number [`Renderer::take_gpu_times`] reports for it.
    #[must_use]
    pub fn frames_drawn(&self) -> u64 {
        self.frames_drawn
    }

    /// Sets the text drawn from the next frame on, replacing the previous
    /// set: laid out now, drawn over the scene in every frame until the next
    /// call (an empty slice clears it). World anchors follow the camera.
    /// The text pass is created, and its two font pages decoded and
    /// uploaded, on the first call with any glyph, here rather than in the
    /// frame, so the first frame with text does not stall.
    pub fn draw_text(&mut self, items: &[crate::TextItem]) {
        self.placed_text = crate::text::place(items);
        if self.text.is_none() && self.placed_text.glyphs() > 0 {
            self.text = Some(TextPass::new(&self.device, &self.queue, self.color_format));
        }
    }

    /// Draw calls the current text set takes per frame: one per font page
    /// with glyphs, so at most 2 (one page per font, two fonts).
    #[must_use]
    pub fn text_draw_calls(&self) -> u32 {
        self.placed_text
            .faces
            .iter()
            .filter(|f| !f.is_empty())
            .count() as u32
    }

    /// Draw calls the post passes take per frame: 1 (the tone map) with
    /// HDR, else 0 (#113), plus [`Renderer::bloom_draw_calls`].
    #[must_use]
    pub fn post_draw_calls(&self) -> u32 {
        u32::from(self.post.is_some()) + self.bloom_draw_calls()
    }

    /// Whether frames draw bloom: bloom is in the quality drawn, which it
    /// never is in Blueprint (SDD 4.4).
    #[must_use]
    pub fn bloom_drawn(&self) -> bool {
        self.post.is_some() && self.bloom.draw_calls() > 0
    }

    /// Draw calls the bloom passes take per frame (#114): 9 at full, 5 at
    /// half, else 0.
    #[must_use]
    pub fn bloom_draw_calls(&self) -> u32 {
        if self.bloom_drawn() {
            self.bloom.draw_calls()
        } else {
            0
        }
    }

    /// Draw calls every frame takes besides the scene's: text and post
    /// passes, bloom included, the most one pick takes
    /// ([`PICK_MAX_DRAWS`](crate::PICK_MAX_DRAWS), #109), kept back always
    /// so hovering never changes the selection, and the ribbon pass's
    /// while ribbons are held ([`Renderer::ribbon_draw_reserve`], #437). They come out of the 200
    /// (decision 0004), so selection leaves room for them; the bloom part
    /// follows the quality the governor draws at (#114).
    #[must_use]
    pub fn reserved_draw_calls(&self) -> u32 {
        self.text_draw_calls()
            + self.post_draw_calls()
            + super::PICK_MAX_DRAWS
            + self.ribbon_draw_reserve()
    }

    /// Draws kept back for the ribbon pass (#437):
    /// [`RIBBON_MAX_DRAWS`](crate::RIBBON_MAX_DRAWS) while ribbons are
    /// held, else none, so a map without ribbons selects as before.
    #[must_use]
    pub fn ribbon_draw_reserve(&self) -> u32 {
        if self.ribbon_count() > 0 {
            super::RIBBON_MAX_DRAWS
        } else {
            0
        }
    }

    /// Glyph quads the current text set draws.
    #[must_use]
    pub fn text_glyphs(&self) -> usize {
        self.placed_text.glyphs()
    }

    /// Scales every text item's size and offset (SDD 17.4 text scale),
    /// clamped to 0.8 to 2.0. Default 1.0.
    pub fn set_text_scale(&mut self, scale: f32) {
        self.text_scale = if scale.is_finite() {
            scale.clamp(crate::text::TEXT_SCALE_MIN, crate::text::TEXT_SCALE_MAX)
        } else {
            1.0
        };
    }

    #[must_use]
    pub fn text_scale(&self) -> f32 {
        self.text_scale
    }

    /// Draws one frame: the ground, then each batch as one instanced draw,
    /// in order, then the ribbons (#437), then (with HDR) the bloom passes at Night and the tone map
    /// to the output, then the text
    /// set by [`Renderer::draw_text`]. Put plate batches first so blocks and
    /// buildings draw over them.
    ///
    /// Batches with an unknown buffer, an empty range, or a range past the
    /// end of their buffer are skipped and not counted.
    pub fn render(&mut self, camera: &MapCamera, batches: &[BuildingBatch]) -> FrameStats {
        let acquire_clock = Stopwatch::start();
        let acquired = match self.acquire() {
            Ok(a) => a,
            Err(skip) => {
                // A timed-out or occluded acquire can be the long wait (#50).
                let mut stats = FrameStats::skipped(skip);
                stats.acquire_ms = acquire_clock.ms();
                return stats;
            }
        };
        let acquire_ms = acquire_clock.ms();
        let mut stats = self.draw_into(&acquired.view, camera, batches);
        stats.acquire_ms = acquire_ms;

        let present_clock = Stopwatch::start();
        self.finish(acquired);
        stats.present_ms = present_clock.ms();
        stats
    }

    /// Encodes and submits one frame into `view`. Neither acquires nor
    /// presents.
    fn draw_into(
        &mut self,
        view: &wgpu::TextureView,
        camera: &MapCamera,
        batches: &[BuildingBatch],
    ) -> FrameStats {
        let clock = Stopwatch::start();
        let (view_proj, eye) = camera.view_proj_relative();
        // With HDR the scene writes linear values and the tone map encodes.
        let scene_encodes_srgb = self.encode_srgb && self.post.is_none();
        let bloom = self.bloom_drawn();
        self.scene.write_globals(
            &self.queue,
            view_proj,
            camera.distance,
            Animated {
                lens_blend: self.lens_blend,
                floors_factor: self.floors_factor,
                flat: self.flat,
                lift_scale: super::passes::scene::lift_scale(camera),
            },
            scene_encodes_srgb,
            bloom,
            &self.theme,
            self.highlight,
        );
        if let Some(post) = &self.post {
            post.prepare(
                &self.queue,
                ToneMap::for_style(self.theme.style),
                self.encode_srgb,
                if bloom { self.bloom.intensity() } else { 0.0 },
            );
        }

        let drawn: Vec<Drawn<'_>> = batches
            .iter()
            .filter_map(|b| {
                let entry = lookup(&self.buffers, b.buffer)?;
                (b.instances.start < b.instances.end && b.instances.end <= entry.len)
                    .then_some((b, entry))
            })
            .collect();
        self.scene
            .write_draws(&self.device, &self.queue, camera, eye, &drawn);
        if let Some(text) = self.text.as_mut() {
            text.prepare(
                &self.device,
                &self.queue,
                &self.placed_text,
                view_proj,
                eye,
                [self.size.width, self.size.height],
                self.text_scale,
                self.encode_srgb,
            );
        }

        if let Some(ribbons) = self.ribbons.as_mut() {
            ribbons.prepare(
                &self.queue,
                &super::passes::ribbons::RibbonFrame {
                    camera,
                    view_proj,
                    eye,
                    size: [self.size.width, self.size.height],
                    flat: self.flat,
                    lift_scale: super::passes::scene::lift_scale(camera),
                    clock_ms: self.clock_ms,
                    pulses: self.ribbon_pulses,
                    moving: self.ribbon_motion,
                    detail: self.governor.ribbon_detail(),
                    encode_srgb: scene_encodes_srgb,
                    write_emission: bloom,
                    theme: &self.theme,
                },
            );
        }

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        let ground = self.theme.ground;
        let [gr, gg, gb] = if scene_encodes_srgb {
            ground.map(|c| f64::from(c) / 255.0)
        } else {
            crate::theme::linear(ground)
        };
        let mut stats = FrameStats::default();
        let (scene_view, resolve_target) = self.scene_targets.colour(view);
        // The output pass: the tone map with HDR (it covers every pixel), then
        // text, single-sampled and never tone mapped. Without HDR the scene
        // is already in the output; a pass is only opened for text.
        let text = self.text.as_ref().filter(|_| self.text_draw_calls() > 0);
        let output_pass = self.post.is_some() || text.is_some();
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("map"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: scene_view,
                    depth_slice: None,
                    resolve_target,
                    ops: wgpu::Operations {
                        // With bloom, alpha is emission: the ground emits
                        // nothing.
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: gr,
                            g: gg,
                            b: gb,
                            a: if bloom { 0.0 } else { 1.0 },
                        }),
                        // The samples are only needed until the resolve.
                        store: if resolve_target.is_some() {
                            wgpu::StoreOp::Discard
                        } else {
                            wgpu::StoreOp::Store
                        },
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.scene_targets.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: self
                    .gpu_timer
                    .as_ref()
                    .map(|t| t.pass_writes(true, !output_pass)),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.scene.draw(&mut pass, &drawn, &mut stats);
            if let Some(ribbons) = &self.ribbons {
                ribbons.draw(&mut pass, &mut stats);
            }
        }
        if bloom {
            self.bloom.encode(&mut encoder, &mut stats);
        }
        if output_pass {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(if self.post.is_some() {
                    "tone map and text"
                } else {
                    "text"
                }),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: if self.post.is_some() {
                            wgpu::LoadOp::Clear(wgpu::Color::BLACK)
                        } else {
                            wgpu::LoadOp::Load
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: self.gpu_timer.as_ref().map(|t| t.pass_writes(false, true)),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if let Some(post) = &self.post {
                post.draw(&mut pass, &mut stats);
            }
            if let Some(text) = text {
                text.draw(&mut pass, &mut stats);
            }
        }
        (stats.picks, stats.pick_draw_calls) = self.take_pick_draws();
        stats.draw_calls += stats.pick_draw_calls;
        let frame = self.frames_drawn;
        self.frames_drawn += 1;
        // The non-blocking slot this frame's timestamps go to, if any.
        let ring_slot = self
            .gpu_timer
            .as_mut()
            .and_then(|t| t.encode_copy(&mut encoder));
        self.queue.submit([encoder.finish()]);
        if let (Some(i), Some(t)) = (ring_slot, self.gpu_timer.as_ref()) {
            t.map_slot(i, frame);
        }
        stats.cpu_encode_ms = clock.ms();
        stats
    }

    /// Draws one frame like [`Renderer::render`] into a texture a
    /// [`SurfaceLink`](super::SurfaceLink) acquired, and hands it back for
    /// that link to present. Reconfiguring or recreating the surface, when
    /// the acquire result asks for it, happens here on the owning thread.
    /// `None` when nothing is to be presented (the frame was skipped; see
    /// [`FrameStats::skipped`]).
    pub fn render_acquired(
        &mut self,
        acquired: AcquiredSurface,
        camera: &MapCamera,
        batches: &[BuildingBatch],
    ) -> (FrameStats, Option<PresentFrame>) {
        if let Err(skip) = self.check_size() {
            return (FrameStats::skipped(skip), None);
        }
        let acquired = match self.accept(acquired.0) {
            Ok(a) => a,
            Err(skip) => return (FrameStats::skipped(skip), None),
        };
        let stats = self.draw_into(&acquired.view, camera, batches);
        let frame = acquired.surface_texture.map(|texture| PresentFrame {
            texture,
            reconfigure_after: acquired.reconfigure_after_present,
        });
        (stats, frame)
    }

    /// Fills the whole target with one sRGB colour and presents it: no
    /// ground, no buildings. The desktop shell's compositing self-test uses
    /// it to show a colour it can recognise in a capture of the window.
    pub fn render_solid(&mut self, srgb: [u8; 3]) -> FrameStats {
        let acquire_clock = Stopwatch::start();
        let acquired = match self.acquire() {
            Ok(a) => a,
            Err(skip) => {
                // A timed-out or occluded acquire can be the long wait (#50).
                let mut stats = FrameStats::skipped(skip);
                stats.acquire_ms = acquire_clock.ms();
                return stats;
            }
        };
        let acquire_ms = acquire_clock.ms();
        let clock = Stopwatch::start();
        let [r, g, b] = if self.encode_srgb {
            srgb.map(|c| f64::from(c) / 255.0)
        } else {
            crate::theme::linear(srgb)
        };
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("solid"),
            });
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("solid"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &acquired.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a: 1.0 }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        }));
        self.queue.submit([encoder.finish()]);
        let mut stats = FrameStats {
            cpu_encode_ms: clock.ms(),
            acquire_ms,
            ..FrameStats::default()
        };
        let present_clock = Stopwatch::start();
        self.finish(acquired);
        stats.present_ms = present_clock.ms();
        stats
    }
}
