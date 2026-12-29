//! Drawing on the graphics card.
//!
//! The points go into a picture of their own with a depth for every pixel. A second pass shades it, and a third one puts
//! it into the window. As long as nothing changes, only the last one runs.

use std::sync::Arc;

use anyhow::{Context, Result};
use eframe::egui::PaintCallbackInfo;
use eframe::egui_wgpu::wgpu::util::DeviceExt;
use eframe::egui_wgpu::{wgpu, CallbackResources, CallbackTrait, ScreenDescriptor};

use crate::packed::{EdlUniforms, FrameNode, PackedPoint, SceneUniforms};

/// Entries of the colour table: 256 of the ramp, 256 classes, 4 kinds of returns.
pub const PALETTE_LEN: usize = 256 + 256 + 4;
/// Points in one buffer. Larger nodes are divided, because not every card takes buffers above 128 MB.
const PART_POINTS: usize = 4_000_000;
const COLOUR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Points of a node on the graphics card.
pub struct GpuNode {
    parts: Vec<(wgpu::BindGroup, u32)>,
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
        GpuNode { parts }
    }
}

/// Everything one picture is made of.
#[derive(Clone)]
pub struct Scene {
    pub uniforms: SceneUniforms,
    pub edl: EdlUniforms,
    pub palette: Arc<[u32]>,
    /// One entry per drawn node, parents before children.
    pub table: Vec<FrameNode>,
    /// The nodes in the same order. `None` for a node that has no points of its own.
    pub nodes: Vec<Option<Arc<GpuNode>>>,
    /// The order to draw them in, from near to far, so that hidden points cost little. The flag is set where points are
    /// large enough to be bent, see `points.wgsl`.
    pub order: Vec<(u32, bool)>,
    pub size: [u32; 2],
}

impl Scene {
    /// True if the points of both pictures look the same.
    fn same_points(&self, o: &Scene) -> bool {
        let same = |a: &Option<Arc<GpuNode>>, b: &Option<Arc<GpuNode>>| match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        self.size == o.size
            && self.uniforms == o.uniforms
            && self.table == o.table
            && (Arc::ptr_eq(&self.palette, &o.palette) || self.palette == o.palette)
            && self.order == o.order
            && self.nodes.len() == o.nodes.len()
            && self.nodes.iter().zip(&o.nodes).all(|(a, b)| same(a, b))
    }
}

struct Target {
    size: [u32; 2],
    colour: wgpu::TextureView,
    depth: wgpu::TextureView,
    /// Colours and depths, for shading.
    group: wgpu::BindGroup,
    /// The shaded picture, and the way to read it.
    shaded: wgpu::TextureView,
    shaded_group: wgpu::BindGroup,
}

