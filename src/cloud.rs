//! An open cloud with everything that belongs to it: camera, filters, measurements, profile and findings.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use glam::{DVec2, DVec3};

use crate::app::{Shell, Tab};
use crate::camera::{room, Camera, Pose, Preset, View};
use crate::colour::{Colours, Mode};
use crate::findings::{Finding, Project, SavedView};
use crate::lod::{self, Drawn, Limits, Selection};
use crate::octree::{Aabb, DecodedNode, NodeMap, VoxelKey};
use crate::packed::{EdlUniforms, SceneUniforms};
use crate::profile_view::ProfileView;
use crate::renderer::{GpuNode, Scene, Uploader};
use crate::settings::{Backdrop, Settings};
use crate::source::{PointDetails, PointSource};
use crate::stream::{CardFull, Stream};
use crate::tools::{pick, Clip, Filter, Hit, Measurement, Profile, Strip};
use crate::widgets::Scale;

/// Pixels around the cursor in which a point is looked for, at a normal screen resolution.
const REACH: f64 = 8.0;
/// Nodes read for one pick at full density.
const FOCUS_NODES: usize = 28;
/// Size of the largest points, in pixels.
const LARGEST: f64 = 44.0;
/// The camera counts as still after this time.
const STILL: Duration = Duration::from_millis(160);
/// A picture that takes more milliseconds has too many points to move smoothly.
const SLOW: f64 = 40.0;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Tool {
    Navigate,
    Inspect,
    Measure,
    Profile,
    Pin,
    Box,
}

/// The clipping box. It keeps its place while it is off.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ClipBox {
    pub on: bool,
    pub inverted: bool,
    pub area: Aabb,
}

/// The height slice. It keeps its place while it is off.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Slice {
    pub on: bool,
    pub low: f64,
    pub high: f64,
}

/// How elevations and intensities are distributed.
pub struct Spread {
    /// Elevations worth a place on a slider: without the odd point far away, with some room.
    pub shown: (f64, f64),
    /// Points per height step in that range, the fullest one is 1.
    pub heights: Vec<f32>,
    pub elevation: (f64, f64),
    pub intensity: (f64, f64),
    /// Nodes this was made of.
    nodes: usize,
}

const HEIGHT_STEPS: usize = 72;

impl Spread {
    fn of(nodes: &[Arc<DecodedNode>], limits: (f64, f64)) -> Self {
        const FINE: usize = 2048;
        let span = (limits.1 - limits.0).max(1e-9);
        let mut z = vec![0u64; FINE];
        let mut intensity = vec![0u64; 65_536];
        for n in nodes {
            // each level is thinner than the next one, so a coarse node counts as much as all its children
            let weight = (4096 / n.points.len().clamp(1, 4096)).max(1) as u64;
            for p in n.points.iter().step_by(n.points.len() / 40_000 + 1) {
                let at = (n.origin.z + p.q()[2] as f64 * n.step() - limits.0) / span * FINE as f64;
                z[(at.max(0.0) as usize).min(FINE - 1)] += weight;
                intensity[p.intensity() as usize] += weight;
            }
        }
        // without the odd point far above or below
        let between = |counts: &[u64], share: f64| {
            let all: u64 = counts.iter().sum();
            let edge = (all as f64 * share) as u64;
            let mut sum = 0;
            let lo = counts.iter().position(|c| (sum += c, sum > edge).1).unwrap_or(0);
            sum = 0;
            let hi = counts.iter().rposition(|c| (sum += c, sum > edge).1).unwrap_or(counts.len() - 1);
            (lo, hi.max(lo))
        };
        let (lo, hi) = between(&z, 0.004);
        let (i_lo, i_hi) = between(&intensity, 0.01);
        let at = |i: usize| limits.0 + i as f64 / FINE as f64 * span;
        let room = ((hi - lo) / 3).max(4);
        let (from, to) = (lo.saturating_sub(room), (hi + 1 + room).min(FINE));
        let step = |i: usize| from + (to - from) * i / HEIGHT_STEPS;
        let steps: Vec<u64> = (0..HEIGHT_STEPS).map(|i| z[step(i)..step(i + 1).max(step(i) + 1).min(FINE)].iter().sum()).collect();
        let most = steps.iter().copied().max().unwrap_or(1).max(1) as f32;
        Self {
            shown: (at(from), at(to)),
            // the root makes small numbers visible
            heights: steps.iter().map(|&c| (c as f32 / most).sqrt()).collect(),
            elevation: (at(lo), at(hi + 1)),
            intensity: (i_lo as f64, (i_hi as f64).max(i_lo as f64 + 1.0)),
            nodes: nodes.len(),
        }
    }
}

