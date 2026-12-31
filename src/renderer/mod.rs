//! Drawing on the graphics card.
//!
//! Three passes make a picture: the points with a depth for every pixel, then the gaps between them are closed, then comes
//! the light. A fourth one puts the picture into the window. As long as nothing changes, only the last one runs.
//!
//! A picture with more points than the card can draw smoothly is made in steps, while the last one stays visible.

use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use eframe::egui::PaintCallbackInfo;
use eframe::egui_wgpu::wgpu::util::DeviceExt;
use eframe::egui_wgpu::{wgpu, CallbackResources, CallbackTrait, ScreenDescriptor};

use crate::lod;
use crate::packed::{FrameNode, GapUniforms, LightUniforms, PackedPoint, SceneUniforms};
use clock::Clock;
pub use clock::Timed;

mod clock;

/// Entries of the colour table: 256 of the ramp, 256 classes, 4 kinds of returns, 16 layers.
pub const PALETTE_LEN: usize = 256 + 256 + 4 + 16;
/// Size of a point in the memory of the card.
pub const POINT_BYTES: usize = std::mem::size_of::<PackedPoint>();
/// Points in one buffer. Larger nodes are divided, because not every card takes buffers above 128 MB.
const PART_POINTS: usize = 4_000_000;
const COLOUR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Depths after the gaps are closed.
const CLOSED: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
/// Longest step of a picture that is made for a file, in milliseconds. Windows restarts a driver that is busy for 2 s.
const LONG_STEP: f64 = 250.0;

/// Points of a node on the graphics card.
pub struct GpuNode {
    parts: Vec<(wgpu::BindGroup, u32)>,
    points: u64,
}

/// Copies nodes to the graphics card, from any thread.
#[derive(Clone)]
pub struct Uploader {
    device: wgpu::Device,
    layout: wgpu::BindGroupLayout,
}

impl Uploader {
    pub fn upload(&self, points: &[PackedPoint]) -> GpuNode {
        let parts = points
            .chunks(PART_POINTS)
            .map(|part| {
                let buffer = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("points"),
                    contents: bytemuck::cast_slice(part),
                    usage: wgpu::BufferUsages::STORAGE,
                });
                let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("points"),
                    layout: &self.layout,
                    entries: &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }],
                });
                (group, part.len() as u32)
            })
            .collect();
        GpuNode { parts, points: points.len() as u64 }
    }
}

/// How the points of a node are drawn, see `points.wgsl`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Style {
    Dots = 0,
    Flat = 1,
    Bent = 2,
}

/// Points drawn as dots and as discs.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Work {
    pub dots: u64,
    pub discs: u64,
}

impl Work {
    fn add(&mut self, style: Style, points: u64) {
        match style {
            Style::Dots => self.dots += points,
            _ => self.discs += points,
        }
    }
}

/// How fast the card is, and how long one step of a still picture may take.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Pace {
    /// Milliseconds per million points.
    pub dots: f64,
    pub discs: f64,
    pub step: f64,
}

impl Pace {
    pub fn time(&self, w: Work) -> f64 {
        (w.dots as f64 * self.dots + w.discs as f64 * self.discs) * 1e-6
    }
}

/// Everything one picture is made of.
#[derive(Clone)]
pub struct Scene {
    pub uniforms: SceneUniforms,
    pub gaps: GapUniforms,
    pub light: LightUniforms,
    pub palette: Arc<[u32]>,
    /// One entry per drawn node, parents before children.
    pub table: Vec<FrameNode>,
    /// Cells with points that hang in the air, see `air::table`.
    pub air: Arc<[u32]>,
    /// The nodes in the same order. `None` for a node that has no points of its own.
    pub nodes: Vec<Option<Arc<GpuNode>>>,
    /// The order to draw them in, from near to far, so that hidden points cost little.
    pub order: Vec<(u32, Style)>,
    pub size: [u32; 2],
    pub pace: Pace,
    /// Nothing moves, so the picture may be made in several steps.
    pub still: bool,
}

impl Scene {
    /// True if the points of both pictures look the same.
    fn same_points(&self, o: &Scene) -> bool {
        let same = |a: &Option<Arc<GpuNode>>, b: &Option<Arc<GpuNode>>| match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        self.same_view(o)
            && self.table == o.table
            && (Arc::ptr_eq(&self.air, &o.air) || self.air == o.air)
            && self.order == o.order
            && self.nodes.len() == o.nodes.len()
            && self.nodes.iter().zip(&o.nodes).all(|(a, b)| same(a, b))
    }

