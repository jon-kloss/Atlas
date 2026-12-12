//! GPU timing of the map pass with timestamp queries: a blocking read on
//! native targets ([`Renderer::finish_frame`]) and a ring of non-blocking
//! read-back slots on WebAssembly ([`Renderer::take_gpu_times`]).

use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
use super::RenderError;
use super::Renderer;

/// Timestamp queries around the map pass.
pub(super) struct GpuTimer {
    pub(super) query_set: wgpu::QuerySet,
    /// Resolved timestamps, copied to `readback` after each timed pass.
    resolve: wgpu::Buffer,
    readback: wgpu::Buffer,
    /// Nanoseconds per timestamp tick.
    period_ns: f64,
    /// A timed pass was submitted since the last [`Renderer::finish_frame`].
    pending: bool,
    /// Non-blocking read-back slots, used on WebAssembly where waiting for
    /// the GPU is not possible (see [`Renderer::take_gpu_times`]). Empty on
    /// native targets, which use `readback` and [`Renderer::finish_frame`].
    ring: Vec<ReadSlot>,
}

/// State of one non-blocking timestamp read-back buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotState {
    Free,
    /// Copied into and waiting for `map_async`, for this frame number.
    Pending(u64),
    /// Mapped and readable.
    Mapped(u64),
    /// Mapping failed; the slot is retired.
    Failed,
}

struct ReadSlot {
    buffer: wgpu::Buffer,
    state: Arc<std::sync::Mutex<SlotState>>,
}

/// Read-back slots for non-blocking GPU timing: frames whose timestamps are
/// still in flight when every slot is busy are not timed.
const GPU_TIME_SLOTS: usize = 8;

/// Bytes of two resolved timestamps.
const TIMESTAMP_BYTES: u64 = 2 * size_of::<u64>() as u64;

impl GpuTimer {
    pub(super) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self {
            query_set: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("map pass timestamps"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            resolve: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("timestamp resolve"),
                size: TIMESTAMP_BYTES,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            readback: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("timestamp read-back"),
                size: TIMESTAMP_BYTES,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
            period_ns: f64::from(queue.get_timestamp_period()),
            pending: false,
            ring: if cfg!(target_arch = "wasm32") {
                (0..GPU_TIME_SLOTS)
                    .map(|_| ReadSlot {
                        buffer: device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("timestamp read-back slot"),
                            size: TIMESTAMP_BYTES,
                            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                            mapped_at_creation: false,
                        }),
                        state: Arc::new(std::sync::Mutex::new(SlotState::Free)),
                    })
                    .collect()
            } else {
                Vec::new()
            },
        }
    }

    /// The timestamp writes for a pass of the frame: `begin` on the first
    /// pass (the map), `end` on the last (the tone map and text, #113, or
    /// the map when it is the only one), so the time spans the whole frame.
    pub(super) fn pass_writes(
        &self,
        begin: bool,
        end: bool,
    ) -> wgpu::RenderPassTimestampWrites<'_> {
        wgpu::RenderPassTimestampWrites {
            query_set: &self.query_set,
            beginning_of_pass_write_index: begin.then_some(0),
            end_of_pass_write_index: end.then_some(1),
        }
    }

    /// Resolves the pass timestamps and copies them to a read-back buffer.
    /// Returns the non-blocking slot they go to, if any; call
    /// [`GpuTimer::map_slot`] with it after submitting.
    pub(super) fn encode_copy(&mut self, encoder: &mut wgpu::CommandEncoder) -> Option<usize> {
        encoder.resolve_query_set(&self.query_set, 0..2, &self.resolve, 0);
        if self.ring.is_empty() {
            encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.readback, 0, TIMESTAMP_BYTES);
            self.pending = true;
            None
        } else if let Some(i) = self
            .ring
            .iter()
            .position(|s| *s.state.lock().unwrap_or_else(|e| e.into_inner()) == SlotState::Free)
        {
            encoder.copy_buffer_to_buffer(
                &self.resolve,
                0,
                &self.ring[i].buffer,
                0,
                TIMESTAMP_BYTES,
            );
            Some(i)
        } else {
            None
        }
    }

    /// Starts mapping ring slot `i`, which holds frame `frame`'s timestamps.
    pub(super) fn map_slot(&self, i: usize, frame: u64) {
        let slot = &self.ring[i];
        *slot.state.lock().unwrap_or_else(|e| e.into_inner()) = SlotState::Pending(frame);
        let state = slot.state.clone();
        slot.buffer
            .map_async(wgpu::MapMode::Read, .., move |result| {
                *state.lock().unwrap_or_else(|e| e.into_inner()) = match result {
                    Ok(()) => SlotState::Mapped(frame),
                    Err(_) => SlotState::Failed,
                };
            });
    }
}