pub struct Selected {
    pub hit: Hit,
    /// Everything the file says about the point. It is read again for this.
    pub details: Option<PointDetails>,
    waiting: Option<Receiver<PointDetails>>,
}

/// A click whose point is still being looked up at full density.
pub struct Click {
    pub view: View,
    pub pixel: DVec2,
    tool: Tool,
    since: Instant,
}

/// Follows the camera, to know when it rests and how many points it can take while it moves.
struct Motion {
    pose: Pose,
    parallel: bool,
    size: DVec2,
    /// When the camera was last seen moving.
    changed: Instant,
    moved: bool,
    last_frame: Instant,
    /// The longest time between two pictures since the last movement.
    slowest: Duration,
    was_slow: bool,
    /// Pictures that are still made at once after a movement, to see how long the last one takes.
    follow: u8,
    /// Share of the full detail that keeps the movement smooth.
    quality: f64,
}

/// The share of the detail for the next picture, if the last one took `ms`.
fn adjusted(quality: f64, ms: f64, slow_again: bool) -> f64 {
    if ms > SLOW {
        // a single slow picture can be an accident
        let least = if slow_again { 0.1 } else { 0.5 };
        (quality * (36.0 / ms).max(least)).max(0.04)
    } else if ms < 24.0 {
        (quality * 1.06).min(1.0)
    } else {
        quality
    }
}

pub struct Cloud {
    pub source: Arc<dyn PointSource>,
    pub stream: Stream<Option<Arc<GpuNode>>>,
    pub camera: Camera,
    pub project: Project,
    pub opened_in: Duration,

    pub classes: Filter,
    pub clip: ClipBox,
    pub slice: Slice,
    pub colours: Colours,
    /// Ranges follow the data until the user changes them.
    pub auto_elevation: bool,
    pub auto_intensity: bool,
    pub spread: Option<Spread>,

    pub selection: Selection,
    /// Loaded nodes of the current picture.
    drawn: Vec<Arc<DecodedNode>>,
    pub drawn_points: usize,
    focus: Vec<VoxelKey>,
    motion: Motion,
    pub view: Option<View>,
    /// Pixels per point of the window.
    pub density: f64,

    pub hover: Option<Hit>,
    hovered_at: Option<DVec2>,
    /// The picture under the cursor has changed.
    hover_stale: bool,
    pub click: Option<Click>,
    /// The place that a drag turns around.
    pub pivot: Option<DVec3>,
    pub pulse: Option<(DVec3, Instant)>,

    pub selected: Option<Selected>,
    /// First of two points for a measurement, a profile or a box.
    pub first: Option<DVec3>,
    pub measurements: Vec<Measurement>,
    next_measurement: usize,
    pub strip_width: f64,
    pub profile: Option<Profile>,
    pub profile_view: ProfileView,
    profile_filter: Filter,
    profile_changed: Option<Instant>,
    pub finding: Option<String>,
    pub show_findings: bool,
}

impl Cloud {
    pub fn new(
        ctx: &egui::Context,
        source: Arc<dyn PointSource>,
        project: Project,
        uploader: Option<Uploader>,
        settings: &Settings,
        opened_in: Duration,
    ) -> Self {
        let info = source.info().clone();
        let repaint = ctx.clone();
        let stream = Stream::new(
            source.clone(),
            Box::new(move |n| match &uploader {
                // the library panics when there is no room
                Some(u) if !n.points.is_empty() => match catch_unwind(AssertUnwindSafe(|| u.upload(&n.points))) {
                    Ok(g) => Ok(Some(Arc::new(g))),
                    Err(_) => Err(CardFull.into()),
                },
                _ => Ok(None),
            }),
            Box::new(move || repaint.request_repaint()),
        );
        let camera = Camera::new(info.bounds, false);
        let (low, high) = (info.bounds.min.z, info.bounds.max.z);
        let mode = if info.has_rgb { Mode::Rgb } else { Mode::Elevation };
        let motion = Motion {
            pose: camera.pose,
            parallel: camera.parallel,
            size: DVec2::ZERO,
            changed: Instant::now(),
            moved: false,
            last_frame: Instant::now(),
            slowest: Duration::ZERO,
            was_slow: false,
            follow: 0,
            quality: 1.0,
        };
        Self {
            source,
            stream,
            finding: project.findings.first().map(|f| f.id.clone()),
            project,
            opened_in,
            classes: Filter::default(),
            clip: ClipBox { on: false, inverted: false, area: info.bounds },
            slice: Slice { on: false, low, high },
            colours: Colours { mode, ramp: settings.ramp, elevation: (low, high), intensity: (0.0, 65_535.0), brightness: 1.0 },
            auto_elevation: true,
            auto_intensity: true,
            spread: None,
            selection: Selection::default(),
            drawn: Vec::new(),
            drawn_points: 0,
            focus: Vec::new(),
            motion,
            camera,
            view: None,
            density: 1.0,
            hover: None,
            hovered_at: None,
            hover_stale: true,
            click: None,
            pivot: None,
            pulse: None,
            selected: None,
            first: None,
            measurements: Vec::new(),
            next_measurement: 1,
            strip_width: crate::widgets::round_step((info.bounds.size().truncate().length() / 50.0).min(2.0)).max(0.02),
            profile: None,
            profile_view: ProfileView::default(),
            profile_filter: Filter::default(),
            profile_changed: None,
            show_findings: true,
        }
    }