    /// True if the same place is seen in the same way, perhaps with more or fewer points.
    fn same_view(&self, o: &Scene) -> bool {
        self.size == o.size && self.uniforms == o.uniforms && (Arc::ptr_eq(&self.palette, &o.palette) || self.palette == o.palette)
    }

    /// Only every 2^step-th point of a node is drawn.
    fn step(&self, slot: u32) -> u32 {
        self.table[slot as usize].flags >> 20 & 15
    }

    fn points(&self, slot: u32) -> u64 {
        self.nodes[slot as usize].as_ref().map_or(0, |n| n.points >> self.step(slot))
    }

    pub fn work(&self) -> Work {
        let mut w = Work::default();
        for &(slot, style) in &self.order {
            w.add(style, self.points(slot));
        }
        w
    }
}

/// What the renderer tells the rest of the program.
#[derive(Default)]
pub struct Report {
    /// How long the card needed for how many points.
    pub times: Vec<Timed>,
    /// A picture is not finished yet: the window has to be drawn once more.
    pub unfinished: bool,
    /// Pictures of the points made so far.
    pub pictures: u64,
}

/// One picture on its way from points to light.
struct Surface {
    colour: wgpu::TextureView,
    depth: wgpu::TextureView,
    gaps_group: wgpu::BindGroup,
    /// The finished picture, and the way to read it.
    lit: wgpu::Texture,
    lit_view: wgpu::TextureView,
    copy_group: wgpu::BindGroup,
}

/// The step between, which every picture of this size can use.
struct Closed {
    size: [u32; 2],
    colour: wgpu::TextureView,
    depth: wgpu::TextureView,
    group: wgpu::BindGroup,
}

/// A still picture that is being made.
struct Job {
    scene: Scene,
    /// Next entry of its order.
    next: usize,
}

pub struct Renderer {
    uploader: Uploader,
    /// For dots, flat and bent discs.
    points: [wgpu::RenderPipeline; 3],
    scene_layout: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
    palette: wgpu::Buffer,
    air: wgpu::Buffer,
    table: wgpu::Buffer,
    scene_group: wgpu::BindGroup,
    gaps_layout: wgpu::BindGroupLayout,
    gap_uniforms: wgpu::Buffer,
    gaps: wgpu::RenderPipeline,
    light_layout: wgpu::BindGroupLayout,
    light_uniforms: wgpu::Buffer,
    light: wgpu::RenderPipeline,
    copy_layout: wgpu::BindGroupLayout,
    copy: wgpu::RenderPipeline,
    clock: Option<Clock>,
    closed: Option<Closed>,
    /// The picture in the window, and the one behind it.
    front: Option<Surface>,
    back: Option<Surface>,
    /// What the front shows.
    shown: Option<Scene>,
    job: Option<Job>,
    pub report: Arc<Mutex<Report>>,
    /// Asks for the window to be drawn once more, for the next step of a picture.
    wake: Box<dyn Fn() + Send + Sync>,
}

fn buffer_entry(binding: u32, stages: wgpu::ShaderStages, ty: wgpu::BufferBindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: stages,
        ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}

fn texture_entry(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
        count: None,
    }
}

const READ: wgpu::BufferBindingType = wgpu::BufferBindingType::Storage { read_only: true };
const PLAIN: wgpu::TextureSampleType = wgpu::TextureSampleType::Float { filterable: false };

fn storage(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// A pass over the whole picture.
fn cover(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    into: &[&wgpu::TextureView],
    pipeline: &wgpu::RenderPipeline,
    group: &wgpu::BindGroup,
    clock: Option<wgpu::RenderPassTimestampWrites<'_>>,
) {
    let targets: Vec<_> = into
        .iter()
        .map(|view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })
        })
        .collect();
    let mut pass =
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor { label: Some(label), color_attachments: &targets, timestamp_writes: clock, ..Default::default() });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, group, &[]);
    pass.draw(0..3, 0..1);
}

