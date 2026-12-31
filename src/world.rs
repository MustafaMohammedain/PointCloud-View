//! The scene: all open clouds together, the camera, the filters and colours, and what the user measures and marks in it.

use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use glam::{DVec2, DVec3};

use crate::app::Shell;
use crate::air::{self, Air};
use crate::camera::{room, Camera, Pose, Preset, View};
use crate::cards::{self, Card};
use crate::colour::{Colours, Mode};
use crate::flight::Flight;
use crate::layer::{Layer, Part, Spread};
use crate::lod::{self, Limits};
use crate::notes::{Note, Notes, SavedView};
use crate::octree::{Aabb, DecodedNode, NodeMap, VoxelKey};
use crate::packed::{FrameNode, GapUniforms, LightUniforms, SceneUniforms};
use crate::profile_view::ProfileView;
use crate::renderer::{GpuNode, Scene, Style, Uploader, Work};
use crate::settings::{Backdrop, Settings};
use crate::source::crs::Crs;
use crate::source::location::Location;
use crate::source::{PointDetails, PointSource};
use crate::tools::{depth_near, pick, Clip, Filter, Hidden, Hit, Measurement, Profile, Shape, Strip, Through};
use crate::tuner::{Amount, Load, Tuner};
use crate::widgets::{round_step, Scale};

/// Pixels around the cursor in which a point is looked for, at a normal screen resolution.
const REACH: f64 = 8.0;
/// Nodes read for one pick at full density.
const FOCUS_NODES: usize = 28;
/// Size of the largest points, in pixels.
const LARGEST: f64 = 56.0;
/// Size of a point that stands alone.
const LONELY: f64 = 2.2;
/// Points whose neighbours are not farther away than this are drawn as dots of one pixel.
const DOTS: f64 = 1.05;
/// The same in a movement, where time counts more than the last bit of quality.
const DOTS_MOVING: f64 = 1.6;
/// The camera counts as still after this time.
const STILL: Duration = Duration::from_millis(160);

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Tool {
    /// Moves around; a click shows the values of a point.
    Navigate,
    Measure(Shape),
    Profile,
    Note,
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

/// Leaves out what is near the eye, to look into a building or through trees.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Front {
    pub on: bool,
    /// Part of the way to the place that is looked at.
    pub share: f64,
}

/// Two clouds side by side in one view, with a line between them that can be moved.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Compare {
    pub left: u32,
    pub right: u32,
    /// Place of the line from 0 to 1.
    pub at: f64,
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

/// Follows the camera, to know when it rests.
struct Motion {
    pose: Pose,
    parallel: bool,
    size: DVec2,
    /// When the camera was last seen moving.
    changed: Instant,
    moved: bool,
    last_frame: Instant,
    /// The longest time between two pictures since the last movement. Only used if the card has no clock.
    slowest: Duration,
    /// Pictures that are still made at once after a movement, to see how long the last one takes.
    follow: u8,
}

/// How much of what could be seen is on the screen.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// A point for every pixel, or all there are.
    Full,
    Loading,
    /// Fewer points for the moment, because the camera moves.
    Moving,
    /// The limit for the number of points was reached.
    Limited,
}

pub struct World {
    pub layers: Vec<Layer>,
    /// Folders and lists of tiles that were opened, with the number of their clouds.
    groups: Vec<(Location, usize)>,
    next_layer: u32,
    pub camera: Camera,

    pub classes: Filter,
    pub clip: ClipBox,
    pub slice: Slice,
    pub front: Front,
    pub compare: Option<Compare>,
    pub colours: Colours,
    /// Ranges follow the data until the user changes them.
    pub auto_elevation: bool,
    pub auto_intensity: bool,
    pub spread: Option<Spread>,
    /// There is a better sample than the one it is from, and when it was made.
    spread_old: bool,
    spread_at: Option<Instant>,

    motion: Motion,
    pub view: Option<View>,
    /// Pixels per point of the window.
    pub density: f64,
    pub amount: Amount,
    pub status: Status,
    /// What the last picture was made of.
    last_work: Work,
    /// This picture follows the last one directly, see `app::Speed`.
    pub follows: bool,

    pub hover: Option<Hit>,
    /// The point that was clicked with the right button.
    pub menu: Option<Hit>,
    hovered_at: Option<DVec2>,
    /// The picture under the cursor has changed.
    hover_stale: bool,
    /// Where the last zoom or turn held the scene.
    gripped: Option<DVec3>,
    pub click: Option<Click>,
    /// Where the last click was, in pixels.
    pub clicked_at: Option<DVec2>,
    /// The drawing ends with the click that is being looked up.
    finish_after: bool,
    /// The place that a drag turns around.
    pub pivot: Option<DVec3>,
    pub pulse: Option<(DVec3, Instant)>,
    /// Coordinates that the user went to.
    pub place: Option<DVec3>,

    pub selected: Option<Selected>,
    /// Points of the measurement or profile that is being drawn.
    pub draft: Vec<DVec3>,
    pub measurements: Vec<Measurement>,
    next_measurement: usize,
    /// The one that was clicked in the list.
    pub measured: Option<usize>,
    pub strip_width: f64,
    pub profile: Option<Profile>,
    pub profile_view: ProfileView,
    profile_filter: Filter,
    profile_changed: Option<Instant>,
    /// The note that is open in the list: its cloud and its number.
    pub note: Option<(u32, String)>,
    pub show_notes: bool,
    pub flight: Option<Flight>,
    /// Clumps in the air, by the number of their cloud, and all of them for the graphics card.
    air: Vec<(u32, Arc<Air>)>,
    air_table: Arc<[u32]>,
}