    /// Scale of the sliders for elevations.
    pub fn heights(&self) -> Scale {
        let b = self.source.info().bounds;
        let all = (b.min.z, b.max.z);
        Scale::new(self.spread.as_ref().map_or(all, |s| s.shown), all)
    }

    pub fn unit(&self) -> &'static str {
        self.source.info().crs.unit.label()
    }

    /// What is shown, from all filters together.
    pub fn filter(&self) -> Filter {
        Filter {
            classes: self.classes.classes,
            clip: self.clip.on.then_some(Clip { area: self.clip.area, inverted: self.clip.inverted }),
            band: self.slice.on.then_some((self.slice.low, self.slice.high)),
        }
    }

    pub fn is_moving(&self) -> bool {
        self.motion.changed.elapsed() < STILL
    }

    /// Smoothed share of the detail that is drawn while moving.
    pub fn quality(&self) -> f64 {
        self.motion.quality
    }

    /// Finds out whether the camera has moved, and how fast the last pictures were.
    fn watch(&mut self, ctx: &egui::Context, size: DVec2, settings: &Settings) -> f64 {
        let m = &mut self.motion;
        let moved = m.pose != self.camera.pose || m.size != size || m.parallel != self.camera.parallel;
        let frame = m.last_frame.elapsed();
        m.last_frame = Instant::now();
        // only pictures that follow each other without a pause say something about the speed
        if ctx.requested_repaint_last_pass() {
            m.slowest = m.slowest.max(frame);
        }
        if moved {
            if settings.smooth && m.slowest > Duration::ZERO {
                let ms = m.slowest.as_secs_f64() * 1000.0;
                m.quality = adjusted(m.quality, ms, m.was_slow);
                m.was_slow = ms > SLOW;
            }
            m.slowest = Duration::ZERO;
            m.follow = 2;
            m.pose = self.camera.pose;
            m.parallel = self.camera.parallel;
            m.size = size;
            self.hover_stale = true;
        }
        // the rest begins with the first picture without a movement, however long the last one took
        if moved || m.moved {
            m.changed = Instant::now();
        }
        m.moved = moved;
        if m.follow > 0 {
            m.follow -= 1;
            ctx.request_repaint();
        }
        if self.is_moving() && settings.smooth { self.motion.quality } else { 1.0 }
    }

    /// Chooses the nodes of this frame, asks for the missing ones, and describes the picture.
    pub fn frame(&mut self, ctx: &egui::Context, settings: &Settings, background: egui::Color32, table: &Arc<[u32]>, size: DVec2, density: f64) -> Scene {
        self.density = density;
        if self.camera.tick() {
            ctx.request_repaint();
        }
        let quality = self.watch(ctx, size, settings);
        if quality < 1.0 {
            // draw it once more in full detail when the camera rests
            ctx.request_repaint_after(STILL + Duration::from_millis(5));
        }
        if self.stream.collect() {
            self.hover_stale = true;
        }
        self.stream.next_frame();
        self.update_spread();

        let view = self.camera.view(size);
        let filter = self.filter();
        let limits = Limits {
            points: (settings.budget * 1e6 * quality) as usize,
            spacing: settings.spacing * density / quality.sqrt(),
        };
        let info = self.source.info();
        self.selection = {
            let tree = self.source.tree();
            let bounds = |k: &VoxelKey| self.stream.peek(k).map(|l| l.node.bounds);
            lod::select(&tree, info, &view, &limits, &filter, bounds)
        };

        let mut nodes: NodeMap<Drawn> = NodeMap::default();
        let mut gpu: NodeMap<Arc<GpuNode>> = NodeMap::default();
        self.drawn.clear();
        self.drawn_points = 0;
        for key in &self.selection.nodes {
            let empty = self.source.tree().get(key).is_none_or(|e| e.point_count == 0);
            if empty {
                let cube = key.cube(&info.root);
                nodes.insert(*key, Drawn { origin: cube.min, size: cube.max_extent(), gap: 0.0, fine_gap: 0.0, has_rgb: false, aligned: true, empty });
            } else if let Some(l) = self.stream.get(key) {
                let n = &l.node;
                nodes.insert(*key, Drawn { origin: n.origin, size: n.size, gap: n.gap, fine_gap: n.fine_gap, has_rgb: n.has_rgb, aligned: n.aligned, empty });
                self.drawn_points += n.points.len();
                self.drawn.push(n.clone());
                if let Some(g) = &l.gpu {
                    gpu.insert(*key, g.clone());
                }
            }
        }
        // nodes for a pick at full density come first, then the picture from coarse to fine
        for k in &self.focus {
            self.stream.get(k);
        }
        let wanted = self.focus.iter().chain(&self.selection.pages).chain(&self.selection.nodes).copied();
        let tree = self.source.tree();
        let wanted: Vec<VoxelKey> = wanted.filter(|k| tree.get(k).is_some_and(|e| e.point_count != 0)).collect();
        drop(tree);
        self.stream.want(wanted.into_iter());
        self.stream.trim((settings.memory * 1024.0 * 1024.0) as usize);

        let scene = self.scene(&view, settings, density, background, table, &nodes, &gpu);
        self.view = Some(view);
        scene
    }

    #[allow(clippy::too_many_arguments)]
    fn scene(
        &self,
        view: &View,
        settings: &Settings,
        density: f64,
        background: egui::Color32,
        palette: &Arc<[u32]>,
        nodes: &NodeMap<Drawn>,
        gpu: &NodeMap<Arc<GpuNode>>,
    ) -> Scene {
        let (table, order) = lod::table(nodes, view);
        // where points are drawn larger than this many pixels, they are bent
        const LARGE: f64 = 4.5;
        let mut draws: Vec<(f64, u32, bool)> = order
            .iter()
            .zip(0..)
            .filter(|(k, _)| gpu.contains_key(k))
            .map(|(k, slot)| {
                let n = &nodes[k];
                let nearest = view.nearest_depth(&Aabb::cube(n.origin, n.size));
                let px = if settings.adaptive { n.gap as f64 * view.pixels_per_metre(nearest) * 1.8 * settings.fill } else { settings.size * density };
                (nearest, slot, settings.round && px > LARGE * density)
            })
            .collect();
        draws.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        Scene {
            uniforms: self.uniforms(view, settings, density, &self.filter()),
            edl: edl(view, settings, density, background, self.camera.pose.distance),
            palette: palette.clone(),
            order: draws.into_iter().map(|(_, slot, bent)| (slot, bent)).collect(),
            table,
            nodes: order.iter().map(|k| gpu.get(k).cloned()).collect(),
            size: [view.size.x as u32, view.size.y as u32],
        }
    }

    fn uniforms(&self, view: &View, settings: &Settings, density: f64, filter: &Filter) -> SceneUniforms {
        let o = view.origin;
        let vec = |p: DVec3, w: bool| (p - o).as_vec3().extend(w as u32 as f32).to_array();
        let clip = filter.clip.unwrap_or(Clip { area: self.clip.area, inverted: false });
        let (low, high) = filter.band.map_or((f32::MIN, f32::MAX), |(a, b)| ((a - o.z) as f32, (b - o.z) as f32));
        let c = &self.colours;
        let mut class_mask = [[0; 4]; 2];
        filter.classes.iter().enumerate().for_each(|(i, m)| class_mask[i / 4][i % 4] = *m);
        SceneUniforms {
            view_proj: view.matrix().to_cols_array_2d(),
            viewport: [view.size.x as f32, view.size.y as f32, (1.4 * density) as f32, (LARGEST * density) as f32],
            style: [view.scale as f32, settings.fill as f32, c.brightness, (settings.size * density) as f32],
            flags: [c.mode as u32, settings.adaptive as u32, settings.round as u32, 0],
            range: [(c.elevation.0 - o.z) as f32, (c.elevation.1 - o.z) as f32, c.intensity.0 as f32, c.intensity.1 as f32],
            clip_min: vec(clip.area.min, filter.clip.is_some()),
            clip_max: vec(clip.area.max, clip.inverted),
            band: [low, high, if view.parallel { ((view.far - view.near) as f32).recip() } else { 0.0 }, 0.0],
            class_mask,
        }
    }

    /// The nodes and the description of a still picture of another size: what is on the screen, with more pixels.
    pub fn picture(&self, settings: &Settings, background: egui::Color32, table: &Arc<[u32]>, scale: f64) -> Option<(Scene, View)> {
        let now = self.view.as_ref()?;
        let size = (now.size * scale).round();
        let view = self.camera.view(size);
        let mut nodes: NodeMap<Drawn> = NodeMap::default();
        let mut gpu: NodeMap<Arc<GpuNode>> = NodeMap::default();
        for n in &self.drawn {
            nodes.insert(n.key, Drawn { origin: n.origin, size: n.size, gap: n.gap, fine_gap: n.fine_gap, has_rgb: n.has_rgb, aligned: n.aligned, empty: false });
            if let Some(g) = self.stream.peek(&n.key).and_then(|l| l.gpu.clone()) {
                gpu.insert(n.key, g);
            }
        }
        let scene = self.scene(&view, settings, self.density * scale, background, table, &nodes, &gpu);
        Some((scene, view))
    }

    /// Ranges for colours and the height slice, from the coarse nodes. They cover the whole cloud.
    fn update_spread(&mut self) {
        const ENOUGH: usize = 12;
        if self.spread.as_ref().is_some_and(|s| s.nodes >= ENOUGH) {
            return;
        }
        let mut nodes: Vec<Arc<DecodedNode>> = Vec::new();
        let mut level = vec![VoxelKey::ROOT];
        let tree = self.source.tree();
        for _ in 0..4 {
            nodes.extend(level.iter().filter_map(|k| self.stream.peek(k)).filter(|l| !l.node.points.is_empty()).map(|l| l.node.clone()));
            if nodes.len() >= ENOUGH || nodes.iter().map(|n| n.points.len()).sum::<usize>() > 100_000 {
                break;
            }
            level = level.iter().flat_map(|k| (0..8).map(|i| k.child(i))).filter(|k| tree.contains_key(k)).collect();
        }
        drop(tree);
        if nodes.is_empty() || self.spread.as_ref().is_some_and(|s| s.nodes == nodes.len()) {
            return;
        }
        let b = self.source.info().bounds;
        let s = Spread::of(&nodes, (b.min.z, b.max.z));
        if self.auto_elevation {
            self.colours.elevation = s.elevation;
        }
        if self.auto_intensity {
            self.colours.intensity = s.intensity;
        }
        self.spread = Some(s);
    }

    /// Nodes in which a point is looked for: those of the picture and the ones read for this.
    fn pick_nodes(&self) -> Vec<Arc<DecodedNode>> {
        let extra = self.focus.iter().filter(|k| !self.drawn.iter().any(|n| n.key == **k));
        self.drawn.iter().cloned().chain(extra.filter_map(|k| self.stream.peek(k)).map(|l| l.node.clone())).collect()
    }

    fn around(&self, view: &View, hit: &Hit) -> Vec<VoxelKey> {
        let radius = 1.5 * REACH * self.density / view.pixels_per_metre(hit.depth);
        lod::around(&self.source.tree(), &self.source.info().root, hit.pos, radius, FOCUS_NODES)
    }

    /// Finds the point under the cursor. `full` reads the finest nodes there first.
    pub fn update_hover(&mut self, pixel: Option<DVec2>, full: bool) {
        let moved = match (pixel, self.hovered_at) {
            (Some(a), Some(b)) => a.distance(b) > 0.5,
            (a, b) => a.is_some() != b.is_some(),
        };
        if !moved && !self.hover_stale {
            return;
        }
        self.hovered_at = pixel;
        self.hover_stale = false;
        self.hover = match (pixel, &self.view) {
            (Some(px), Some(view)) => pick(&self.pick_nodes(), view, px, REACH * self.density, &self.filter()),
            _ => None,
        };
        if self.click.is_none() {
            self.focus = match (&self.hover, &self.view) {
                (Some(h), Some(v)) if full => self.around(v, h),
                _ => Vec::new(),
            };
        }
    }

    pub fn pick_at(&self, pixel: DVec2) -> Option<Hit> {
        pick(&self.pick_nodes(), self.view.as_ref()?, pixel, REACH * self.density, &self.filter())
    }

    /// Starts to look up the clicked point.
    pub fn start_click(&mut self, pixel: DVec2, tool: Tool) {
        if let Some(view) = self.view.clone() {
            self.click = Some(Click { view, pixel, tool, since: Instant::now() });
        }
    }

    /// Finishes a click as soon as the finest nodes around it are there.
    pub fn settle_click(&mut self, ctx: &egui::Context, shell: &mut Shell) {
        let Some(c) = &self.click else { return };
        let Some(hit) = pick(&self.pick_nodes(), &c.view, c.pixel, REACH * self.density, &self.filter()) else {
            if c.tool != Tool::Navigate {
                shell.say("There is no point here.");
            }
            self.click = None;
            return;
        };
        let patience = if self.source.info().location.is_url() { 8 } else { 3 };
        let need = if shell.settings.full_density { self.around(&c.view, &hit) } else { Vec::new() };
        let missing = need.iter().any(|k| self.stream.peek(k).is_none() && !self.stream.has_failed(k) && self.has_points(k));
        if missing && c.since.elapsed() < Duration::from_secs(patience) {
            self.focus = need;
            ctx.request_repaint_after(Duration::from_millis(60));
            return;
        }
        let tool = c.tool;
        self.click = None;
        self.act(ctx, shell, tool, hit);
    }

    fn has_points(&self, key: &VoxelKey) -> bool {
        self.source.tree().get(key).is_some_and(|e| e.point_count != 0)
    }

    fn act(&mut self, ctx: &egui::Context, shell: &mut Shell, tool: Tool, hit: Hit) {
        let at = hit.tidy();
        match tool {
            Tool::Navigate | Tool::Inspect => {
                self.select(ctx, hit);
                if tool == Tool::Inspect {
                    shell.show(Tab::Data);
                }
            }
            Tool::Pin => {
                let f = Finding::point(self.project.next_id(), at);
                self.add_finding(shell, f);
            }
            Tool::Measure | Tool::Profile | Tool::Box => {
                let Some(first) = self.first.take() else {
                    self.first = Some(at);
                    return;
                };
                if first == at {
                    shell.say("That is the same point. Choose another one.");
                    self.first = Some(first);
                    return;
                }
                match tool {
                    Tool::Measure => {
                        self.measurements.push(Measurement { id: self.next_measurement, a: first, b: at });
                        self.next_measurement += 1;
                        shell.show(Tab::Tools);
                    }
                    Tool::Profile => {
                        self.start_profile(ctx, Strip { a: first, b: at, width: self.strip_width });
                        self.profile_view.open = true;
                        shell.tool = Tool::Navigate;
                    }
                    _ => {
                        let f = Finding::along(self.project.next_id(), first, at);
                        self.add_finding(shell, f);
                    }
                }
            }
        }
    }

    fn add_finding(&mut self, shell: &mut Shell, f: Finding) {
        self.finding = Some(f.id.clone());
        self.project.add(f);
        self.show_findings = true;
        shell.tool = Tool::Navigate;
        shell.show(Tab::Findings);
        shell.focus_title = true;
    }

    pub fn select(&mut self, ctx: &egui::Context, hit: Hit) {
        let (send, waiting) = channel();
        let (source, node, point, repaint) = (self.source.clone(), hit.node.clone(), hit.point, ctx.clone());
        let read = move || {
            if let Ok(d) = source.details(&node, point) {
                let _ = send.send(d);
            }
            repaint.request_repaint();
        };
        let started = std::thread::Builder::new().name(crate::stream::THREAD_NAME.into()).spawn(read).is_ok();
        self.selected = Some(Selected { hit, details: None, waiting: started.then_some(waiting) });
    }

    /// Takes over what background work has finished, and starts what is due.
    pub fn tick(&mut self, ctx: &egui::Context, shell: &mut Shell) {
        if let Some(s) = &mut self.selected {
            if let Some(d) = s.waiting.as_ref().and_then(|w| w.try_recv().ok()) {
                s.details = Some(d);
                s.waiting = None;
            }
        }
        if let Some(e) = self.stream.error.take() {
            shell.warn(format!("Some points could not be read: {e}"));
        }
        if let Some(after) = self.project.tick() {
            ctx.request_repaint_after(after);
        }
        if let Some(n) = self.project.note.take() {
            shell.note_for_long(n);
        }
        // a profile follows the filters, a moment after they have changed
        if let Some(strip) = self.profile.as_ref().map(|p| p.strip.clone()) {
            let wanted = Strip { width: self.strip_width, ..strip.clone() };
            if wanted != strip || self.profile_filter != self.filter() {
                let since = *self.profile_changed.get_or_insert_with(Instant::now);
                let calm = !ctx.input(|i| i.pointer.any_down());
                if calm && since.elapsed() > Duration::from_millis(200) {
                    self.start_profile(ctx, wanted);
                } else {
                    ctx.request_repaint_after(Duration::from_millis(80));
                }
            } else {
                self.profile_changed = None;
            }
        }
    }

    pub fn start_profile(&mut self, ctx: &egui::Context, strip: Strip) {
        let filter = self.filter();
        let loaded: NodeMap<Arc<DecodedNode>> = self.pick_nodes().into_iter().map(|n| (n.key, n)).collect();
        let repaint = ctx.clone();
        self.profile_filter = filter;
        self.profile_changed = None;
        self.profile = Some(Profile::start(
            self.source.clone(),
            strip,
            filter,
            Box::new(move |k| loaded.get(k).cloned()),
            Box::new(move || repaint.request_repaint()),
        ));
    }

    pub fn clear_profile(&mut self) {
        self.profile = None;
        self.profile_view.close();
    }

    /// Steps back: first a started tool, then a choice.
    pub fn escape(&mut self) -> bool {
        if self.click.take().is_some() || self.first.take().is_some() {
            return true;
        }
        self.selected.take().is_some()
    }

    fn room(&self) -> DVec2 {
        room(self.view.as_ref().map_or(DVec2::new(1280.0, 800.0), |v| v.size / self.density))
    }

    pub fn fit(&mut self) {
        let room = self.room();
        self.camera.fit(room, true);
    }

    pub fn look(&mut self, preset: Preset) {
        let room = self.room();
        self.camera.look(preset, room, true);
    }

    /// Flies to a finding: to its stored view, or to one that shows it well.
    pub fn go_to(&mut self, id: &str) {
        let Some(f) = self.project.get(id) else { return };
        let (pose, parallel) = match &f.view {
            Some(v) => pose_of(v),
            None => {
                let size = f.bounds().max_extent().max(4.0);
                let (yaw, pitch) = Preset::Oblique.angles();
                let pose = Pose { target: f.center(), distance: size * 3.5, yaw, pitch };
                (pose, self.camera.parallel)
            }
        };
        self.camera.parallel = parallel;
        self.camera.go(pose, true);
    }

    /// Stores the current view with a finding.
    pub fn keep_view(&mut self, id: &str) {
        let v = saved_view(&self.camera);
        if let Some(f) = self.project.findings.iter_mut().find(|f| f.id == id) {
            f.view = Some(v);
            f.updated = crate::findings::now();
            self.project.touch();
        }
    }

    pub fn look_at(&mut self, place: DVec3) {
        let pose = Pose { target: place, ..self.camera.pose };
        self.camera.go(pose, true);
        self.pulse = Some((place, Instant::now()));
    }
}

