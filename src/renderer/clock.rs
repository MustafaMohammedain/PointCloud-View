//! Measures how long the graphics card draws points.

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
        let buffer = |usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some("clock"), size: 16, usage, mapped_at_creation: false });
        let slot = || Slot {
            buffer: buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ),
            state: Arc::new(AtomicU8::new(FREE)),
            work: Work::default(),
        };
        Some(Self {
            set: device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("clock"), ty: wgpu::QueryType::Timestamp, count: 2 }),
            resolved: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            slots: (0..4).map(|_| slot()).collect(),
            period: queue.get_timestamp_period() as f64,
            open: None,
        })
    }

    /// To be called before a pass begins. Nothing is measured if all results are still on their way.
    pub fn start(&mut self) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        self.open = self.slots.iter().position(|s| s.state.load(Ordering::Acquire) == FREE);
        self.open.map(|_| wgpu::RenderPassTimestampWrites {
            query_set: &self.set,
            beginning_of_pass_write_index: Some(0),
            end_of_pass_write_index: Some(1),
        })
    }

    /// To be called after the pass.
    pub fn stop(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(i) = self.open {
            encoder.resolve_query_set(&self.set, 0..2, &self.resolved, 0);
            encoder.copy_buffer_to_buffer(&self.resolved, 0, &self.slots[i].buffer, 0, 16);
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

    /// Results that have arrived: the work and the milliseconds it took.
    pub fn collect(&mut self) -> Vec<(Work, f64)> {
        let mut out = Vec::new();
        for s in &mut self.slots {
            match s.state.load(Ordering::Acquire) {
                READY => {
                    let times: [u64; 2] = {
                        let data = s.buffer.slice(..).get_mapped_range();
                        [0, 8].map(|at| u64::from_le_bytes(data[at..at + 8].try_into().unwrap_or_default()))
                    };
                    s.buffer.unmap();
                    s.state.store(FREE, Ordering::Release);
                    let ms = times[1].saturating_sub(times[0]) as f64 * self.period * 1e-6;
                    // clocks jump when the card changes its speed or wakes up
                    if ms > 0.0 && ms < 10_000.0 {
                        out.push((s.work, ms));
                    }
                }
                FAILED => s.state.store(FREE, Ordering::Release),
                _ => {}
            }
        }
        out
    }
}
