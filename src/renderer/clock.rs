//! Measures how long the graphics card draws points, and how long it takes to finish a picture of them.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

use eframe::egui_wgpu::wgpu;

use super::Work;

const FREE: u8 = 0;
const WAITING: u8 = 1;
const READY: u8 = 2;
const FAILED: u8 = 3;

struct Slot {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    work: Work,
    finished: bool,
}

/// What the card has done in one go.
#[derive(Copy, Clone, Debug)]
pub struct Timed {
    pub work: Work,
    /// Milliseconds for the points.
    pub points: f64,
    /// Milliseconds for what comes after them, if the picture was finished: closing gaps and light.
    pub after: Option<f64>,
}

pub struct Clock {
    set: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    slots: Vec<Slot>,
    /// Nanoseconds per step.
    period: f64,
    /// The slot of the pass that is being recorded.
    open: Option<usize>,
}

impl Clock {
    /// `None` if the card has no clock.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let buffer = |usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some("clock"), size: 32, usage, mapped_at_creation: false });
        let slot = || Slot {
            buffer: buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ),
            state: Arc::new(AtomicU8::new(FREE)),
            work: Work::default(),
            finished: false,
        };
        Some(Self {
            set: device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("clock"), ty: wgpu::QueryType::Timestamp, count: 4 }),
            resolved: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            slots: (0..4).map(|_| slot()).collect(),
            period: queue.get_timestamp_period() as f64,
            open: None,
        })
    }

    /// To be called before the points are drawn. Nothing is measured if all results are still on their way.
    pub fn start(&mut self) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        self.open = self.slots.iter().position(|s| s.state.load(Ordering::Acquire) == FREE);
        self.open.map(|_| wgpu::RenderPassTimestampWrites {
            query_set: &self.set,
            beginning_of_pass_write_index: Some(0),
            end_of_pass_write_index: Some(1),
        })
    }

    /// For the first and the last pass that finish the picture.
    pub fn finishing(&self, last: bool) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        self.open.map(|_| wgpu::RenderPassTimestampWrites {
            query_set: &self.set,
            beginning_of_pass_write_index: (!last).then_some(2),
            end_of_pass_write_index: last.then_some(3),
        })
    }

    /// To be called after all passes. `finished` tells whether those of `finishing` were among them.
    pub fn stop(&mut self, encoder: &mut wgpu::CommandEncoder, finished: bool) {
        if let Some(i) = self.open {
            // times that were not taken must not be asked for
            let count = if finished { 4 } else { 2 };
            encoder.resolve_query_set(&self.set, 0..count, &self.resolved, 0);
            encoder.copy_buffer_to_buffer(&self.resolved, 0, &self.slots[i].buffer, 0, count as u64 * 8);
            self.slots[i].finished = finished;
        }
    }

    /// To be called after the commands have been handed over.
    pub fn sent(&mut self, work: Work) {
        let Some(i) = self.open.take() else { return };
        let slot = &mut self.slots[i];
        slot.work = work;
        slot.state.store(WAITING, Ordering::Release);
        let state = slot.state.clone();
        slot.buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| state.store(if r.is_ok() { READY } else { FAILED }, Ordering::Release));
    }

    /// Results that have arrived.
    pub fn collect(&mut self) -> Vec<Timed> {
        let mut out = Vec::new();
        for s in &mut self.slots {
            match s.state.load(Ordering::Acquire) {
                READY => {
                    let times: [u64; 4] = {
                        let data = s.buffer.slice(..).get_mapped_range();
                        [0, 8, 16, 24].map(|at| u64::from_le_bytes(data[at..at + 8].try_into().unwrap_or_default()))
                    };
                    s.buffer.unmap();
                    s.state.store(FREE, Ordering::Release);
                    // clocks jump when the card changes its speed or wakes up
                    let between = |a: u64, b: u64| Some(b.saturating_sub(a) as f64 * self.period * 1e-6).filter(|ms| *ms > 0.0 && *ms < 10_000.0);
                    if let Some(points) = between(times[0], times[1]) {
                        let after = between(times[2], times[3]).filter(|_| s.finished);
                        out.push(Timed { work: s.work, points, after });
                    }
                }
                FAILED => s.state.store(FREE, Ordering::Release),
                _ => {}
            }
        }
        out
    }
}