fn edl(view: &View, settings: &Settings, density: f64, background: egui::Color32, distance: f64) -> EdlUniforms {
    let [r, g, b, _] = background.to_normalized_gamma_f32();
    let strength = if settings.shading { settings.shading_strength * 9.0 } else { 0.0 };
    // how much depth is as long as a pixel is wide
    let pixel = if view.parallel { 1.0 / (view.scale * (view.far - view.near)) } else { 1.0 / view.scale };
    EdlUniforms {
        params: [strength as f32, (1.4 * density).max(1.0) as f32, view.parallel as u32 as f32, distance as f32],
        depth: [view.near as f32, if view.parallel { view.far as f32 } else { 0.0 }, settings.adaptive as u32 as f32, pixel as f32],
        background: [r, g, b, (LARGEST * density) as f32],
    }
}

pub fn backdrop(settings: &Settings) -> egui::Color32 {
    match settings.backdrop {
        Backdrop::Window => {
            if settings.theme == crate::theme::Theme::Dark {
                egui::Color32::from_rgb(0x0A, 0x13, 0x18)
            } else {
                egui::Color32::from_rgb(0xF3, 0xF6, 0xF8)
            }
        }
        Backdrop::Black => egui::Color32::BLACK,
        Backdrop::White => egui::Color32::WHITE,
    }
}