pub struct Renderer {
    uploader: Uploader,
    /// For flat and for bent points.
    points: [wgpu::RenderPipeline; 2],
    scene_layout: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
    palette: wgpu::Buffer,
    table: wgpu::Buffer,
    scene_group: wgpu::BindGroup,
    edl_layout: wgpu::BindGroupLayout,
    edl_uniforms: wgpu::Buffer,
    edl: wgpu::RenderPipeline,
    copy_layout: wgpu::BindGroupLayout,
    copy: wgpu::RenderPipeline,
    target: Option<Target>,
    /// What the target shows.
    drawn: Option<Scene>,
    /// Pictures of the points made so far.
    pub pictures: u64,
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

fn storage(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl Renderer {
    pub fn new(device: &wgpu::Device, window: wgpu::TextureFormat) -> Self {
        let points_module = device.create_shader_module(wgpu::include_wgsl!("points.wgsl"));
        let edl_module = device.create_shader_module(wgpu::include_wgsl!("edl.wgsl"));
        let both = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let vertex = wgpu::ShaderStages::VERTEX;
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
        };
        let uniform = wgpu::BufferBindingType::Uniform;
        let scene_layout =
            layout("scene", &[buffer_entry(0, both, uniform), buffer_entry(1, vertex, READ), buffer_entry(2, vertex, READ)]);
        let points_layout = layout("points", &[buffer_entry(0, vertex, READ)]);
        let edl_layout = layout(
            "edl",
            &[
                texture_entry(0, wgpu::TextureSampleType::Float { filterable: false }),
                texture_entry(1, wgpu::TextureSampleType::Depth),
                buffer_entry(2, wgpu::ShaderStages::FRAGMENT, uniform),
            ],
        );

        let pipeline = |label, layouts: &[&wgpu::BindGroupLayout], module: &wgpu::ShaderModule, entries: [&str; 2], format, depth| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: layouts,
                push_constant_ranges: &[],
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some(entries[0]),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(entries[1]),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: Default::default(),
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
        let points = ["fs_flat", "fs_bent"].map(|f| {
            pipeline("points", &[&scene_layout, &points_layout], &points_module, ["vs_points", f], COLOUR, Some(depth.clone()))
        });
        let edl = pipeline("edl", &[&edl_layout], &edl_module, ["vs_edl", "fs_edl"], COLOUR, None);
        let copy_layout = layout("copy", &[texture_entry(0, wgpu::TextureSampleType::Float { filterable: false })]);
        let copy = pipeline("copy", &[&copy_layout], &edl_module, ["vs_edl", "fs_copy"], window, None);

        let uniform_buffer = |label, size: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let uniforms = uniform_buffer("scene", std::mem::size_of::<SceneUniforms>());
        let edl_uniforms = uniform_buffer("edl", std::mem::size_of::<EdlUniforms>());
        let palette = storage(device, "palette", (PALETTE_LEN * 4) as u64);
        let table = storage(device, "nodes", 1024 * std::mem::size_of::<FrameNode>() as u64);
        let scene_group = Self::scene_group(device, &scene_layout, &uniforms, &table, &palette);
        Self {
            uploader: Uploader { device: device.clone(), layout: points_layout },
            points,
            scene_layout,
            uniforms,
            palette,
            table,
            scene_group,
            edl_layout,
            edl_uniforms,
            edl,
            copy_layout,
            copy,
            target: None,
            drawn: None,
            pictures: 0,
        }
    }

    pub fn uploader(&self) -> Uploader {
        self.uploader.clone()
    }

    /// Lets go of the last picture's nodes, so that their memory can be freed.
    pub fn forget(&mut self) {
        self.drawn = None;
    }

    fn scene_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniforms: &wgpu::Buffer,
        table: &wgpu::Buffer,
        palette: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: table.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: palette.as_entire_binding() },
            ],
        })
    }

    fn new_target(&self, device: &wgpu::Device, size: [u32; 2]) -> Target {
        let texture = |label, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let (colour, depth, shaded) = (texture("point colours", COLOUR), texture("point depths", DEPTH), texture("shaded", COLOUR));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("edl"),
            layout: &self.edl_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&colour) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&depth) },
                wgpu::BindGroupEntry { binding: 2, resource: self.edl_uniforms.as_entire_binding() },
            ],
        });
        let shaded_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("copy"),
            layout: &self.copy_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&shaded) }],
        });
        Target { size, colour, depth, group, shaded, shaded_group }
    }

    fn write_scene(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, scene: &Scene) {
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&scene.uniforms));
        queue.write_buffer(&self.palette, 0, bytemuck::cast_slice(&scene.palette));
        let bytes: &[u8] = bytemuck::cast_slice(&scene.table);
        if bytes.len() as u64 > self.table.size() {
            self.table = storage(device, "nodes", (bytes.len() as u64).next_power_of_two());
            self.scene_group = Self::scene_group(device, &self.scene_layout, &self.uniforms, &self.table, &self.palette);
        }
        queue.write_buffer(&self.table, 0, bytes);
    }

    fn draw_points(&self, encoder: &mut wgpu::CommandEncoder, target: &Target, scene: &Scene) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("points"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.colour,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &target.depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_bind_group(0, &self.scene_group, &[]);
        let mut now = None;
        for &(slot, bent) in &scene.order {
            if now != Some(bent) {
                pass.set_pipeline(&self.points[bent as usize]);
                now = Some(bent);
            }
            for (group, count) in scene.nodes[slot as usize].iter().flat_map(|n| &n.parts) {
                pass.set_bind_group(1, group, &[]);
                pass.draw(0..count * 3, slot..slot + 1);
            }
        }
    }

    fn shade(&self, encoder: &mut wgpu::CommandEncoder, target: &Target, into: &wgpu::TextureView) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shade"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: into,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.edl);
        pass.set_bind_group(0, &target.group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Makes the picture of the points, unless the last one is still right.
    fn update(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, scene: Scene) {
        let (target, last) = match self.target.take() {
            Some(t) if t.size == scene.size => (t, self.drawn.take()),
            _ => (self.new_target(device, scene.size), None),
        };
        let same_points = last.as_ref().is_some_and(|d| d.same_points(&scene));
        if !same_points {
            self.write_scene(device, queue, &scene);
            self.draw_points(encoder, &target, &scene);
            self.pictures += 1;
        }
        if !same_points || last.is_some_and(|d| d.edl != scene.edl) {
            queue.write_buffer(&self.edl_uniforms, 0, bytemuck::bytes_of(&scene.edl));
            self.shade(encoder, &target, &target.shaded);
        }
        self.target = Some(target);
        self.drawn = Some(scene);
    }

    /// Makes a picture of any size and copies it to `into`, which has to have the format Rgba8Unorm.
    pub fn draw_into(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, scene: &Scene, into: &wgpu::TextureView) {
        let target = self.new_target(device, scene.size);
        queue.write_buffer(&self.edl_uniforms, 0, bytemuck::bytes_of(&scene.edl));
        self.write_scene(device, queue, scene);
        let mut encoder = device.create_command_encoder(&Default::default());
        self.draw_points(&mut encoder, &target, scene);
        self.shade(&mut encoder, &target, into);
        queue.submit([encoder.finish()]);
        // the shared buffers now hold the values of this picture
        self.drawn = None;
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
        let row = self.size[0] * 4;
        let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("picture"),
            size: padded as u64 * self.size[1] as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: None },
            },
            wgpu::Extent3d { width: self.size[0], height: self.size[1], depth_or_array_layers: 1 },
        );
        queue.submit([encoder.finish()]);
        let (send, receive) = std::sync::mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = send.send(r);
        });
        device.poll(wgpu::Maintain::Wait);
        receive.recv().context("The graphics card didn't answer")?.context("The picture cannot be read")?;
        let data = buffer.slice(..).get_mapped_range();
        Ok(data.chunks(padded as usize).flat_map(|r| &r[..row as usize]).copied().collect())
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
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let scene = self.0.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let (Some(scene), Some(r)) = (scene, resources.get_mut::<Renderer>()) {
            r.update(device, queue, encoder, scene);
        }
        Vec::new()
    }

    fn paint(&self, info: PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, resources: &CallbackResources) {
        let Some((r, target)) = resources.get::<Renderer>().and_then(|r| Some((r, r.target.as_ref()?))) else { return };
        let v = info.viewport_in_pixels();
        pass.set_viewport(v.left_px as f32, v.top_px as f32, v.width_px as f32, v.height_px as f32, 0.0, 1.0);
        pass.set_pipeline(&r.copy);
        pass.set_bind_group(0, &target.shaded_group, &[]);
        pass.draw(0..3, 0..1);
    }
}