impl World {
    pub fn new(settings: &Settings) -> Self {
        let camera = Camera::default();
        let nowhere = Aabb::new(DVec3::splat(-1.0), DVec3::splat(1.0));
        let motion = Motion {
            pose: camera.pose,
            parallel: camera.parallel,
            size: DVec2::ZERO,
            changed: Instant::now(),
            moved: false,
            last_frame: Instant::now(),
            slowest: Duration::ZERO,
            follow: 0,
        };
        Self {
            layers: Vec::new(),
            groups: Vec::new(),
            next_layer: 1,
            classes: Filter::default(),
            clip: ClipBox { on: false, inverted: false, area: nowhere },
            slice: Slice { on: false, low: 0.0, high: 0.0 },
            front: Front { on: false, share: 0.5 },
            compare: None,
            colours: Colours {
                mode: Mode::Elevation,
                ramp: settings.ramp,
                reverse: false,
                steps: 0,
                repeat: 1.0,
                elevation: (0.0, 1.0),
                intensity: (0.0, 65_535.0),
                angle: (-30.0, 30.0),
                brightness: 1.0,
            },
            auto_elevation: true,
            auto_intensity: true,
            spread: None,
            spread_old: false,
            spread_at: None,
            motion,
            camera,
            view: None,
            density: 1.0,
            amount: Amount::default(),
            status: Status::Loading,
            last_work: Work::default(),
            follows: false,
            hover: None,
            menu: None,
            hovered_at: None,
            hover_stale: true,
            gripped: None,
            click: None,
            clicked_at: None,
            finish_after: false,
            pivot: None,
            pulse: None,
            place: None,
            selected: None,
            draft: Vec::new(),
            measurements: Vec::new(),
            next_measurement: 1,
            measured: None,
            strip_width: 1.0,
            profile: None,
            profile_view: ProfileView::default(),
            profile_filter: Filter::default(),
            profile_changed: None,
            note: None,
            show_notes: true,
            flight: None,
            air: Vec::new(),
            air_table: air::table(&[]).into(),
        }
    }

    // ------------------------------------------------------------------ clouds

    /// Puts a cloud into the scene. Returns its number.
    /// Shows one more cloud. `group` is the folder or the list that it came with.
    pub fn add(&mut self, ctx: &egui::Context, source: Arc<dyn PointSource>, notes: Notes, uploader: Option<Uploader>, opened_in: Duration, group: Option<Location>) -> u32 {
        let first = self.layers.is_empty();
        let (id, info) = (self.next_layer, source.info().clone());
        self.next_layer += 1;
        // the first colour that no other cloud has
        let mut taken = vec![false; self.layers.len() + 1];
        self.layers.iter().for_each(|l| if let Some(t) = taken.get_mut(l.slot as usize) { *t = true });
        let slot = taken.iter().position(|t| !t).unwrap_or(0) as u32;
        if let Some(g) = &group {
            match self.groups.iter_mut().find(|(l, _)| l == g) {
                Some((_, n)) => *n += 1,
                None => self.groups.push((g.clone(), 1)),
            }
        }
        let mut layer = Layer::new(ctx, id, slot, source, notes, uploader, opened_in);
        layer.group = group;
        self.layers.push(layer);
        let all = self.bounds();
        if first {
            self.camera = Camera::new(all, false);
            self.colours.mode = if info.has_rgb { Mode::Rgb } else { Mode::Elevation };
            self.colours.elevation = (all.min.z, all.max.z);
            self.strip_width = round_step((all.size().truncate().length() / 50.0).min(2.0)).max(0.02);
        }
        // a box or a slice that is switched off starts with everything
        if !self.clip.on {
            self.clip.area = all;
        }
        if !self.slice.on {
            (self.slice.low, self.slice.high) = (all.min.z, all.max.z);
        }
        self.camera.set_bounds(all);
        self.hover_stale = true;
        id
    }

    /// The addresses that bring back all of this. A folder with tiles is one, as long as none of them was taken out.
    pub fn addresses(&self) -> Vec<Location> {
        let whole = |g: &Location| {
            let there = self.layers.iter().filter(|l| l.group.as_ref() == Some(g)).count();
            self.groups.iter().any(|(l, n)| l == g && *n == there)
        };
        let groups: Vec<&Location> = self.groups.iter().map(|g| &g.0).filter(|g| whole(g)).collect();
        let mut all: Vec<Location> = Vec::new();
        for l in &self.layers {
            match l.group.as_ref().filter(|g| groups.contains(g)) {
                Some(g) => if !all.contains(g) { all.push(g.clone()) },
                None => all.push(l.source.info().location.clone()),
            }
        }
        all
    }

    /// Takes a cloud out of the scene. The caller has to look after its notes first.
    pub fn remove(&mut self, id: u32) {
        self.layers.retain(|l| l.id != id);
        if self.selected.as_ref().is_some_and(|s| s.hit.layer == id) {
            self.selected = None;
        }
        self.hover = self.hover.take().filter(|h| h.layer != id);
        self.menu = None;
        self.note = self.note.take().filter(|n| n.0 != id);
        self.compare = self.compare.filter(|c| c.left != id && c.right != id);
        self.click = None;
        self.changed_clouds();
    }

    /// To be called after a cloud was hidden, shown or removed.
    pub fn changed_clouds(&mut self) {
        self.spread = Spread::of(self.visible());
        self.use_spread();
        self.hover_stale = true;
        if !self.layers.is_empty() {
            self.camera.set_bounds(self.bounds());
        }
        if self.colours.mode == Mode::Layer && self.layers.len() < 2 {
            self.colours.mode = if self.layers.iter().any(|l| l.source.info().has_rgb) { Mode::Rgb } else { Mode::Elevation };
        }
    }

    pub fn visible(&self) -> impl Iterator<Item = &Layer> + Clone {
        self.layers.iter().filter(|l| l.visible)
    }