fn half_angle(degrees: f64) -> f64 {
    (degrees.clamp(1.0, 170.0).to_radians() * 0.5).tan()
}

/// Our camera always has the same field of view, so others are translated into a distance.
pub fn pose_of(v: &SavedView) -> (Pose, bool) {
    let (eye, target) = (DVec3::from_array(v.position), DVec3::from_array(v.focal));
    let d = eye - target;
    let own = (crate::camera::FIELD_OF_VIEW * 0.5).tan();
    let distance = if v.parallel && v.scale > 0.0 { v.scale / own } else { d.length() * half_angle(v.angle) / own };
    let flat = d.truncate();
    // looking straight down, only the up direction tells where north is
    let up = DVec3::from_array(v.up).truncate();
    let yaw = if flat.length() > 1e-6 * d.length().max(1e-9) {
        flat.y.atan2(flat.x)
    } else if up.length() > 1e-6 {
        (-up.y).atan2(-up.x)
    } else {
        Preset::Plan.angles().0
    };
    (Pose { target, distance: distance.max(1e-3), yaw, pitch: d.z.atan2(flat.length()) }, v.parallel)
}

pub fn saved_view(c: &Camera) -> SavedView {
    let p = &c.pose;
    let own = (crate::camera::FIELD_OF_VIEW * 0.5).tan();
    SavedView {
        position: p.eye().to_array(),
        focal: p.target.to_array(),
        // other programs expect the vertical, except where it can't be seen
        up: if c.is_plan() { p.axes().1.to_array() } else { [0.0, 0.0, 1.0] },
        parallel: c.parallel,
        scale: p.distance * own,
        angle: crate::camera::FIELD_OF_VIEW.to_degrees(),
        other: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detail_follows_the_speed_of_the_card() {
        // a card that needs 900 ms for all points gets smooth within a few pictures, and stays there
        let mut q = 1.0;
        let mut times = Vec::new();
        for _ in 0..30 {
            let ms = 900.0 * q;
            q = adjusted(q, ms, times.last().is_some_and(|t| *t > SLOW));
            times.push(ms);
        }
        assert!(times[3] < 60.0, "{times:?}");
        assert!(times[10..].iter().all(|t| (15.0..45.0).contains(t)), "{times:?}");
        // a single hiccup costs half the detail at most, and it comes back
        let mut q = adjusted(1.0, 700.0, false);
        assert_eq!(q, 0.5);
        for _ in 0..15 {
            q = adjusted(q, 16.7, false);
        }
        assert_eq!(q, 1.0);
        assert_eq!(adjusted(0.3, 30.0, false), 0.3);
    }

    #[test]
    fn views_survive_saving() {
        for (yaw, pitch, parallel) in [(0.3, 0.7, false), (-1.2, 0.0, true), (Preset::Plan.angles().0, Preset::Plan.angles().1, true), (2.0, std::f64::consts::FRAC_PI_2, false)] {
            let pose = Pose { target: DVec3::new(640_000.0, 2_600_000.0, 12.0), distance: 85.0, yaw, pitch };
            let mut c = Camera::new(Aabb::new(DVec3::ZERO, DVec3::splat(1e7)), parallel);
            c.pose = pose;
            let (p, par) = pose_of(&saved_view(&c));
            assert_eq!(par, parallel);
            assert!((p.target - pose.target).length() < 1e-9 && (p.distance - pose.distance).abs() < 1e-6);
            assert!((p.pitch - pitch).abs() < 1e-6, "{} {pitch}", p.pitch);
            assert!(((p.yaw - yaw).sin()).abs() < 1e-6 && (p.yaw - yaw).cos() > 0.0, "{} {yaw}", p.yaw);
        }
        // the scale of a parallel view counts, not the distance of its eye
        let v = SavedView { position: [0.0, 0.0, 1000.0], focal: [0.0; 3], up: [0.0, 1.0, 0.0], parallel: true, scale: 25.0, angle: 30.0, other: Default::default() };
        let (p, _) = pose_of(&v);
        assert!((p.distance * (crate::camera::FIELD_OF_VIEW * 0.5).tan() - 25.0).abs() < 1e-9);
        assert!((p.yaw + std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    }
}