impl Renderer {
    /// Whether the map pass is timed on the GPU: timing was asked for in
    /// [`RendererOptions::gpu_timing`](super::RendererOptions::gpu_timing)
    /// and the adapter offers timestamp queries.
    #[must_use]
    pub fn gpu_timing_supported(&self) -> bool {
        self.gpu_timer.is_some()
    }

    /// Waits until the GPU has finished all submitted work. When GPU timing
    /// is on and a frame was drawn since the last call, returns that frame's
    /// map pass GPU time in milliseconds.
    ///
    /// For benchmarks: call it after [`Renderer::render`] to include GPU time
    /// in a measured frame. Not for interactive use, where it would stall the
    /// pipeline. Native only: a browser cannot wait for the GPU; use
    /// [`Renderer::take_gpu_times`] there.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn finish_frame(&mut self) -> Result<Option<f64>, RenderError> {
        let poll = |device: &wgpu::Device| {
            device
                .poll(wgpu::PollType::wait_indefinitely())
                .map(|_| ())
                .map_err(|e| RenderError::Poll(e.to_string()))
        };
        poll(&self.device)?;
        let Some(timer) = self.gpu_timer.as_mut().filter(|t| t.pending) else {
            return Ok(None);
        };
        timer.pending = false;
        let (tx, rx) = std::sync::mpsc::channel();
        timer
            .readback
            .map_async(wgpu::MapMode::Read, .., move |result| {
                let _ = tx.send(result);
            });
        let read = (|| {
            poll(&self.device)?;
            rx.recv()
                .map_err(|e| RenderError::ReadBack(e.to_string()))?
                .map_err(|e| RenderError::ReadBack(e.to_string()))?;
            let mapped = timer
                .readback
                .get_mapped_range(..)
                .map_err(|e| RenderError::ReadBack(e.to_string()))?;
            let stamp = |i: usize| {
                let mut b = [0u8; 8];
                b.copy_from_slice(&mapped[i * 8..i * 8 + 8]);
                u64::from_le_bytes(b)
            };
            Ok(stamp(1).saturating_sub(stamp(0)))
        })();
        match read {
            Ok(ticks) => {
                timer.readback.unmap();
                Ok(Some(gpu_ms(ticks, timer.period_ns)))
            }
            Err(e) => {
                // The read-back buffer may still be mapped or pending a map;
                // stop timing so no later frame copies into it.
                self.gpu_timer = None;
                Err(e)
            }
        }
    }

    /// WebAssembly GPU timing: the map pass GPU times read back since the
    /// last call, as `(frame number, milliseconds)`, without waiting. A frame
    /// drawn while every read-back slot was busy is not timed. Always empty
    /// on native targets (use [`Renderer::finish_frame`]) and when GPU timing
    /// is off.
    pub fn take_gpu_times(&mut self) -> Vec<(u64, f64)> {
        let mut out = Vec::new();
        let Some(timer) = self.gpu_timer.as_mut() else {
            return out;
        };
        if timer.ring.is_empty() {
            return out;
        }
        // Lets callbacks run on native; a no-op in the browser, where the
        // event loop delivers them.
        let _ = self.device.poll(wgpu::PollType::Poll);
        for slot in &timer.ring {
            let state = *slot.state.lock().unwrap_or_else(|e| e.into_inner());
            if let SlotState::Mapped(frame) = state {
                let ticks = slot.buffer.get_mapped_range(..).ok().map(|mapped| {
                    let stamp = |i: usize| {
                        let mut b = [0u8; 8];
                        b.copy_from_slice(&mapped[i * 8..i * 8 + 8]);
                        u64::from_le_bytes(b)
                    };
                    stamp(1).saturating_sub(stamp(0))
                });
                slot.buffer.unmap();
                *slot.state.lock().unwrap_or_else(|e| e.into_inner()) = SlotState::Free;
                if let Some(ticks) = ticks {
                    out.push((frame, gpu_ms(ticks, timer.period_ns)));
                }
            }
        }
        out.sort_by_key(|(frame, _)| *frame);
        out
    }
}

/// Timestamp ticks to milliseconds.
fn gpu_ms(ticks: u64, period_ns: f64) -> f64 {
    ticks as f64 * period_ns / 1e6
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_ticks_to_ms() {
        assert_eq!(gpu_ms(0, 1.0), 0.0);
        assert_eq!(gpu_ms(2_500_000, 1.0), 2.5);
        assert!((gpu_ms(1_000, 41.666) - 0.041_666).abs() < 1e-12);
    }
}