impl Renderer {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, window: wgpu::TextureFormat, wake: Box<dyn Fn() + Send + Sync>) -> Self {
        let points_module = device.create_shader_module(wgpu::include_wgsl!("points.wgsl"));
        let gaps_module = device.create_shader_module(wgpu::include_wgsl!("gaps.wgsl"));
        let light_module = device.create_shader_module(wgpu::include_wgsl!("light.wgsl"));
        let (vertex, fragment) = (wgpu::ShaderStages::VERTEX, wgpu::ShaderStages::FRAGMENT);
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
        };
        let uniform = wgpu::BufferBindingType::Uniform;
        let tables = [1, 2, 3].map(|i| buffer_entry(i, vertex, READ));
        let scene_layout = layout("scene", &[&[buffer_entry(0, vertex | fragment, uniform)], tables.as_slice()].concat());
        let points_layout = layout("points", &[buffer_entry(0, vertex, READ)]);
        let gaps_layout = layout("gaps", &[texture_entry(0, PLAIN), texture_entry(1, wgpu::TextureSampleType::Depth), buffer_entry(2, fragment, uniform)]);
        let light_layout = layout("light", &[texture_entry(0, PLAIN), texture_entry(1, PLAIN), buffer_entry(2, fragment, uniform)]);
        let copy_layout = layout("copy", &[texture_entry(0, PLAIN)]);

        type Entries<'a> = (&'a wgpu::ShaderModule, &'a str, &'a str);
        let pipeline = |label, layouts: &[&wgpu::BindGroupLayout], (module, vs, fs): Entries, formats: &[wgpu::TextureFormat], dots: bool, depth| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: layouts,
                push_constant_ranges: &[],
            });
            let targets: Vec<_> =
                formats.iter().map(|f| Some(wgpu::ColorTargetState { format: *f, blend: None, write_mask: wgpu::ColorWrites::ALL })).collect();
            let topology = if dots { wgpu::PrimitiveTopology::PointList } else { wgpu::PrimitiveTopology::TriangleList };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState { module, entry_point: Some(vs), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState { module, entry_point: Some(fs), compilation_options: Default::default(), targets: &targets }),
                primitive: wgpu::PrimitiveState { topology, ..Default::default() },
                depth_stencil: depth,
                multisample: Default::default(),
                multiview: None,
                cache: None,
            })
        };
        // the depth is 1 near the eye and 0 far away
        let depth = wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: true,
            depth_compare: wgpu::CompareFunction::Greater,
            stencil: Default::default(),
            bias: Default::default(),
        };
        let points = [("vs_dots", "fs_dots"), ("vs_points", "fs_flat"), ("vs_points", "fs_bent")].map(|(vs, fs)| {
            pipeline("points", &[&scene_layout, &points_layout], (&points_module, vs, fs), &[COLOUR], vs == "vs_dots", Some(depth.clone()))
        });
        let gaps = pipeline("gaps", &[&gaps_layout], (&gaps_module, "vs_whole", "fs_gaps"), &[COLOUR, CLOSED], false, None);
        let light = pipeline("light", &[&light_layout], (&light_module, "vs_whole", "fs_light"), &[COLOUR], false, None);
        let copy = pipeline("copy", &[&copy_layout], (&light_module, "vs_whole", "fs_copy"), &[window], false, None);

        let uniform_buffer = |label, size: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let uniforms = uniform_buffer("scene", std::mem::size_of::<SceneUniforms>());
        let palette = storage(device, "palette", (PALETTE_LEN * 4) as u64);
        let table = storage(device, "nodes", 1024 * std::mem::size_of::<FrameNode>() as u64);
        let air = storage(device, "air", 1024);
        let scene_group = Self::scene_group(device, &scene_layout, &uniforms, &table, &palette, &air);
        Self {
            uploader: Uploader { device: device.clone(), layout: points_layout },
            points,
            scene_layout,
            uniforms,
            palette,
            air,
            table,
            scene_group,
            gaps_layout,
            gap_uniforms: uniform_buffer("gaps", std::mem::size_of::<GapUniforms>()),
            gaps,
            light_layout,
            light_uniforms: uniform_buffer("light", std::mem::size_of::<LightUniforms>()),
            light,
            copy_layout,
            copy,
            clock: Clock::new(device, queue),
            closed: None,
            front: None,
            back: None,
            shown: None,
            job: None,
            report: Arc::default(),
            wake,
        }
    }

    pub fn uploader(&self) -> Uploader {
        self.uploader.clone()
    }

    /// Lets go of the last picture's nodes, so that their memory can be freed.
    pub fn forget(&mut self) {
        self.shown = None;
        self.job = None;
    }

    fn scene_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniforms: &wgpu::Buffer,
        table: &wgpu::Buffer,
        palette: &wgpu::Buffer,
        air: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: table.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: palette.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: air.as_entire_binding() },
            ],
        })
    }

    fn texture(device: &wgpu::Device, label: &str, size: [u32; 2], format: wgpu::TextureFormat) -> wgpu::Texture {
        let copied = if label == "lit" { wgpu::TextureUsages::COPY_SRC } else { wgpu::TextureUsages::empty() };
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | copied,
            view_formats: &[],
        })
    }

    /// For a picture and a buffer with values: the textures it reads.
    fn read_group(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, textures: &[&wgpu::TextureView], values: Option<&wgpu::Buffer>) -> wgpu::BindGroup {
        let mut entries: Vec<_> = textures.iter().zip(0..).map(|(t, binding)| wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(t) }).collect();
        if let Some(v) = values {
            entries.push(wgpu::BindGroupEntry { binding: textures.len() as u32, resource: v.as_entire_binding() });
        }
        device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("read"), layout, entries: &entries })
    }

    fn new_surface(&self, device: &wgpu::Device, size: [u32; 2]) -> Surface {
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let colour = view(&Self::texture(device, "point colours", size, COLOUR));
        let depth = view(&Self::texture(device, "point depths", size, DEPTH));
        let lit = Self::texture(device, "lit", size, COLOUR);
        let lit_view = view(&lit);
        let gaps_group = Self::read_group(device, &self.gaps_layout, &[&colour, &depth], Some(&self.gap_uniforms));
        let copy_group = Self::read_group(device, &self.copy_layout, &[&lit_view], None);
        Surface { colour, depth, gaps_group, lit, lit_view, copy_group }
    }

    fn new_closed(&self, device: &wgpu::Device, size: [u32; 2]) -> Closed {
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let colour = view(&Self::texture(device, "closed colours", size, COLOUR));
        let depth = view(&Self::texture(device, "closed depths", size, CLOSED));
        let group = Self::read_group(device, &self.light_layout, &[&colour, &depth], Some(&self.light_uniforms));
        Closed { size, colour, depth, group }
    }

    fn write_scene(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, scene: &Scene) {
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&scene.uniforms));
        queue.write_buffer(&self.palette, 0, bytemuck::cast_slice(&scene.palette));
        let (nodes, air): (&[u8], &[u8]) = (bytemuck::cast_slice(&scene.table), bytemuck::cast_slice(&scene.air));
        let mut grown = false;
        for (buffer, bytes, label) in [(&mut self.table, nodes, "nodes"), (&mut self.air, air, "air")] {
            if bytes.len() as u64 > buffer.size() {
                *buffer = storage(device, label, (bytes.len() as u64).next_power_of_two());
                grown = true;
            }
            queue.write_buffer(buffer, 0, bytes);
        }
        if grown {
            self.scene_group = Self::scene_group(device, &self.scene_layout, &self.uniforms, &self.table, &self.palette, &self.air);
        }
    }

    /// Draws nodes from `from` on until the time is up. Returns the next one, and what was drawn.
    fn draw_points(&mut self, encoder: &mut wgpu::CommandEncoder, into: &Surface, scene: &Scene, from: usize, time: f64) -> (usize, Work) {
        let mut work = Work::default();
        let mut next = from;
        while let Some(&(slot, style)) = scene.order.get(next) {
            work.add(style, scene.points(slot));
            next += 1;
            if scene.pace.time(work) >= time {
                break;
            }
        }
        let first = from == 0;
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("points"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &into.colour,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: if first { wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT) } else { wgpu::LoadOp::Load },
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &into.depth,
                depth_ops: Some(wgpu::Operations { load: if first { wgpu::LoadOp::Clear(0.0) } else { wgpu::LoadOp::Load }, store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            timestamp_writes: self.clock.as_mut().and_then(Clock::start),
            occlusion_query_set: None,
        });
        pass.set_bind_group(0, &self.scene_group, &[]);
        let mut now = None;
        for &(slot, style) in &scene.order[from..next] {
            if now != Some(style) {
                pass.set_pipeline(&self.points[style as usize]);
                now = Some(style);
            }
            let vertices = if style == Style::Dots { 1 } else { 3 };
            for (group, count) in scene.nodes[slot as usize].iter().flat_map(|n| &n.parts) {
                pass.set_bind_group(1, group, &[]);
                pass.draw(0..lod::part_of(*count as usize, scene.step(slot)) as u32 * vertices, slot..slot + 1);
            }
        }
        drop(pass);
        (next, work)
    }

    /// Closes the gaps and turns on the light.
    #[allow(clippy::too_many_arguments)]
    fn finish(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        surface: &Surface,
        closed: &Closed,
        scene: &Scene,
        into: &wgpu::TextureView,
        clock: Option<&Clock>,
    ) {
        queue.write_buffer(&self.gap_uniforms, 0, bytemuck::bytes_of(&scene.gaps));
        queue.write_buffer(&self.light_uniforms, 0, bytemuck::bytes_of(&scene.light));
        cover(encoder, "gaps", &[&closed.colour, &closed.depth], &self.gaps, &surface.gaps_group, clock.and_then(|c| c.finishing(false)));
        cover(encoder, "light", &[into], &self.light, &closed.group, clock.and_then(|c| c.finishing(true)));
    }

    /// Makes the picture of the points, unless the last one is still right.
    fn update(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, scene: Scene) {
        let times = self.clock.as_mut().map(Clock::collect).unwrap_or_default();
        let closed = match self.closed.take() {
            Some(c) if c.size == scene.size => c,
            _ => {
                (self.front, self.back) = (None, None);
                self.forget();
                self.new_closed(device, scene.size)
            }
        };
        let front = self.front.take().unwrap_or_else(|| self.new_surface(device, scene.size));
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut work = None;
        let mut unfinished = false;
        let mut pictures = 0;
        let mut shown = self.shown.take();

        let same = shown.as_ref().is_some_and(|s| s.same_points(&scene));
        if let Some(s) = shown.as_mut().filter(|_| same) {
            s.still = scene.still;
        }
        if let Some(s) = shown.as_mut().filter(|s| (s.gaps, s.light) != (scene.gaps, scene.light) && (same || scene.still)) {
            // only the light has changed
            (s.gaps, s.light) = (scene.gaps, scene.light);
            self.finish(queue, &mut encoder, &front, &closed, s, &front.lit_view, None);
        }
        let (mut front, mut back) = (front, self.back.take());
        if same {
            self.job = None;
        } else if scene.still && shown.is_some() && scene.pace.time(scene.work()) > scene.pace.step * 1.4 {
            // in steps, behind the picture that is shown
            let mut job = match self.job.take() {
                Some(j) if j.scene.same_view(&scene) => j,
                _ => {
                    self.write_scene(device, queue, &scene);
                    Job { scene, next: 0 }
                }
            };
            let behind = back.take().unwrap_or_else(|| self.new_surface(device, closed.size));
            let (next, drawn) = self.draw_points(&mut encoder, &behind, &job.scene, job.next, job.scene.pace.step);
            work = Some(drawn);
            job.next = next;
            // finished or not, there may be more to draw than when it was started
            unfinished = true;
            if job.next >= job.scene.order.len() {
                if let Some(s) = &shown {
                    (job.scene.gaps, job.scene.light) = (s.gaps, s.light);
                }
                self.finish(queue, &mut encoder, &behind, &closed, &job.scene, &behind.lit_view, self.clock.as_ref());
                back = Some(std::mem::replace(&mut front, behind));
                shown = Some(job.scene);
                pictures = 1;
            } else {
                back = Some(behind);
                self.job = Some(job);
            }
        } else {
            self.job = None;
            self.write_scene(device, queue, &scene);
            work = Some(self.draw_points(&mut encoder, &front, &scene, 0, f64::INFINITY).1);
            self.finish(queue, &mut encoder, &front, &closed, &scene, &front.lit_view, self.clock.as_ref());
            shown = Some(scene);
            pictures = 1;
        }
        if let (Some(c), Some(_)) = (&mut self.clock, work) {
            c.stop(&mut encoder, pictures > 0);
        }
        // right away: the window's own commands are thrown away when it can't be drawn for a moment
        queue.submit([encoder.finish()]);
        if let (Some(c), Some(w)) = (&mut self.clock, work) {
            c.sent(w);
        }
        (self.front, self.back, self.closed, self.shown) = (Some(front), back, Some(closed), shown);
        let mut report = self.report.lock().unwrap_or_else(|e| e.into_inner());
        report.times.extend(times);
        report.unfinished = unfinished;
        report.pictures += pictures;
        drop(report);
        if unfinished {
            (self.wake)();
        }
    }

    /// Makes a picture of any size and copies it to `into`, which has to have the format Rgba8Unorm.
    pub fn draw_into(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, scene: &Scene, into: &wgpu::TextureView) {
        let (surface, closed) = (self.new_surface(device, scene.size), self.new_closed(device, scene.size));
        // the running picture uses the same buffers
        self.job = None;
        self.write_scene(device, queue, scene);
        let mut next = 0;
        loop {
            let mut encoder = device.create_command_encoder(&Default::default());
            let (n, work) = self.draw_points(&mut encoder, &surface, scene, next, LONG_STEP);
            next = n;
            let last = next >= scene.order.len();
            if last {
                self.finish(queue, &mut encoder, &surface, &closed, scene, into, self.clock.as_ref());
            }
            if let Some(c) = &mut self.clock {
                c.stop(&mut encoder, last);
            }
            queue.submit([encoder.finish()]);
            if let Some(c) = &mut self.clock {
                c.sent(work);
            }
            if last {
                break;
            }
        }
    }

    /// The picture in the window is the full one, not one of a movement.
    pub fn is_complete(&self) -> bool {
        self.job.is_none() && self.shown.as_ref().is_some_and(|s| s.still)
    }

    /// Copies the picture in the window into memory, for a small one of it. The answer comes when the card has time.
    pub fn copy_shown(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Copied> {
        let (front, size) = (self.front.as_ref()?, self.closed.as_ref()?.size);
        self.shown.as_ref()?;
        Some(Copied::new(device, queue, &front.lit, size))
    }
}