    pub fn layer(&self, id: u32) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == id)
    }

    pub fn layer_mut(&mut self, id: u32) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|l| l.id == id)
    }

    /// The box around all clouds that are shown, or around all if none is.
    pub fn bounds(&self) -> Aabb {
        let any = self.layers.iter().any(|l| l.visible);
        let mut all = Aabb::empty();
        for b in self.layers.iter().filter(|l| l.visible || !any).map(Layer::bounds) {
            all.include(b.min);
            all.include(b.max);
        }
        all
    }

    /// Those of the new clouds that lie so far away from the others that all of them together would be specks, and the box
    /// around the rest.
    pub fn far_away(&self, new: &[u32]) -> (Vec<u32>, Aabb) {
        /// Times the size of the clouds.
        const FAR: f64 = 20.0;
        // if all of them are new, the first one is where the scene is
        let any = self.layers.iter().any(|l| !new.contains(&l.id));
        let first = self.layers.first().map(|l| l.id);
        let (old, new): (Vec<&Layer>, Vec<&Layer>) = self.layers.iter().partition(|l| if any { !new.contains(&l.id) } else { Some(l.id) == first });
        let mut near = Aabb::empty();
        for b in old.into_iter().map(Layer::bounds) {
            near.include(b.min);
            near.include(b.max);
        }
        let mut rest: Vec<(u32, Aabb)> = new.into_iter().map(|l| (l.id, l.bounds())).collect();
        loop {
            let before = rest.len();
            rest.retain(|(_, b)| {
                let far = near.gap(b) > FAR * near.max_extent().max(b.max_extent());
                if !far {
                    near.include(b.min);
                    near.include(b.max);
                }
                far
            });
            // a cloud can be the bridge to another one
            if rest.len() == before {
                return (rest.into_iter().map(|r| r.0).collect(), near);
            }
        }
    }

    pub fn point_count(&self) -> u64 {
        self.layers.iter().map(|l| l.source.info().point_count).sum()
    }

    pub fn drawn_points(&self) -> usize {
        self.visible().map(|l| l.drawn_points).sum()
    }

    /// The camera looks past all clouds that are shown.
    pub fn is_out_of_sight(&self) -> bool {
        self.view.is_some() && self.visible().next().is_some() && self.visible().all(|l| l.selection.nodes.is_empty() && l.selection.pages.is_empty())
    }

    /// Nodes and bytes that were read so far, for all clouds.
    pub fn arrived(&self) -> (usize, u64) {
        self.layers.iter().fold((0, 0), |(n, b), l| (n + l.stream.arrived, b + l.source.bytes_read()))
    }

    pub fn load(&self) -> Load {
        Load {
            points: self.visible().map(|l| l.source.info().point_count).sum(),
            remote: self.layers.iter().any(|l| l.is_far),
            in_memory: self.layers.iter().all(|l| l.source.in_memory()),
        }
    }

    // ------------------------------------------------------------------ what is shown

    /// Scale of the sliders for elevations.
    pub fn heights(&self) -> Scale {
        let b = self.bounds();
        let all = (b.min.z, b.max.z);
        Scale::new(self.spread.as_ref().map_or(all, |s| s.shown), all)
    }

    /// The coordinate system of the cloud that most of the picture shows. Clouds with different ones usually lie far apart.
    pub fn crs(&self) -> Option<&Crs> {
        Some(&self.layers.iter().rev().max_by_key(|l| l.drawn_points)?.source.info().crs)
    }

    pub fn unit(&self) -> &'static str {
        self.crs().map_or("m", |c| c.unit.label())
    }

    /// What is shown, from all filters together.
    pub fn filter(&self) -> Filter {
        Filter {
            classes: self.classes.classes,
            clip: self.clip.on.then_some(Clip { area: self.clip.area, inverted: self.clip.inverted }),
            band: self.slice.on.then_some((self.slice.low, self.slice.high)),
        }
    }

    /// Colour modes that make sense for these clouds.
    pub fn modes(&self) -> Vec<(Mode, &'static str)> {
        let any = |f: &dyn Fn(&Layer) -> bool| self.layers.iter().any(f);
        let mut modes = Mode::ALL.to_vec();
        modes.retain(|(m, _)| match m {
            Mode::Rgb => any(&|l| l.source.info().has_rgb),
            Mode::Elevation => true,
            Mode::Intensity | Mode::Glow => any(&|l| l.source.info().has_intensity),
            Mode::Class => any(&|l| l.source.info().has_class),
            Mode::Returns => any(&|l| l.source.info().has_returns),
            Mode::FlightLine => any(&|l| l.source.info().has_lines && l.sample.as_ref().is_some_and(|s| s.lines > 1)),
            Mode::ScanAngle => any(&|l| l.source.info().has_lines) && self.spread.as_ref().is_some_and(|s| s.angle.1 - s.angle.0 > 1.5),
            Mode::Layer => self.layers.len() > 1,
        });
        modes
    }

    /// A scene can come back with true colours that its files don't have.
    pub fn check_mode(&mut self) {
        if self.colours.mode == Mode::Rgb && !self.layers.iter().any(|l| l.source.info().has_rgb) {
            self.colours.mode = Mode::Elevation;
        }
    }

    fn use_spread(&mut self) {
        let Some(s) = &self.spread else { return };
        if self.auto_elevation {
            self.colours.elevation = s.elevation;
        }
        if self.auto_intensity {
            self.colours.intensity = s.intensity;
        }
        self.colours.angle = s.angle;
    }

    /// Milliseconds that the card needs for each of the pictures that are made now.
    pub fn busy(&self, tuner: &Tuner) -> f64 {
        if self.is_moving() { tuner.whole(self.last_work) } else { 0.0 }
    }

    pub fn is_moving(&self) -> bool {
        self.motion.changed.elapsed() < STILL
    }

    /// Finds out whether the camera has moved. Returns true for the first picture of a movement.
    fn watch(&mut self, ctx: &egui::Context, size: DVec2, tuner: &mut Tuner) -> bool {
        let m = &mut self.motion;
        let moved = m.pose != self.camera.pose || m.size != size || m.parallel != self.camera.parallel;
        let began = moved && m.changed.elapsed() >= STILL;
        let frame = m.last_frame.elapsed();
        m.last_frame = Instant::now();
        // only pictures that follow each other without a pause say something about the speed
        if self.follows {
            m.slowest = m.slowest.max(frame);
        }
        if moved {
            if m.slowest > Duration::ZERO {
                tuner.follow(m.slowest.as_secs_f64() * 1000.0);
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
        began
    }

    /// The view of the camera, with the cut in front.
    fn look_through(&self, size: DVec2) -> View {
        let mut view = self.camera.view(size);
        if self.front.on {
            // in a parallel view the eye is far behind
            view.front = view.depth(self.camera.pose.target) - self.camera.pose.distance * (1.0 - self.front.share);
        }
        view
    }

    /// Chooses the nodes of this frame, asks for the missing ones, and describes the picture.
    pub fn frame(&mut self, ctx: &egui::Context, settings: &Settings, tuner: &mut Tuner, palette: &Arc<[u32]>, size: DVec2, density: f64) -> Scene {
        self.density = density;
        (self.colours.ramp, self.colours.reverse, self.colours.steps) = (settings.ramp, settings.reverse, settings.steps);
        if self.camera.tick() {
            ctx.request_repaint();
        }
        if let Some(f) = &mut self.flight {
            if f.tick(&mut self.camera) {
                ctx.request_repaint();
            }
        }
        let began = self.watch(ctx, size, tuner);
        self.amount = tuner.amount(settings, &self.load());
        let amount = self.amount;
        let moving = self.is_moving();
        let spacing = if moving && settings.smooth { tuner.moving_spacing(settings, amount.spacing, self.last_work, began) } else { amount.spacing };
        let coarse = spacing > amount.spacing;
        if moving {
            // draw it once more in full detail when the camera rests
            ctx.request_repaint_after(STILL + Duration::from_millis(5));
        }

        for l in &mut self.layers {
            if l.begin() {
                self.hover_stale = true;
                self.spread_old |= l.take_sample();
            }
        }
        if self.spread_old {
            // for a thousand tiles this takes a moment, and they come in one after the other
            let pause = if self.layers.len() < 24 || self.spread.is_none() { Duration::ZERO } else { Duration::from_millis(400) };
            let since = self.spread_at.map_or(pause, |t| t.elapsed());
            if since >= pause {
                self.spread = Spread::of(self.visible());
                self.use_spread();
                (self.spread_old, self.spread_at) = (false, Some(Instant::now()));
            } else {
                ctx.request_repaint_after(pause - since);
            }
        }

        let view = self.look_through(size);
        let filter = self.filter();
        self.choose(&view, &Limits { points: amount.points, held: amount.held, spacing, thin: coarse }, &filter);
        let mut parts: Vec<(usize, Part)> = Vec::new();
        for (i, l) in self.layers.iter_mut().enumerate() {
            if l.visible {
                parts.push((i, l.gather(settings.hide_alone, &self.classes)));
            } else {
                l.rest();
            }
        }
        self.share_memory();
        if settings.hide_alone {
            let air: Vec<(u32, Arc<Air>)> = self.layers.iter_mut().filter(|l| l.visible).map(|l| (l.id, l.in_air(ctx))).collect();
            if air.len() != self.air.len() || air.iter().zip(&self.air).any(|(a, b)| a.0 != b.0 || !Arc::ptr_eq(&a.1, &b.1)) {
                (self.air_table, self.air) = (air::table(&air).into(), air);
            }
        }
        self.status = if self.visible().any(Layer::is_loading) {
            Status::Loading
        } else if coarse {
            Status::Moving
        } else if self.visible().any(|l| l.selection.cut) {
            Status::Limited
        } else {
            Status::Full
        };

        let scene = self.scene(&view, settings, tuner, density, palette, &parts, !moving, self.status != Status::Full);
        self.last_work = scene.work();
        self.view = Some(view);
        scene
    }

    fn choose(&mut self, view: &View, limits: &Limits, filter: &Filter) {
        let shown: Vec<usize> = (0..self.layers.len()).filter(|&i| self.layers[i].visible).collect();
        let chosen = {
            let trees: Vec<_> = shown.iter().map(|&i| self.layers[i].source.tree()).collect();
            let parts: Vec<lod::Part> = shown
                .iter()
                .zip(&trees)
                .map(|(&i, tree)| {
                    let l = &self.layers[i];
                    lod::Part { tree, info: l.source.info(), known: Box::new(|k: &VoxelKey| l.stream.peek(k).map(|l| lod::Read::new(&l.node))), dense: l.dense() }
                })
                .collect();
            lod::select(&parts, view, limits, filter)
        };
        for (i, s) in shown.into_iter().zip(chosen) {
            self.layers[i].selection = s;
        }
    }

    /// Every cloud keeps what is drawn of it. The room that is left is shared the same way.
    fn share_memory(&mut self) {
        const POINT: usize = 18;
        let need: Vec<usize> = self.layers.iter().map(|l| l.selection.points * POINT).collect();
        let all: usize = need.iter().sum();
        let left = self.amount.memory.saturating_sub(all) as f64;
        for (l, n) in self.layers.iter_mut().zip(need) {
            let share = (n + 1) as f64 / (all + 1) as f64;
            l.stream.trim(n + (left * share) as usize);
        }
    }

    /// Bits 2 and 3 of the flags of a node: the side of the line between two compared clouds.
    fn side(&self, id: u32) -> u32 {
        match self.compare {
            Some(c) if c.left == id => 1,
            Some(c) if c.right == id => 2,
            _ => 0,
        }
    }

    /// `thinned` if the cloud has more points for this picture than are drawn: in a movement, while loading, or at the limit.
    #[allow(clippy::too_many_arguments)]
    fn scene(&self, view: &View, settings: &Settings, tuner: &Tuner, density: f64, palette: &Arc<[u32]>, parts: &[(usize, Part)], still: bool, thinned: bool) -> Scene {
        // where points are drawn larger than this many pixels, they are bent
        const LARGE: f64 = 4.5;
        let fixed = settings.size * density;
        // the small gaps between dots are closed afterwards
        let dots = if still || !settings.close_gaps { DOTS } else { DOTS_MOVING };
        // points that fill in for others are not smaller than usual, see `size_of` in the shader
        let least = if thinned { 1.0 } else { 0.0 };
        let dense = match (settings.adaptive, fixed < 1.6) {
            (true, _) => dots / settings.fill.max(least),
            (false, true) => if thinned { dots } else { f64::INFINITY },
            (false, false) => 0.0,
        };
        // points that were made smaller than usual are farther apart for their size
        let reach = if settings.adaptive { (1.0 / settings.fill).clamp(1.0, 1.7) } else { 1.0 };
        let mut table: Vec<FrameNode> = Vec::new();
        let mut nodes: Vec<Option<Arc<GpuNode>>> = Vec::new();
        let mut draws: Vec<(f64, u32, Style)> = Vec::new();
        for (i, part) in parts {
            let l = &self.layers[*i];
            let flags = self.side(l.id) << 2 | (l.slot % 16) << 16;
            let air = self.air.iter().find(|a| a.0 == l.id).map_or(air::NONE, |a| a.1.place(l.id));
            for (key, dots) in lod::table(&part.nodes, view, flags, air, dense, &mut table) {
                let gpu: Option<&Arc<GpuNode>> = part.gpu.get(&key);
                if gpu.is_some() {
                    let n = &part.nodes[&key];
                    let nearest = view.nearest_depth(&Aabb::cube(n.origin, n.size));
                    let closed = (n.gap * n.thinned()) as f64 * view.pixels_per_metre(nearest) * 1.8;
                    let px = if settings.adaptive { closed * settings.fill.max(least) } else { fixed.max(closed * least) };
                    let style = if dots {
                        Style::Dots
                    } else if settings.round && px > LARGE * density {
                        Style::Bent
                    } else {
                        Style::Flat
                    };
                    draws.push((nearest, nodes.len() as u32, style));
                }
                nodes.push(gpu.cloned());
            }
        }
        draws.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let distance = self.camera.pose.distance;
        // how much depth is as long as a pixel is wide
        let pixel = if view.parallel { 1.0 / (view.scale * (view.far - view.near)) } else { 1.0 / view.scale };
        let parallel = view.parallel as u32 as f32;
        let far = if view.parallel { view.far as f32 } else { 0.0 };
        Scene {
            uniforms: self.uniforms(view, settings, density, thinned, &self.filter()),
            gaps: GapUniforms {
                // only gaps that are smaller than the points around them, so small points stay small
                params: [settings.close_gaps as u32 as f32, parallel, (LARGEST * density) as f32, pixel as f32],
                depth: [view.near as f32, far, distance as f32, reach as f32],
            },
            light: self.light(view, settings, density),
            palette: palette.clone(),
            order: draws.into_iter().map(|(_, slot, style)| (slot, style)).collect(),
            table,
            nodes,
            air: self.air_table.clone(),
            size: [view.size.x as u32, view.size.y as u32],
            pace: tuner.pace(),
            still,
        }
    }

    fn uniforms(&self, view: &View, settings: &Settings, density: f64, thinned: bool, filter: &Filter) -> SceneUniforms {
        let o = view.origin;
        let vec = |p: DVec3, w: bool| (p - o).as_vec3().extend(w as u32 as f32).to_array();
        let clip = filter.clip.unwrap_or(Clip { area: self.clip.area, inverted: false });
        let (low, high) = filter.band.map_or((f32::MIN, f32::MAX), |(a, b)| ((a - o.z) as f32, (b - o.z) as f32));
        let c = &self.colours;
        let mut class_mask = [[0; 4]; 2];
        filter.classes.iter().enumerate().for_each(|(i, m)| class_mask[i / 4][i % 4] = *m);
        // the shader has bytes for the angle
        let angle = |v: f64| ((v + 90.0) / 180.0) as f32;
        let line = self.compare.map_or(0.0, |c| c.at * 2.0 - 1.0);
        SceneUniforms {
            view_proj: view.matrix().to_cols_array_2d(),
            viewport: [view.size.x as f32, view.size.y as f32, (LONELY * density) as f32, (LARGEST * density) as f32],
            style: [view.scale as f32, settings.fill as f32, c.brightness, (settings.size * density) as f32],
            flags: [c.mode as u32, settings.adaptive as u32 | (thinned as u32) << 1, settings.round as u32, settings.hide_alone as u32],
            range: [(c.elevation.0 - o.z) as f32, (c.elevation.1 - o.z) as f32, c.intensity.0 as f32, c.intensity.1 as f32],
            clip_min: vec(clip.area.min, filter.clip.is_some()),
            clip_max: vec(clip.area.max, clip.inverted),
            band: [
                low,
                high,
                if view.parallel { ((view.far - view.near) as f32).recip() } else { 0.0 },
                if view.parallel { (view.front - view.near) as f32 } else { view.front as f32 },
            ],
            class_mask,
            more: [line as f32, c.repeat as f32, angle(c.angle.0), angle(c.angle.1)],
        }
    }

    fn light(&self, view: &View, settings: &Settings, density: f64) -> LightUniforms {
        let pose = &self.camera.pose;
        let strength = if settings.shading { settings.shading_strength * 9.0 } else { 0.0 };
        // The light comes from the upper left, as on maps. Seen from the side it comes from behind the viewer, so that
        // walls are not in the shade.
        let ahead = DVec3::new(-pose.yaw.cos(), -pose.yaw.sin(), 0.0);
        let steep = ((pose.pitch - 0.7) / 0.75).clamp(0.0, 1.0);
        let sun = (view.right * -0.5 + ahead * (-0.35 + 0.85 * steep * steep * (3.0 - 2.0 * steep)) + DVec3::Z * 0.707).normalize();
        let interval = if settings.contours { self.contour_interval(settings, view, density) } else { 0.0 };
        let turn = if interval > 0.0 { interval * 5.0 } else { 1.0 };
        let (top, bottom) = backdrop(settings);
        let rgba = |c: egui::Color32| c.to_normalized_gamma_f32();
        LightUniforms {
            params: [strength as f32, (1.4 * density).max(1.0) as f32, view.parallel as u32 as f32, pose.distance as f32],
            depth: [
                view.near as f32,
                if view.parallel { view.far as f32 } else { 0.0 },
                (1.0 / view.scale) as f32,
                if settings.relief { settings.relief_strength as f32 } else { 0.0 },
            ],
            sun: [sun.dot(view.right) as f32, sun.dot(view.up) as f32, -sun.dot(view.forward) as f32, 0.0],
            // the lines only need the rest of the height, which keeps its digits
            rise: [view.right.z as f32, view.up.z as f32, view.forward.z as f32, view.eye.z.rem_euclid(turn) as f32],
            lines: [interval as f32, (1.1 * density) as f32, 0.75, 0.0],
            top: rgba(top),
            bottom: rgba(bottom),
        }
    }

    /// The distance between contour lines that fits the scale, unless the user has chosen one.
    fn contour_interval(&self, settings: &Settings, view: &View, density: f64) -> f64 {
        if settings.contour_interval > 0.0 {
            return settings.contour_interval;
        }
        let metres = density / view.pixels_per_metre(view.depth(self.camera.pose.target));
        let heights = self.spread.as_ref().map_or(1.0, |s| s.shown.1 - s.shown.0);
        // about 35 points apart on a gentle slope, and neither crowded nor only one or two of them
        round_step((metres * 4.0).max(heights / 150.0).min(heights / 5.0)).max(1e-3)
    }

    /// The distance between contour lines, for the display.
    pub fn contours(&self, settings: &Settings) -> Option<f64> {
        let view = self.view.as_ref().filter(|_| settings.contours)?;
        Some(self.contour_interval(settings, view, self.density))
    }

    /// The description of a still picture of another size: what is on the screen, with more pixels.
    pub fn picture(&self, settings: &Settings, tuner: &Tuner, palette: &Arc<[u32]>, scale: f64) -> Option<(Scene, View)> {
        let now = self.view.as_ref()?;
        let view = self.look_through((now.size * scale).round());
        let parts: Vec<(usize, Part)> = self.layers.iter().enumerate().filter(|(_, l)| l.visible).map(|(i, l)| (i, l.again(&self.classes))).collect();
        let scene = self.scene(&view, settings, tuner, self.density * scale, palette, &parts, true, scale > 1.0 || self.status != Status::Full);
        Some((scene, view))
    }

    // ------------------------------------------------------------------ picking

    fn pick_in(&self, view: &View, pixel: DVec2, hide_alone: bool) -> Option<Hit> {
        self.look_for(view, pixel, hide_alone, pick)
    }

    /// Looks for something in the nodes of the picture.
    fn look_for<T>(&self, view: &View, pixel: DVec2, hide_alone: bool, how: impl Fn(&[(u32, Arc<DecodedNode>)], &View, DVec2, f64, &Filter, Hidden) -> T) -> T {
        // without the cloud on the other side of the dividing line
        let half = match (self.compare, &self.view) {
            (Some(c), Some(v)) => if pixel.x > c.at * v.size.x { 2 } else { 1 },
            _ => 0,
        };
        let mut nodes = Vec::new();
        let mut layers: Vec<&Layer> = Vec::new();
        for l in self.visible().filter(|l| half == 0 || self.side(l.id) == 0 || self.side(l.id) == half) {
            nodes.extend(l.pick_nodes().map(|n| (l.id, n)));
            layers.resize(nodes.len(), l);
        }
        let hidden = |at: usize, p| hide_alone && layers[at].is_alone(&nodes[at].1, p);
        how(&nodes, view, pixel, REACH * self.density, &self.filter(), &hidden)
    }

    /// The place to zoom to and to turn around: the point under the cursor, or else a place as far away as the points
    /// next to it. With another depth, zooming would end behind the surface.
    pub fn grip(&mut self, pixel: DVec2, hide_alone: bool) -> DVec3 {
        let Some(view) = self.view.clone() else { return self.camera.pose.target };
        if let Some(h) = self.pick_in(&view, pixel, hide_alone) {
            self.gripped = Some(h.pos);
            return h.pos;
        }
        // the picture may have become coarser there since the wheel has begun to turn
        let same = |p: &DVec3| view.project(*p).is_some_and(|(px, _)| px.distance(pixel) < 2.0 * self.density);
        if let Some(p) = self.gripped.filter(same) {
            return p;
        }
        let (start, ray) = view.ray(pixel);
        let depth = self.look_for(&view, pixel, hide_alone, depth_near).unwrap_or_else(|| view.depth(self.camera.pose.target));
        start + ray * depth
    }

    fn around(&self, view: &View, hit: &Hit) -> Vec<VoxelKey> {
        let radius = 1.5 * REACH * self.density / view.pixels_per_metre(hit.depth);
        self.layer(hit.layer).map_or_else(Vec::new, |l| l.around(hit.pos, radius, FOCUS_NODES))
    }

    /// Asks for the finest nodes of one cloud, for a pick.
    fn focus_on(&mut self, layer: u32, nodes: Vec<VoxelKey>) {
        for l in &mut self.layers {
            l.focus = if l.id == layer { nodes.clone() } else { Vec::new() };
        }
    }

    /// Finds the point under the cursor. `full` reads the finest nodes there first.
    pub fn update_hover(&mut self, pixel: Option<DVec2>, full: bool, hide_alone: bool) {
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
            (Some(px), Some(view)) => self.pick_in(view, px, hide_alone),
            _ => None,
        };
        if self.click.is_none() {
            let (layer, nodes) = match (&self.hover, &self.view) {
                (Some(h), Some(v)) if full => (h.layer, self.around(v, h)),
                _ => (0, Vec::new()),
            };
            self.focus_on(layer, nodes);
        }
    }

    pub fn pick_at(&self, pixel: DVec2, hide_alone: bool) -> Option<Hit> {
        self.pick_in(self.view.as_ref()?, pixel, hide_alone)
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
        let Some(hit) = self.pick_in(&c.view, c.pixel, shell.settings.hide_alone) else {
            if c.tool == Tool::Navigate {
                self.selected = None;
            } else {
                shell.say("There is no point here.");
            }
            self.click = None;
            self.finish_after = false;
            return;
        };
        let Some(layer) = self.layer(hit.layer) else { return };
        let patience = if layer.source.info().location.is_url() { 8 } else { 3 };
        let need = if shell.settings.full_density { self.around(&c.view, &hit) } else { Vec::new() };
        let missing = need.iter().any(|k| layer.stream.peek(k).is_none() && !layer.stream.has_failed(k) && layer.has_points(k));
        if missing && c.since.elapsed() < Duration::from_secs(patience) {
            self.focus_on(hit.layer, need);
            ctx.request_repaint_after(Duration::from_millis(60));
            return;
        }
        let tool = c.tool;
        self.click = None;
        self.act(ctx, shell, tool, hit);
        if std::mem::take(&mut self.finish_after) {
            self.finish(ctx, shell);
        }
    }

    fn act(&mut self, ctx: &egui::Context, shell: &mut Shell, tool: Tool, hit: Hit) {
        let at = hit.tidy();
        match tool {
            Tool::Navigate => self.select(ctx, hit),
            Tool::Note => self.add_note(shell, hit.layer, at),
            Tool::Measure(shape) => {
                if self.draft.last() == Some(&at) {
                    // the second click of a double click
                    if shape.takes() < usize::MAX {
                        shell.say("That is the same point. Choose another one.");
                    }
                    return;
                }
                self.draft.push(at);
                if self.draft.len() >= shape.takes() {
                    self.finish(ctx, shell);
                }
            }
            Tool::Profile => {
                if self.draft.last() == Some(&at) {
                    shell.say("That is the same point. Choose another one.");
                    return;
                }
                self.draft.push(at);
                if self.draft.len() == 2 {
                    self.finish(ctx, shell);
                }
            }
        }
    }

    /// Adds a note to a cloud and opens it to be written.
    pub fn add_note(&mut self, shell: &mut Shell, layer: u32, at: DVec3) {
        let Some(l) = self.layer_mut(layer) else { return };
        let id = l.notes.next_id();
        l.notes.add(Note::new(id.clone(), at));
        self.note = Some((layer, id));
        self.show_notes = true;
        shell.tool = Tool::Navigate;
        shell.open = Some(Card::Notes);
        shell.focus_title = true;
    }

    /// Shows a slice around a height, as thick as the last one.
    pub fn slice_at(&mut self, z: f64) {
        let b = self.bounds();
        let shown = self.spread.as_ref().map_or(b.max.z - b.min.z, |s| s.shown.1 - s.shown.0);
        let thick = self.slice.high - self.slice.low;
        let thick = if self.slice.on && thick < shown * 0.5 { thick } else { round_step(shown / 12.0) };
        self.slice = Slice { on: true, low: z - thick * 0.5, high: z + thick * 0.5 };
    }

    /// False if the points make no such shape.
    pub fn add_measurement(&mut self, shape: Shape, points: Vec<DVec3>) -> bool {
        let m = Measurement::new(self.next_measurement, shape, points);
        if m.points.len() < shape.needs() || shape == Shape::Circle && m.circle().is_none() {
            return false;
        }
        self.next_measurement += 1;
        self.measured = Some(m.id);
        self.measurements.push(m);
        true
    }

    /// Completes what is being drawn.
    pub fn finish(&mut self, ctx: &egui::Context, shell: &mut Shell) {
        if self.click.is_some() {
            self.finish_after = true;
            return;
        }
        match shell.tool {
            Tool::Measure(shape) if self.draft.len() >= shape.needs() => {
                let points = std::mem::take(&mut self.draft);
                if !self.add_measurement(shape, points) {
                    shell.say("These three points are in a line. Choose points around the pipe or tank.");
                }
            }
            Tool::Measure(shape) if !self.draft.is_empty() => {
                shell.say(if shape.needs() == 3 { "It needs at least three points." } else { "It needs at least two points." })
            }
            Tool::Profile if self.draft.len() >= 2 => {
                let line = std::mem::take(&mut self.draft);
                self.start_profile(ctx, Strip { line, width: self.strip_width });
                self.profile_view.open = true;
                cards::choose(shell, self, Tool::Navigate);
            }
            _ => {}
        }
    }

    /// Takes back the last point of a drawing.
    pub fn step_back(&mut self) -> bool {
        self.draft.pop().is_some()
    }

    pub fn select(&mut self, ctx: &egui::Context, hit: Hit) {
        let Some(l) = self.layer(hit.layer) else { return };
        let (send, waiting) = channel();
        let (source, node, point, repaint) = (l.source.clone(), hit.node.clone(), hit.point, ctx.clone());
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
        for l in &mut self.layers {
            if let Some(e) = l.stream.error.take() {
                shell.warn(format!("Some points could not be read: {e}"));
            }
            if let Some(after) = l.notes.tick() {
                ctx.request_repaint_after(after);
            }
            if let Some(m) = l.notes.message.take() {
                shell.note_for_long(m);
            }
        }
        // a profile follows the filters and the clouds, a moment after they have changed
        let Some(profile) = &self.profile else { return };
        let wanted = Strip { width: self.strip_width, ..profile.strip.clone() };
        let slots: Vec<u32> = self.visible().map(|l| l.slot).collect();
        let same = slots.iter().eq(profile.clouds.iter().map(|c| &c.slot));
        if wanted == profile.strip && self.profile_filter == self.filter() && same {
            self.profile_changed = None;
            return;
        }
        let since = *self.profile_changed.get_or_insert_with(Instant::now);
        let calm = !ctx.input(|i| i.pointer.any_down());
        if calm && since.elapsed() > Duration::from_millis(200) {
            self.start_profile(ctx, wanted);
        } else {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }

    pub fn start_profile(&mut self, ctx: &egui::Context, strip: Strip) {
        let filter = self.filter();
        let clouds: Vec<Through> = self.visible().map(|l| Through { source: l.source.clone(), slot: l.slot }).collect();
        let loaded: Vec<NodeMap<Arc<DecodedNode>>> = self.visible().map(|l| l.pick_nodes().map(|n| (n.key, n)).collect()).collect();
        let repaint = ctx.clone();
        self.profile_filter = filter;
        self.profile_changed = None;
        self.profile = Some(Profile::start(
            clouds,
            strip,
            filter,
            Box::new(move |cloud, k| loaded.get(cloud)?.get(k).cloned()),
            Box::new(move || repaint.request_repaint()),
        ));
    }

    pub fn clear_profile(&mut self) {
        self.profile = None;
        self.profile_view.close();
    }

    /// Steps back: first a started drawing, then a flight, then a choice.
    pub fn escape(&mut self) -> bool {
        if self.click.take().is_some() || !std::mem::take(&mut self.draft).is_empty() {
            self.finish_after = false;
            return true;
        }
        self.flight.take().is_some() || self.selected.take().is_some()
    }

    // ------------------------------------------------------------------ camera

    fn room(&self) -> DVec2 {
        room(self.view.as_ref().map_or(DVec2::new(1280.0, 800.0), |v| v.size / self.density))
    }

    pub fn fit(&mut self) {
        self.flight = None;
        let room = self.room();
        self.camera.set_bounds(self.bounds());
        self.camera.fit(room, true);
    }

    pub fn look(&mut self, preset: Preset) {
        self.flight = None;
        let room = self.room();
        self.camera.look(preset, room, true);
    }

    /// Shows one of the clouds as a whole.
    pub fn go_to_layer(&mut self, id: u32) {
        let Some(b) = self.layer(id).map(Layer::bounds) else { return };
        self.show_box(b);
    }

    /// Flies to a view that shows a box from the present direction.
    pub fn show_box(&mut self, b: Aabb) {
        self.flight = None;
        let room = self.room();
        self.camera.fit_box(b, room, true);
    }

    /// Flies to a note: to its stored view, or to one that shows its place well.
    pub fn go_to_note(&mut self, layer: u32, id: &str) {
        let Some(n) = self.layer(layer).and_then(|l| l.notes.get(id)) else { return };
        let (pose, parallel) = match &n.view {
            Some(v) => pose_of(v),
            None => {
                let size = n.bounds().max_extent().max(4.0);
                let (yaw, pitch) = Preset::Oblique.angles();
                let pose = Pose { target: n.center(), distance: size * 3.5, yaw, pitch };
                (pose, self.camera.parallel)
            }
        };
        self.flight = None;
        self.camera.parallel = parallel;
        self.camera.go(pose, true);
    }

    /// Stores the current view with a note.
    pub fn keep_view(&mut self, layer: u32, id: &str) {
        let v = saved_view(&self.camera);
        let Some(l) = self.layer_mut(layer) else { return };
        if let Some(n) = l.notes.list.iter_mut().find(|n| n.id == id) {
            n.view = Some(v);
            n.updated = crate::notes::now();
            l.notes.touch();
        }
    }

    pub fn look_at(&mut self, place: DVec3) {
        let pose = Pose { target: place, ..self.camera.pose };
        self.camera.go(pose, true);
        self.pulse = Some((place, Instant::now()));
    }

    /// Flies to a place on the map, near enough to see what is there, and marks it.
    pub fn go_to_place(&mut self, x: f64, y: f64, z: Option<f64>) {
        let z = z.or_else(|| self.height_at(DVec2::new(x, y))).unwrap_or(self.camera.pose.target.z);
        let size = self.bounds().max_extent();
        let apart = self.visible().map(Layer::typical).fold(f64::INFINITY, f64::min);
        let near = if apart.is_finite() { (apart * 300.0).clamp(size / 200.0, size / 4.0) } else { size / 20.0 };
        let place = DVec3::new(x, y, z);
        self.flight = None;
        self.camera.go(Pose { target: place, distance: self.camera.pose.distance.min(near), ..self.camera.pose }, true);
        self.place = Some(place);
    }

    /// The height at a place on the map: the middle one of the nearest points that are in memory, so that a bird above it
    /// doesn't count.
    fn height_at(&self, at: DVec2) -> Option<f64> {
        const FEW: usize = 15;
        let mut near: Vec<(f64, f64)> = Vec::new();
        let nearest = |all: &mut Vec<(f64, f64)>| {
            if all.len() > FEW {
                all.select_nth_unstable_by(FEW, |a, b| a.0.total_cmp(&b.0));
                all.truncate(FEW);
            }
        };
        for n in self.visible().flat_map(Layer::pick_nodes) {
            let room = DVec2::splat(n.size * 0.02);
            if (at - room).cmpgt(n.bounds.max.truncate()).any() || (at + room).cmplt(n.bounds.min.truncate()).any() {
                continue;
            }
            for part in n.points.chunks(4096) {
                near.extend(part.iter().map(|p| n.world(*p)).map(|w| (w.truncate().distance_squared(at), w.z)));
                nearest(&mut near);
            }
        }
        near.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
        near.get(near.len() / 2).map(|p| p.1)
    }

    /// Starts to travel along a line.
    pub fn fly_along(&mut self, line: Vec<DVec3>) {
        self.flight = Flight::new(line, &mut self.camera);
    }
}

/// Colours at the top and at the bottom of the background.
pub fn backdrop(settings: &Settings) -> (egui::Color32, egui::Color32) {
    use egui::Color32;
    let c = Color32::from_rgb;
    let dark = settings.theme == crate::theme::Theme::Dark;
    match settings.backdrop {
        Backdrop::Window if dark => (c(0x0A, 0x13, 0x18), c(0x0A, 0x13, 0x18)),
        Backdrop::Window => (c(0xF3, 0xF6, 0xF8), c(0xF3, 0xF6, 0xF8)),
        Backdrop::Studio if dark => (c(0x05, 0x0B, 0x12), c(0x23, 0x34, 0x42)),
        Backdrop::Studio => (c(0xFF, 0xFF, 0xFF), c(0xC9, 0xD5, 0xDE)),
        Backdrop::Sky => (c(0x2F, 0x5D, 0x8C), c(0xD6, 0xE4, 0xEC)),
        Backdrop::Black => (Color32::BLACK, Color32::BLACK),
        Backdrop::White => (Color32::WHITE, Color32::WHITE),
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
    use crate::source::{open_path, Progress};

    /// A square of 30 x 30 points, 10 m wide, as a text file.
    fn square(name: &str, x: f64, y: f64) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("pcv_world_{}_{name}.xyz", std::process::id()));
        let text: String = (0..900).map(|i| format!("{} {} {}\n", x + (i % 30) as f64 / 2.9, y + (i / 30) as f64 / 2.9, 5.0 + (i % 7) as f64 * 0.1)).collect();
        std::fs::write(&p, text).unwrap();
        p
    }

    fn scene(files: &[std::path::PathBuf]) -> World {
        let mut w = World::new(&Settings::default());
        for f in files {
            let source = open_path(f, &Progress::default()).unwrap();
            let notes = Notes::open(&source.info().location, &source.info().display_name);
            w.add(&egui::Context::default(), source, notes, None, Duration::ZERO, None);
        }
        w
    }

    #[test]
    fn clouds_far_away_are_found() {
        // the third one is a bridge to the fourth
        let files = [square("a", 0.0, 0.0), square("far", 1e6, 0.0), square("next", 150.0, 0.0), square("behind", 300.0, 0.0)];
        let w = scene(&files);
        let ids: Vec<u32> = w.layers.iter().map(|l| l.id).collect();
        let (far, near) = w.far_away(&ids[1..]);
        assert_eq!(far, [ids[1]]);
        assert!((near.max.x - 310.0).abs() < 0.1 && near.min.x.abs() < 0.1, "{near:?}");
        // seen from the one that is far away, it is the others
        assert_eq!(w.far_away(&[ids[0], ids[2], ids[3]]).0, [ids[0], ids[2], ids[3]]);
        // the first one is where the scene is if all are new
        assert_eq!(w.far_away(&ids).0, [ids[1]]);
        files.iter().for_each(|f| std::fs::remove_file(f).unwrap());
    }

    #[test]
    fn a_folder_with_tiles_stays_one_address() {
        let files = [square("t1", 0.0, 0.0), square("t2", 20.0, 0.0), square("t3", 40.0, 0.0), square("own", 60.0, 0.0)];
        let folder = Location::parse("/data/tiles");
        let mut w = World::new(&Settings::default());
        let mut ids = Vec::new();
        for (i, f) in files.iter().enumerate() {
            let source = open_path(f, &Progress::default()).unwrap();
            let notes = Notes::open(&source.info().location, &source.info().display_name);
            let group = (i < 3).then(|| folder.clone());
            ids.push(w.add(&egui::Context::default(), source, notes, None, Duration::ZERO, group));
        }
        let own = |i: usize| Location::File(files[i].clone());
        assert_eq!(w.addresses(), [folder, own(3)]);
        // without one of them, the others are kept by their own names
        w.remove(ids[1]);
        assert_eq!(w.addresses(), [own(0), own(2), own(3)]);
        files.iter().for_each(|f| std::fs::remove_file(f).unwrap());
    }

    #[test]
    fn clouds_come_and_go() {
        let files = [square("one", 0.0, 0.0), square("two", 20.0, 0.0), square("three", 40.0, 0.0)];
        let mut w = scene(&files);
        let ids: Vec<u32> = w.layers.iter().map(|l| l.id).collect();
        assert_eq!((w.point_count(), w.bounds().size().x.round()), (2700, 50.0));
        w.layers[2].visible = false;
        w.changed_clouds();
        assert_eq!(w.bounds().size().x.round(), 30.0);
        w.compare = Some(Compare { left: ids[0], right: ids[1], at: 0.5 });
        w.colours.mode = Mode::Layer;
        w.remove(ids[2]);
        assert!(w.compare.is_some() && w.colours.mode == Mode::Layer);
        // with one cloud left there is nothing to compare, and nothing to tell apart
        w.remove(ids[0]);
        assert!(w.compare.is_none() && w.colours.mode == Mode::Elevation);
        // the colour of a cloud that is gone is free again
        let source = open_path(&files[0], &Progress::default()).unwrap();
        let notes = Notes::open(&source.info().location, &source.info().display_name);
        let id = w.add(&egui::Context::default(), source, notes, None, Duration::ZERO, None);
        assert!(!ids.contains(&id));
        let mut slots: Vec<u32> = w.layers.iter().map(|l| l.slot).collect();
        slots.sort_unstable();
        assert_eq!(slots, [0, 1]);
        files.iter().for_each(|f| std::fs::remove_file(f).unwrap());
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