/// A picture on the graphics card that is read back into memory.
pub struct Picture {
    texture: wgpu::Texture,
    size: [u32; 2],
}

impl Picture {
    pub fn new(device: &wgpu::Device, size: [u32; 2]) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("picture"),
            size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: COLOUR,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        Self { texture, size }
    }

    pub fn view(&self) -> wgpu::TextureView {
        self.texture.create_view(&Default::default())
    }

    /// RGBA, row by row.
    pub fn read(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Result<Vec<u8>> {
        let copied = Copied::new(device, queue, &self.texture, self.size);
        device.poll(wgpu::Maintain::Wait);
        copied.take().context("The graphics card didn't answer")?
    }
}

/// A picture on its way from the graphics card into memory.
pub struct Copied {
    buffer: wgpu::Buffer,
    answer: std::sync::mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>,
    pub size: [u32; 2],
}

impl Copied {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture, size: [u32; 2]) -> Self {
        let row = size[0] * 4;
        let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("picture"),
            size: padded as u64 * size[1] as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: None },
            },
            wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        );
        queue.submit([encoder.finish()]);
        let (send, answer) = std::sync::mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = send.send(r);
        });
        Self { buffer, answer, size }
    }

    /// RGBA, row by row. `None` if it has not arrived yet.
    pub fn take(&self) -> Option<Result<Vec<u8>>> {
        let answer = self.answer.try_recv().ok()?;
        if let Err(e) = answer {
            return Some(Err(e).context("The picture cannot be read"));
        }
        let row = self.size[0] as usize * 4;
        let data = self.buffer.slice(..).get_mapped_range();
        let padded = data.len() / self.size[1] as usize;
        let mut out = Vec::with_capacity(row * self.size[1] as usize);
        data.chunks(padded).for_each(|r| out.extend_from_slice(&r[..row]));
        Some(Ok(out))
    }
}

/// Hands a scene to the renderer when egui draws the window.
pub struct Draw(pub std::sync::Mutex<Option<Scene>>);

impl Draw {
    pub fn new(scene: Scene) -> Self {
        Self(std::sync::Mutex::new(Some(scene)))
    }
}

impl CallbackTrait for Draw {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let scene = self.0.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let (Some(scene), Some(r)) = (scene, resources.get_mut::<Renderer>()) {
            r.update(device, queue, scene);
        }
        Vec::new()
    }

    fn paint(&self, info: PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, resources: &CallbackResources) {
        let Some((r, front)) = resources.get::<Renderer>().and_then(|r| Some((r, r.front.as_ref()?))) else { return };
        let v = info.viewport_in_pixels();
        pass.set_viewport(v.left_px as f32, v.top_px as f32, v.width_px as f32, v.height_px as f32, 0.0, 1.0);
        pass.set_pipeline(&r.copy);
        pass.set_bind_group(0, &front.copy_group, &[]);
        pass.draw(0..3, 0..1);
    }
}
