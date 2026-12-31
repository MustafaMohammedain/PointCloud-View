//! The window: top bar, messages and dialogs, and what happens between an address and an open scene.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, Key, Layout, Margin, Modifiers, Rect, Sense, StrokeKind, Ui};
use eframe::egui_wgpu::wgpu;

use crate::camera::{room, Preset};
use crate::cards::{self, Card};
use crate::colour::{Colours, Ramp};
use crate::icons::Icon;
use crate::layer::Layer;
use crate::notes::{Note, Notes};
use crate::octree::Aabb;
use crate::renderer::{Copied, Renderer, Report};
use crate::resume::Left;
use crate::settings::{self, Detail, Scene, Settings};
use crate::source::cost::{Cost, Slow};
use crate::source::location::Location;
use crate::source::many::Tile;
use crate::source::{self, PointSource, Progress};
use crate::start::StartPage;
use crate::stream::in_parallel;
use crate::theme::{self, light, medium, regular, semibold, stroke, Palette};
use crate::tools::{Measurement, Shape};
use crate::tuner::{Machine, Tuner};
use crate::widgets::{self, Button, Kind};
use crate::update::{self, Updater};
use crate::world::{Status, Tool, World};
use crate::{about, panels, picture, preview, profile_view, system, text, view3d};

pub const NAME: &str = "PointCloud View";

/// What a part of the window wants from the whole.
pub enum Wish {
    /// Ask for clouds: entry of `open_menu`, and whether they take the place of the scene.
    Ask(usize, bool),
    Open(Scene),
    Remove(u32),
    /// Leave the start page.
    Back,
    CloseScene,
    Forget(usize),
    About,
}

pub enum ToastAction {
    RestoreNote(u32, usize, Box<Note>),
    RestoreMeasurements(Vec<Measurement>),
    About,
}

#[derive(Copy, Clone, PartialEq)]
enum Tone {
    Plain,
    Bad,
}

struct Toast {
    text: String,
    tone: Tone,
    until: Instant,
    action: Option<(&'static str, ToastAction)>,
}

/// How long pictures take that follow each other directly.
#[derive(Default)]
pub struct Speed {
    last: Option<Instant>,
    times: Vec<f32>,
    fresh: Option<Instant>,
    /// When the last picture was ready, it was clear already that another one has to follow. Without that, the time until
    /// the next one is only the time until something happens, for example until a node has been read.
    goes_on: bool,
}

impl Speed {
    /// `follows` is true if this picture belongs to the same movement as the last one.
    fn frame(&mut self, follows: bool) {
        let now = Instant::now();
        if let Some(d) = self.last.map(|l| now - l).filter(|_| follows) {
            if self.times.len() >= 160 {
                self.times.remove(0);
            }
            self.times.push(d.as_secs_f32() * 1000.0);
            self.fresh = Some(now);
        }
        self.last = Some(now);
    }

    /// Pictures per second, if something has moved a moment ago.
    pub fn rate(&self) -> Option<f32> {
        self.fresh.filter(|f| f.elapsed() < Duration::from_secs(2))?;
        let last = &self.times[self.times.len().saturating_sub(20)..];
        (last.len() > 3).then(|| 1000.0 * last.len() as f32 / last.iter().sum::<f32>().max(0.1))
    }

    pub fn history(&self) -> &[f32] {
        &self.times
    }
}

/// Keeps the beat of the screen.
///
/// Without it, pictures are made until the graphics driver has no room for another one, and then it makes the program wait.
/// Some drivers let it wait for several pictures and take the next ones all at once: on average there are 60 per second, but
/// they come in threes, and a movement is as jerky as with 20.
struct Beat {
    /// Start of the last picture.
    last: Option<Instant>,
    /// Refreshes of the screen that each picture gets.
    each: u32,
    /// Pictures that needed longer than that lately. The older they are, the less they count.
    late: f64,
    /// Pictures in a row that would have been ready one refresh earlier.
    early: u32,
}

impl Default for Beat {
    fn default() -> Self {
        Self { last: None, each: 1, late: 0.0, early: 0 }
    }
}

impl Beat {
    /// To be called before a picture is made. `busy` is how long the card needs for one, and `follows` tells whether this
    /// one follows the last one directly. Returns the time between two pictures of the screen.
    fn wait(&mut self, busy: Duration, follows: bool) -> Option<Duration> {
        let refresh = system::next_refresh();
        if let Some((last, (next, period))) = self.last.zip(refresh) {
            let since = last.elapsed();
            // the program has its own work with a picture, and on a fast screen that can be more than the card has
            let need = if follows { busy.max(since) } else { busy };
            self.adapt(need.as_secs_f64() / period.as_secs_f64());
            std::thread::sleep(Self::pause(since, next, period, self.each));
        }
        self.last = Some(Instant::now());
        refresh.map(|r| r.1)
    }

    /// Chooses how many refreshes a picture gets, if the last one needed `need` of them.
    ///
    /// All of them get the same number. At 165 Hz, one that takes 12 ms, then one of 18 ms and one of 12 ms again looks worse
    /// than if each took 18 ms. So it changes only if it has to, and goes back only if there is time to spare for a while.
    fn adapt(&mut self, need: f64) {
        const MOST: u32 = 4;
        const CALM: u32 = 60;
        // a little has to be left, or the picture misses the refresh
        let wanted = ((need / 0.95).ceil().max(1.0) as u32).min(MOST);
        self.late = self.late * 0.9 + (wanted > self.each) as u32 as f64;
        if self.late > 1.5 {
            (self.each, self.late, self.early) = (wanted.max(self.each + 1).min(MOST), 0.0, 0);
        }
        self.early = if need < (self.each - 1) as f64 * 0.8 { self.early + 1 } else { 0 };
        if self.early >= CALM {
            (self.each, self.late, self.early) = (self.each - 1, 0.0, 0);
        }
    }

    /// How long to wait, if the last picture was begun this time ago and each gets this many refreshes.
    fn pause(since: Duration, next: Duration, period: Duration, each: u32) -> Duration {
        let least = period.mul_f64(each as f64 - 0.5);
        if since >= least {
            return Duration::ZERO;
        }
        let mut pause = next;
        while since + pause < least {
            pause += period;
        }
        pause
    }
}

/// How fast nodes come from the drive or the server.
#[derive(Default)]
pub struct Loading {
    /// Since when some are missing.
    began: Option<Instant>,
    /// What had been read before that.
    before: (usize, u64),
    /// Seconds, nodes and bytes, now or the last time that nodes were missing.
    last: Option<(f64, usize, u64)>,
}

impl Loading {
    /// A few nodes, such as those for a pick, say nothing about the speed.
    const ENOUGH: usize = 8;

    fn frame(&mut self, missing: bool, nodes: usize, bytes: u64) {
        if missing || self.began.is_some() {
            let since = *self.began.get_or_insert_with(Instant::now);
            // clouds that were removed take their numbers with them
            let new = nodes.saturating_sub(self.before.0);
            if new >= Self::ENOUGH {
                self.last = Some((since.elapsed().as_secs_f64(), new, bytes.saturating_sub(self.before.1)));
            }
        }
        if !missing {
            self.began = None;
            self.before = (nodes, bytes);
        }
    }

    /// Nodes and bytes per second.
    pub fn rate(&self) -> Option<(f64, f64)> {
        self.last.map(|(s, n, b)| (n as f64 / s.max(0.001), b as f64 / s.max(0.001)))
    }
}

/// What all parts of the window share.
pub struct Shell {
    pub settings: Settings,
    pub p: Palette,
    pub tool: Tool,
    /// What was measured last.
    pub shape: Shape,
    /// The card beside the tools.
    pub open: Option<Card>,
    pub tuner: Tuner,
    pub colour_table: Arc<[u32]>,
    table_of: (Ramp, bool, u32),
    /// The title of a new note gets the keyboard.
    pub focus_title: bool,
    /// The place to go to, as it is typed.
    pub place: String,
    pub focus_place: bool,
    pub speed: Speed,
    pub loading: Loading,
    /// Name of the graphics card and how it is used.
    pub graphics: (String, String),
    pub wishes: Vec<Wish>,
    /// What is unfolded in the panel.
    pub more_colour: bool,
    pub classic: bool,
    pub classes: bool,
    pub advanced: bool,
    pub statistics: bool,
    /// Everything but the view is hidden.
    pub only_view: bool,
    /// The window filled the screen before that.
    was_full: bool,
    toasts: Vec<Toast>,
}

impl Shell {
    fn toast(&mut self, text: String, tone: Tone, seconds: u64, action: Option<(&'static str, ToastAction)>) {
        // the same message again only stays longer
        self.toasts.retain(|t| t.text != text);
        if self.toasts.len() > 3 {
            self.toasts.remove(0);
        }
        self.toasts.push(Toast { text, tone, until: Instant::now() + Duration::from_secs(seconds), action });
    }

    pub fn say(&mut self, text: impl Into<String>) {
        self.toast(text.into(), Tone::Plain, 4, None);
    }

    pub fn note_for_long(&mut self, text: impl Into<String>) {
        self.toast(text.into(), Tone::Plain, 15, None);
    }

    pub fn warn(&mut self, text: impl Into<String>) {
        self.toast(text.into(), Tone::Bad, 10, None);
    }

    pub fn offer(&mut self, text: String, name: &'static str, action: ToastAction) {
        self.toast(text, Tone::Plain, 9, Some((name, action)));
    }

    /// Shows only the view, on the whole screen, or goes back to the window as it was.
    pub fn toggle_only_view(&mut self, ctx: &egui::Context) {
        self.only_view = !self.only_view;
        if self.only_view {
            self.was_full = fills_screen(ctx);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.only_view || self.was_full));
    }
}

fn fills_screen(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
}

/// The ways to clouds, behind a button.
pub fn open_menu(ui: &mut Ui, p: &Palette, button: Button, tip: &str) -> Option<usize> {
    const WAYS: [(Icon, &str, &str); 3] =
        [(Icon::File, "Files", "LAZ, E57, PLY, VPC …"), (Icon::Folder, "Folder", "Potree or tiles"), (Icon::Link, "Link", "https or s3")];
    widgets::menu(ui, p, button, tip, &WAYS)
}

enum Dialog {
    Keys,
    About,
    /// The address of a cloud. True if it takes the place of the scene.
    Link(bool),
    /// Clouds were dropped onto an open scene.
    Dropped(Scene),
    /// Clouds would have to be read completely, and that is a lot.
    Costly(Box<Cost>),
    /// A file has to be read completely, which happens meanwhile. Converted to COPC, it would be open already.
    Slow(Box<Slow>),
    /// A cloud could not be opened.
    Problem { title: String, text: String },
    /// The window is closing, but the notes could not be saved.
    Unsaved,
}

type Opened = (Arc<dyn PointSource>, Notes);

/// The file or folder of a cloud, and the address that stands for it and others: a folder with tiles or a list of them.
#[derive(Clone)]
struct Address {
    own: Location,
    group: Option<Location>,
}

/// What the thread that opens clouds has to say.
enum Step {
    /// The addresses stand for this many clouds.
    Found(usize),
    /// It would take a lot to read them. The thread waits for an answer.
    Ask(Box<Cost>, Sender<Answer>),
    /// They are being read, but that takes a while.
    Slow(Box<Slow>),
    Cloud(Address, Box<Result<Opened, String>>, Duration),
}

/// The program that turns LAS and LAZ files into COPC.
const CONVERTER: &str = "https://github.com/MustafaMohammedain/COPC-Converter#get-started";

/// Title and text about files that take long to open.
fn slow(s: &Slow) -> (String, String) {
    let one = s.files == 1;
    let what = if one { s.name.clone() } else { format!("{} files", text::grouped(s.files as u64)) };
    let points = text::count(s.points);
    let title = if one { "This file could open at once" } else { "These files could open at once" };
    let (it, has, its) = if one { ("it", "has", "its") } else { ("they", "have", "their") };
    let first = format!("{what} {has} about {points} points. All of them have to be read before anything can be shown, every time. That is being done now.");
    let memory = match s.points > s.room {
        true => format!(" The free memory of this computer has room for about {}, so only some of the points will be shown.", text::count(s.room)),
        false => String::new(),
    };
    let how = if s.las {
        format!("Converted once to COPC, {it} would open at once with all of {its} points, whatever the size. COPC Converter does that. It is free, and the original stays as it is.")
    } else {
        format!("Clouds in the COPC format open at once, whatever the size. If you can save {} as LAS or LAZ, COPC Converter makes a COPC file of {}. It is free.", if one { "this one" } else { "these" }, if one { "it" } else { "them" })
    };
    (title.into(), format!("{first}{memory}\n\n{how}"))
}

/// Title and text of the question before a lot is read.
fn costly(c: &Cost) -> (String, String) {
    let about = if c.estimated { "about " } else { "" };
    let (points, bytes, room) = (text::count(c.points), text::bytes(c.bytes), text::count(c.room));
    let (title, first) = match (c.whole, c.remote) {
        (1, _) => ("This is a large download".to_string(), format!("This file is no COPC file, so it can't be shown bit by bit. It has to be downloaded completely: {bytes} with {points} points.")),
        (n, true) => (format!("{} tiles have to be downloaded completely", text::grouped(n as u64)), format!("They are no COPC files, so they can't be shown bit by bit. Together they are {about}{bytes} with {points} points.")),
        (n, false) => (format!("{} tiles have to be read completely", text::grouped(n as u64)), format!("They are no COPC files, so they can't be read bit by bit. Together they have {about}{points} points ({bytes}).")),
    };
    let memory = if c.points > c.room { format!(" The free memory of this computer has room for about {room}.") } else { String::new() };
    let others = match c.clouds - c.whole {
        0 => String::new(),
        1 => " The other one opens at once.".to_string(),
        n => format!(" The other {} open at once.", text::grouped(n as u64)),
    };
    let those = if c.whole == 1 { "it opens" } else { "they open" };
    (title, format!("{first}{memory}{others}\n\nConverted to COPC, {those} at once, whatever the size."))
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum Answer {
    /// All clouds, perhaps with only some of their points.
    All,
    /// Only those that fit.
    Part,
}

/// Clouds that are opened at the same time, if that only takes a look at the start of their files.
const LOT: usize = 64;

/// Clouds that are being opened in the background, one after the other.
struct Opening {
    /// Until the first one is there, the old scene stays.
    replace: bool,
    /// Name of the first address.
    name: String,
    progress: Arc<Progress>,
    steps: Receiver<Step>,
    since: Instant,
    total: usize,
    done: usize,
    remote: bool,
    /// The thread waits for an answer.
    ask: Option<Sender<Answer>>,
    /// Only a part of the clouds was wanted: how many there are.
    part_of: Option<usize>,
    /// What went wrong: addresses with their messages.
    failed: Vec<(Location, String)>,
    /// Clouds that were added to a scene.
    added: Vec<u32>,
    /// How the scene was left, if it comes back.
    left: Option<Left>,
}

/// What the graphics card has complained about since the last picture.
#[derive(Default)]
struct Complaints {
    full: bool,
    other: Option<String>,
}

/// What a file dialog was opened for.
enum Asked {
    /// Clouds; true if they take the place of the scene.
    Clouds(bool),
    Picture,
}

pub struct App {
    shell: Shell,
    world: Option<Box<World>>,
    /// The start page covers the scene.
    home: bool,
    start: StartPage,
    opening: Option<Opening>,
    dialog: Option<Dialog>,
    link: String,
    focus_link: bool,
    recent: Vec<Scene>,
    /// The scene as it is in that list.
    listed: Scene,
    asked: Option<(Asked, Receiver<Vec<PathBuf>>)>,
    /// Where the last picture was saved.
    pictures: Option<PathBuf>,
    /// A picture that is being written.
    writing: Option<Receiver<Result<PathBuf, String>>>,
    saved: Settings,
    save_at: Option<Instant>,
    beat: Beat,
    updater: Updater,
    /// The new version starts as soon as this one has ended.
    restart: bool,
    /// COPC has been suggested since the program was started.
    suggested: bool,
    /// The window filled the screen when the program was closed. On Windows it can only be enlarged once it is visible.
    maximize: bool,
    complaints: Arc<Mutex<Complaints>>,
    report: Arc<Mutex<Report>>,
    /// A small picture of the scene on its way from the graphics card.
    snapshot: Option<(Scene, Copied)>,
    /// What is stored about the scene for the start page, and since when.
    kept: Option<(Left, Instant)>,
    title: String,
    /// The window closes although the notes are not saved.
    closing: bool,
    /// The new scene has not been shown yet.
    fit_new: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, settings: Settings, first: Scene, again: bool) -> Self {
        cc.egui_ctx.set_fonts(theme::fonts());
        system::keep_on_screen(NAME);
        let maximize = settings.maximized;
        theme::apply(&cc.egui_ctx, settings.theme);
        let complaints = Arc::new(Mutex::new(Complaints::default()));
        let mut card = (String::new(), String::new());
        let mut machine = Machine::unknown();
        let mut report = Arc::default();
        if let Some(rs) = &cc.wgpu_render_state {
            // by default the program would end at the first error, for example when the card's memory is full
            let (list, ctx) = (complaints.clone(), cc.egui_ctx.clone());
            rs.device.on_uncaptured_error(Box::new(move |e| {
                let mut list = list.lock().unwrap_or_else(|p| p.into_inner());
                match e {
                    wgpu::Error::OutOfMemory { .. } => list.full = true,
                    // the last line tells the cause
                    e => list.other = e.to_string().lines().rev().map(str::trim).find(|l| !l.is_empty()).map(String::from),
                }
                ctx.request_repaint();
            }));
            let ctx = cc.egui_ctx.clone();
            rs.device.set_device_lost_callback(move |reason, _| {
                if reason == wgpu::DeviceLostReason::Unknown {
                    crate::CARD_LOST.store(true, Ordering::Relaxed);
                    ctx.request_repaint();
                }
            });
            let ctx = cc.egui_ctx.clone();
            let renderer = Renderer::new(&rs.device, &rs.queue, rs.target_format, Box::new(move || ctx.request_repaint()));
            report = renderer.report.clone();
            rs.renderer.write().callback_resources.insert(renderer);
            let info = rs.adapter.get_info();
            card = (info.name, format!("{:?}", info.backend));
            machine = Machine::of(&rs.adapter);
        }
        let recent = settings::load_recent();
        let mut app = Self {
            shell: Shell {
                p: settings.theme.palette(),
                tool: Tool::Navigate,
                shape: Shape::Distance,
                open: None,
                tuner: Tuner::new(machine),
                colour_table: Colours::table(settings.ramp, settings.reverse, settings.steps),
                table_of: (settings.ramp, settings.reverse, settings.steps),
                focus_title: false,
                place: String::new(),
                focus_place: false,
                speed: Speed::default(),
                loading: Loading::default(),
                graphics: card,
                wishes: Vec::new(),
                more_colour: false,
                classic: false,
                classes: false,
                advanced: false,
                statistics: false,
                only_view: false,
                was_full: false,
                toasts: Vec::new(),
                settings: settings.clone(),
            },
            world: None,
            home: true,
            start: StartPage::new(),
            opening: None,
            dialog: None,
            link: String::new(),
            focus_link: false,
            recent,
            listed: Vec::new(),
            asked: None,
            pictures: None,
            writing: None,
            saved: settings,
            maximize,
            save_at: None,
            beat: Beat::default(),
            updater: Updater::new(update::Place::default()),
            restart: false,
            suggested: again,
            complaints,
            report,
            snapshot: None,
            kept: None,
            title: String::new(),
            closing: false,
            fit_new: false,
        };
        if !first.is_empty() {
            let left = again.then(|| Left::load(&first)).flatten();
            app.open(&cc.egui_ctx, first, true);
            if let Some(o) = &mut app.opening {
                o.left = left;
            }
        }
        if app.shell.settings.look_for_updates && app.shell.settings.looked_on != update::today() {
            app.shell.settings.looked_on = update::today();
            app.updater.look(&cc.egui_ctx, true);
        }
        app
    }

    // ------------------------------------------------------------------ opening and closing

    /// Opens clouds in the background. With `replace`, the present scene stays until the first of them is there.
    fn open(&mut self, ctx: &egui::Context, all: Scene, replace: bool) {
        let Some(first) = all.first() else { return };
        if let Some(o) = &self.opening {
            o.progress.cancel();
        }
        let progress = Arc::new(Progress::default());
        progress.start("Opening", 0);
        let (name, total, remote) = (first.name(), all.len(), all.iter().any(Location::is_url));
        let (send, steps) = channel();
        let (tell, repaint) = (progress.clone(), ctx.clone());
        let hint = self.shell.settings.suggest_copc;
        let work = move || {
            const BROKEN: &str = "The file is damaged in a way that this program can't handle.";
            let mut queue: Vec<Address> = Vec::new();
            let mut tiles: Vec<Tile> = Vec::new();
            for l in all {
                let failed = |l: Location, e: String| drop(send.send(Step::Cloud(Address { own: l, group: None }, Box::new(Err(e)), Duration::ZERO)));
                match catch_unwind(AssertUnwindSafe(|| source::many::expand(&l, &tell))) {
                    Ok(Ok(several)) => {
                        let group = (several.len() > 1).then_some(l);
                        queue.extend(several.iter().map(|t| Address { own: t.location.clone(), group: group.clone() }));
                        tiles.extend(several);
                    }
                    Ok(Err(e)) => failed(l, format!("{e:#}")),
                    Err(_) => failed(l, BROKEN.into()),
                }
            }
            let _ = send.send(Step::Found(queue.len()));
            let cancelled = |a: &Address| drop(send.send(Step::Cloud(a.clone(), Box::new(Err("Cancelled".into())), Duration::ZERO)));
            let threads = if remote { 16 } else { system::cores() };
            let known = source::memory::wait_for_room(&tell).and_then(|_| source::cost::of(&tiles, system::memory().1, threads, &tell));
            let (mut whole, cost) = match known {
                Ok(c) => c,
                Err(_) => {
                    queue.first().map(cancelled);
                    return repaint.request_repaint();
                }
            };
            let asked = cost.is_some();
            if let Some(cost) = cost {
                let (thin, part) = (cost.thin, cost.part.clone());
                let (say, answer) = channel();
                let _ = send.send(Step::Ask(Box::new(cost), say));
                repaint.request_repaint();
                match answer.recv() {
                    Ok(Answer::All) => tell.thin_out(thin.unwrap_or(1)),
                    // on its own, a part doesn't stand for the folder or the list
                    Ok(Answer::Part) => {
                        whole = part.iter().map(|i| whole[*i]).collect();
                        queue = part.iter().map(|i| Address { group: None, ..queue[*i].clone() }).collect();
                        let _ = send.send(Step::Found(queue.len()));
                    }
                    Err(_) => {
                        queue.first().map(cancelled);
                        return repaint.request_repaint();
                    }
                }
            }
            if hint {
                // the points that are left out were asked for already
                if let Some(s) = source::cost::slow(&tiles, &whole, system::memory().1, system::cores()).filter(|_| !asked) {
                    let _ = send.send(Step::Slow(Box::new(s)));
                    repaint.request_repaint();
                }
            }
            tell.start("Opening", 0);
            let open = |a: &Address| -> (Result<Opened, String>, Duration) {
                let start = Instant::now();
                let open = || -> Result<Opened, String> {
                    tell.check().map_err(|e| format!("{e:#}"))?;
                    let source = source::open(&a.own, &tell).map_err(|e| format!("{e:#}"))?;
                    let info = source.info();
                    let notes = Notes::open(&info.location, &info.display_name);
                    Ok((source, notes))
                };
                (catch_unwind(AssertUnwindSafe(open)).unwrap_or_else(|_| Err(BROKEN.into())), start.elapsed())
            };
            let mut rest = queue.as_slice();
            while !rest.is_empty() {
                // what has to be read completely takes all processors anyway
                let quick = whole[queue.len() - rest.len()..].iter().take(LOT).take_while(|w| !**w).count();
                let (lot, later) = rest.split_at(quick.max(1));
                rest = later;
                for (a, (r, time)) in lot.iter().zip(in_parallel(lot, threads, open)) {
                    // nobody waits any more
                    if send.send(Step::Cloud(a.clone(), Box::new(r), time)).is_err() {
                        return;
                    }
                }
                repaint.request_repaint();
                if tell.check().is_err() {
                    break;
                }
            }
            drop(send);
            repaint.request_repaint();
        };
        let thread = std::thread::Builder::new().name(crate::stream::THREAD_NAME.into()).spawn(work);
        match thread {
            Ok(_) => {
                self.opening = Some(Opening {
                    replace: replace || self.world.is_none(),
                    name,
                    progress,
                    steps,
                    since: Instant::now(),
                    total,
                    done: 0,
                    remote,
                    ask: None,
                    part_of: None,
                    failed: Vec::new(),
                    added: Vec::new(),
                    left: None,
                })
            }
            Err(e) => self.shell.warn(format!("The cloud can't be opened: {e}")),
        }
        self.dialog = None;
    }

    /// Takes over clouds that have finished opening.
    fn receive(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let Some(mut o) = self.opening.take() else { return };
        // progress is shown while it runs
        ctx.request_repaint_after(Duration::from_millis(50));
        // however the question was closed, without an answer it means no
        if !matches!(self.dialog, Some(Dialog::Costly(_))) {
            o.ask = None;
        }
        loop {
            match o.steps.try_recv() {
                Ok(Step::Found(n)) => o.total = n + o.failed.len(),
                Ok(Step::Ask(cost, answer)) => {
                    o.ask = Some(answer);
                    self.dialog = Some(Dialog::Costly(cost));
                }
                Ok(Step::Slow(s)) => {
                    // once is enough, unless it is about points that are missing
                    if !std::mem::replace(&mut self.suggested, true) || s.points > s.room {
                        self.dialog = Some(Dialog::Slow(s));
                    }
                }
                Ok(Step::Cloud(address, result, time)) => {
                    o.done += 1;
                    let (source, notes) = match *result {
                        Ok(opened) => opened,
                        Err(e) if e == "Cancelled" => return self.cancelled(ctx, o),
                        Err(e) => {
                            // gone files would stay at the top of the list for ever
                            if address.own.path().is_some_and(|p| !p.exists()) {
                                self.recent.retain(|r| !r.contains(&address.own));
                                settings::save_recent(&self.recent);
                            }
                            o.failed.push((address.own, e));
                            continue;
                        }
                    };
                    if o.replace && !self.close_scene(frame) {
                        o.progress.cancel();
                        return;
                    }
                    let world = self.world.get_or_insert_with(|| Box::new(World::new(&self.shell.settings)));
                    let uploader = frame.wgpu_render_state().and_then(|rs| Some(rs.renderer.read().callback_resources.get::<Renderer>()?.uploader()));
                    let id = world.add(ctx, source, notes, uploader, time, address.group);
                    if o.replace {
                        o.replace = false;
                        self.home = false;
                        self.kept = None;
                        self.fit_new = true;
                        if let Some(l) = &o.left {
                            l.look(world);
                            self.fit_new = false;
                        }
                        self.shell.tool = Tool::Navigate;
                        self.shell.open = None;
                    } else {
                        o.added.push(id);
                    }
                }
                Err(TryRecvError::Empty) => {
                    self.opening = Some(o);
                    return;
                }
                Err(TryRecvError::Disconnected) => break,
            }
        }
        self.opened(ctx, o);
    }

    /// Clouds that are there already stay.
    fn cancelled(&mut self, ctx: &egui::Context, o: Opening) {
        let there = o.done.saturating_sub(1 + o.failed.len());
        self.shell.say(if o.total > 1 && there > 0 { format!("Cancelled. {there} of {} clouds are open.", o.total) } else { "Cancelled".into() });
        self.opened(ctx, o);
    }

    /// All clouds of an order are there, or it is known why not.
    fn opened(&mut self, ctx: &egui::Context, o: Opening) {
        if let [(l, e)] = o.failed.as_slice() {
            self.dialog = Some(Dialog::Problem { title: format!("{} can't be opened", l.name()), text: e.clone() });
        } else if !o.failed.is_empty() {
            let list: Vec<String> = o.failed.iter().take(12).map(|(l, e)| format!("{}: {e}", l.name())).collect();
            let more = if o.failed.len() > 12 { format!("\n… and {} more", o.failed.len() - 12) } else { String::new() };
            self.dialog = Some(Dialog::Problem { title: format!("{} clouds can't be opened", o.failed.len()), text: list.join("\n") + &more });
        }
        let Some(world) = &mut self.world else { return };
        if let Some(all) = o.part_of {
            self.shell.say(format!("{} of {all} clouds are open", o.done.saturating_sub(o.failed.len())));
        } else if o.progress.thinning() > 1 {
            self.shell.say(format!("Shown is 1 of every {} points", o.progress.thinning()));
        }
        let scene = world.addresses();
        if scene != self.listed {
            // a scene that has grown takes the place of what it was
            let before = std::mem::take(&mut self.listed);
            self.recent.retain(|r| *r != before || before.is_empty());
            settings::remember(&mut self.recent, &scene);
            self.listed = scene;
            self.kept = None;
        }
        if let Some(l) = &o.left {
            return l.complete(world, ctx);
        }
        // where the new ones are, compared with what was there before
        if o.added.is_empty() {
            return;
        }
        self.home = false;
        let (far, _) = world.far_away(&o.added);
        // a cloud in the same place, such as another survey of it, leaves the view alone
        let mut old = Aabb::empty();
        for b in world.layers.iter().filter(|l| !o.added.contains(&l.id)).map(Layer::bounds) {
            let more = glam::DVec3::splat(b.max_extent() * 0.1);
            old.include(b.min - more);
            old.include(b.max + more);
        }
        if far.is_empty() && !self.fit_new && !old.contains_box(&world.bounds()) {
            world.fit();
        }
        let differ = world.layers.windows(2).any(|w| w[0].source.info().crs.differs_from(&w[1].source.info().crs));
        let away = match far.as_slice() {
            [] => String::new(),
            [one] => format!("{} lies far away from the others. The target beside its name goes there.", world.layer(*one).map_or("One", |l| l.name())),
            more => format!("{} of them lie far away from the others. The target beside a name goes there.", more.len()),
        };
        let text = match (differ, far.is_empty()) {
            (false, true) => return,
            (false, false) => away,
            (true, false) => format!("These clouds have different coordinate systems. {away}"),
            (true, true) => "These clouds have different coordinate systems. They are shown at the coordinates in their files, so they may not lie on top of each other.".into(),
        };
        self.shell.settings.panel |= !far.is_empty();
        self.shell.note_for_long(text);
    }

    /// Notes that could not be saved beside their cloud go to the documents. False if that doesn't work either.
    fn keep_notes(shell: &mut Shell, l: &mut Layer) -> Result<(), String> {
        l.notes.save_now();
        if l.notes.is_saved() {
            return Ok(());
        }
        let info = l.source.info().clone();
        l.notes.move_to_documents(&info.location, &info.display_name);
        l.notes.save_now();
        if !l.notes.is_saved() {
            let error = l.notes.error.clone().unwrap_or_default();
            return Err(format!("{error}\n\nThey can't be written beside the cloud, nor in your documents. So this cloud stays open."));
        }
        shell.warn(format!("The notes of {} could not be saved beside it. They are in {}", info.display_name, l.notes.path.display()));
        Ok(())
    }

    /// Ends the scene. False if its notes would be lost.
    fn close_scene(&mut self, frame: &eframe::Frame) -> bool {
        self.keep_scene(frame);
        if let Some(w) = &mut self.world {
            for l in &mut w.layers {
                if let Err(text) = Self::keep_notes(&mut self.shell, l) {
                    self.dialog = Some(Dialog::Problem { title: "The notes are not saved".into(), text });
                    return false;
                }
            }
        }
        if let Some(r) = frame.wgpu_render_state().map(|rs| rs.renderer.clone()) {
            if let Some(r) = r.write().callback_resources.get_mut::<Renderer>() {
                r.forget();
            }
        }
        self.world = None;
        self.listed = Vec::new();
        self.home = true;
        self.shell.tool = Tool::Navigate;
        self.shell.open = None;
        true
    }

    fn remove(&mut self, id: u32, frame: &eframe::Frame) {
        let Some(w) = &mut self.world else { return };
        if w.layers.len() < 2 {
            self.close_scene(frame);
            return;
        }
        let Some(l) = w.layer_mut(id) else { return };
        let name = l.name().to_string();
        if let Err(text) = Self::keep_notes(&mut self.shell, l) {
            self.dialog = Some(Dialog::Problem { title: "The notes are not saved".into(), text });
            return;
        }
        w.remove(id);
        self.listed = w.addresses();
        settings::remember(&mut self.recent, &self.listed);
        self.kept = None;
        self.shell.say(format!("{name} is no longer in the scene"));
    }

    // ------------------------------------------------------------------ what the start page shows

    /// Stores how the scene looks now, and asks the graphics card for its picture.
    fn is_complete(frame: &eframe::Frame) -> bool {
        frame.wgpu_render_state().is_some_and(|rs| rs.renderer.read().callback_resources.get::<Renderer>().is_some_and(Renderer::is_complete))
    }

    fn keep_scene(&mut self, frame: &eframe::Frame) {
        if self.home || self.listed.is_empty() || !self.recent.contains(&self.listed) {
            return;
        }
        if let Some(w) = &self.world {
            let left = Left::of(w);
            left.store(&self.listed);
            self.kept = Some((left, Instant::now()));
        }
        // rather an old picture than one of a movement
        if !Self::is_complete(frame) && preview::file(&self.listed, "png").exists() {
            return;
        }
        if let (Some(rs), None) = (frame.wgpu_render_state(), &self.snapshot) {
            let copied = rs.renderer.read().callback_resources.get::<Renderer>().and_then(|r| r.copy_shown(&rs.device, &rs.queue));
            self.snapshot = copied.map(|c| (self.listed.clone(), c));
        }
    }

    fn previews(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        /// The picture is renewed that often while somebody works, in case that the program ends without a goodbye.
        const RENEW: Duration = Duration::from_secs(12);
        if let (Some(w), false) = (&self.world, self.home) {
            let there = matches!(w.status, Status::Full | Status::Limited);
            if there && !w.is_moving() && w.flight.is_none() && self.opening.is_none() && Self::is_complete(frame) {
                match &self.kept {
                    Some((_, since)) if since.elapsed() < RENEW => ctx.request_repaint_after(RENEW - since.elapsed()),
                    Some((left, _)) if *left == Left::of(w) => {}
                    _ => self.keep_scene(frame),
                }
            }
        }
        let Some((_, copied)) = &self.snapshot else { return };
        ctx.request_repaint_after(Duration::from_millis(30));
        if let Some(rs) = frame.wgpu_render_state() {
            rs.device.poll(wgpu::Maintain::Poll);
        }
        let Some(answer) = copied.take() else { return };
        let Some((scene, copied)) = self.snapshot.take() else { return };
        if let Ok(rgba) = answer {
            let (size, scenes, repaint, tell) = (copied.size, self.recent.clone(), ctx.clone(), self.start.changed());
            std::thread::spawn(move || {
                preview::store(&scene, size, &rgba);
                preview::tidy(&scenes);
                let _ = tell.send(scene);
                repaint.request_repaint();
            });
        }
    }

    // ------------------------------------------------------------------ files and pictures

    fn ask(&mut self, ctx: &egui::Context, frame: &eframe::Frame, way: usize, replace: bool) {
        match way {
            2 => {
                self.dialog = Some(Dialog::Link(replace));
                self.focus_link = true;
            }
            _ => self.ask_files(ctx, frame, Asked::Clouds(replace), way == 1),
        }
    }

    fn ask_files(&mut self, ctx: &egui::Context, frame: &eframe::Frame, what: Asked, folder: bool) {
        if self.asked.is_some() {
            return;
        }
        let mut d = rfd::FileDialog::new().set_parent(frame);
        let save = matches!(what, Asked::Picture);
        if save {
            let info = self.world.as_ref().and_then(|w| w.layers.first()).map(|l| l.source.info().clone());
            let beside = info.as_ref().and_then(|i| i.location.path()).and_then(|p| p.parent()).filter(|p| p.is_dir());
            if let Some(folder) = self.pictures.as_deref().or(beside) {
                d = d.set_directory(folder);
            }
            let name = info.as_ref().map_or("picture".into(), |i| crate::notes::stem(&i.location, &i.display_name));
            d = d.set_file_name(format!("{name}.png")).add_filter("PNG picture", &["png"]);
        } else {
            let last = self.recent.iter().flatten().find_map(|l| l.path()).and_then(|p| p.parent()).filter(|p| p.is_dir());
            if let Some(l) = last {
                d = d.set_directory(l);
            }
            if !folder {
                d = d.add_filter("Point clouds", &source::EXTENSIONS).add_filter("All files", &["*"]);
            }
        }
        let (send, receive) = channel();
        let repaint = ctx.clone();
        // in a thread of its own, or the window would freeze and forget which keys are down
        let run = move || {
            let answer = if save {
                d.save_file().into_iter().collect()
            } else if folder {
                d.pick_folder().into_iter().collect()
            } else {
                d.pick_files().unwrap_or_default()
            };
            let _ = send.send(answer);
            repaint.request_repaint();
        };
        if std::thread::Builder::new().name("dialog".into()).spawn(run).is_ok() {
            self.asked = Some((what, receive));
        }
    }

    fn answers(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if let Some((_, r)) = &self.asked {
            match r.try_recv() {
                Ok(mut paths) => {
                    let what = self.asked.take().map(|a| a.0);
                    match what {
                        Some(Asked::Clouds(replace)) if !paths.is_empty() => {
                            paths.sort();
                            self.open(ctx, paths.into_iter().map(Location::File).collect(), replace);
                        }
                        Some(Asked::Picture) => {
                            if let Some(p) = paths.pop() {
                                self.save_picture(ctx, frame, p);
                            }
                        }
                        _ => {}
                    }
                }
                Err(TryRecvError::Disconnected) => self.asked = None,
                Err(_) => ctx.request_repaint_after(Duration::from_millis(100)),
            }
        }
        if let Some(r) = self.writing.as_ref().and_then(|w| w.try_recv().ok()) {
            self.writing = None;
            match r {
                Ok(p) => {
                    self.shell.say(format!("Picture saved as {}", p.display()));
                    self.pictures = p.parent().map(Path::to_path_buf);
                }
                Err(e) => self.shell.warn(format!("The picture could not be saved: {e}")),
            }
        }
    }

    fn save_picture(&mut self, ctx: &egui::Context, frame: &eframe::Frame, path: PathBuf) {
        let (Some(world), Some(rs)) = (&self.world, frame.wgpu_render_state()) else { return };
        match picture::take(rs, &self.shell, world) {
            Ok(image) => {
                let (send, receive) = channel();
                let repaint = ctx.clone();
                std::thread::spawn(move || {
                    let _ = send.send(picture::write(&path, image).map_err(|e| format!("{e:#}")));
                    repaint.request_repaint();
                });
                self.writing = Some(receive);
            }
            Err(e) => self.shell.warn(format!("The picture could not be made: {e:#}")),
        }
    }

    // ------------------------------------------------------------------ keys

    fn keys(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        // a key belongs to the text that is being written, also in a number field
        let writing = ctx.memory(|m| m.focused()).is_some_and(|id| egui::text_edit::TextEditState::load(ctx, id).is_some());
        // modifiers as they were when the key went down, not as they are at the end of a slow frame
        let pressed: Vec<(Key, Modifiers)> = ctx.input(|i| {
            let press = |e: &egui::Event| match e {
                egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } => Some((*key, *modifiers)),
                _ => None,
            };
            i.events.iter().filter_map(press).collect()
        });
        for (key, m) in pressed {
            if key == Key::Escape {
                self.escape(ctx, writing);
                continue;
            }
            if self.dialog.is_some() {
                continue;
            }
            if key == Key::F11 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fills_screen(ctx)));
                self.shell.only_view = false;
                continue;
            }
            let shown = self.world.is_some() && !self.home;
            if m.command && !m.alt {
                match key {
                    Key::O => self.ask(ctx, frame, 0, !m.shift),
                    Key::L => self.ask(ctx, frame, 2, !m.shift),
                    Key::S if shown => self.ask_files(ctx, frame, Asked::Picture, false),
                    Key::Z if !writing => self.undo(),
                    _ => {}
                }
                continue;
            }
            if writing || m.any() && !m.shift_only() {
                continue;
            }
            if key == Key::F1 || key == Key::Questionmark {
                self.dialog = Some(Dialog::Keys);
                continue;
            }
            // a button that was reached with the tab key takes these for itself
            let on_control = ctx.memory(|m| m.focused().is_some());
            let Some(world) = self.world.as_mut().filter(|_| shown) else { continue };
            let shell = &mut self.shell;
            if m.shift {
                continue;
            }
            match key {
                Key::Backslash => shell.settings.panel = !shell.settings.panel,
                Key::Space if !on_control => shell.toggle_only_view(ctx),
                Key::Home => self.go_home(frame),
                Key::V => cards::choose(shell, world, Tool::Navigate),
                Key::M => cards::press(shell, world, Card::Measure),
                Key::P => cards::press(shell, world, Card::Profile),
                Key::N => cards::press(shell, world, Card::Notes),
                Key::C => cards::press(shell, world, Card::Clip),
                Key::H => cards::press(shell, world, Card::Slice),
                Key::X => cards::press(shell, world, Card::Front),
                Key::G => cards::press(shell, world, Card::Place),
                Key::O => view3d::toggle_parallel(world),
                Key::F => world.fit(),
                Key::Num1 => world.look(Preset::Plan),
                Key::Num2 => world.look(Preset::Front),
                Key::Num3 => world.look(Preset::Side),
                Key::Enter if !on_control => world.finish(ctx, shell),
                Key::Backspace => drop(world.step_back()),
                Key::Delete if shell.open == Some(Card::Notes) => {
                    if let Some((layer, id)) = world.note.clone() {
                        cards::delete_note(shell, world, layer, &id);
                    }
                }
                _ => {}
            }
        }
    }

    fn escape(&mut self, ctx: &egui::Context, writing: bool) {
        if self.dialog.is_some() {
            if !matches!(self.dialog, Some(Dialog::Unsaved)) {
                self.dialog = None;
            }
            return;
        }
        if writing {
            return ctx.memory_mut(|m| m.stop_text_input());
        }
        let Some(world) = &mut self.world else { return };
        if self.home {
            self.home = false;
        } else if world.escape() {
            // one step back
        } else if self.shell.tool != Tool::Navigate || self.shell.open.is_some() {
            cards::choose(&mut self.shell, world, Tool::Navigate);
        } else if self.shell.only_view {
            self.shell.toggle_only_view(ctx);
        } else if fills_screen(ctx) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
    }

    fn go_home(&mut self, frame: &eframe::Frame) {
        if self.home {
            return;
        }
        self.keep_scene(frame);
        self.home = true;
        self.start.again();
    }

    /// Takes back the last removal that is still offered.
    fn undo(&mut self) {
        let last = self.shell.toasts.iter().rposition(|t| t.action.is_some());
        if let Some((_, a)) = last.and_then(|i| self.shell.toasts.remove(i).action) {
            self.act(a);
        }
    }

    fn act(&mut self, a: ToastAction) {
        if matches!(a, ToastAction::About) {
            self.dialog = Some(Dialog::About);
            return;
        }
        let Some(world) = &mut self.world else { return };
        match a {
            ToastAction::About => {}
            ToastAction::RestoreNote(layer, at, n) => {
                let id = n.id.clone();
                if let Some(l) = world.layer_mut(layer) {
                    l.notes.restore(at, *n);
                    world.note = Some((layer, id));
                }
            }
            ToastAction::RestoreMeasurements(all) => {
                let new = std::mem::take(&mut world.measurements);
                world.measurements = all.into_iter().chain(new).collect();
            }
        }
    }

    fn wishes(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        for w in std::mem::take(&mut self.shell.wishes) {
            match w {
                Wish::Ask(way, replace) => self.ask(ctx, frame, way, replace),
                Wish::Open(scene) => {
                    let left = Left::load(&scene);
                    self.open(ctx, scene, true);
                    if let Some(o) = &mut self.opening {
                        o.left = left;
                    }
                }
                Wish::Remove(id) => self.remove(id, frame),
                Wish::Back => self.home = false,
                Wish::CloseScene => drop(self.close_scene(frame)),
                Wish::About => self.dialog = Some(Dialog::About),
                Wish::Forget(i) => {
                    if i < self.recent.len() {
                        self.recent.remove(i);
                        settings::save_recent(&self.recent);
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------ the parts of the window

    fn top_bar(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let p = self.shell.p;
        let bar = egui::Frame::NONE.fill(p.ground).inner_margin(Margin { left: 14, right: 14, top: 0, bottom: 0 });
        egui::TopBottomPanel::top("top").exact_height(58.0).frame(bar).show_separator_line(false).show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let shown = self.world.is_some() && !self.home;
                // the mark leads home
                let name = ui.painter().layout_no_wrap("PointCloud View".into(), semibold(17.0), p.text);
                let (r, response) = ui.allocate_exact_size(vec2(name.size().x + 58.0, 42.0), Sense::click());
                response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Start page"));
                if shown && response.hovered() {
                    ui.painter().rect_filled(r, 11.0, p.hover);
                }
                widgets::brand_mark(ui.painter(), pos2(r.left() + 23.0, r.center().y), 16.0, p.dark);
                ui.painter().galley(pos2(r.left() + 48.0, r.center().y - name.size().y * 0.5), name, p.text);
                if shown && response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Start page (Home)").clicked() {
                    self.go_home(frame);
                }
                if shown && widgets::icon_button(ui, &p, Icon::Home, 34.0, false, "Start page (Home)").clicked() {
                    self.go_home(frame);
                }
                if let Some(w) = self.world.as_ref().filter(|_| shown) {
                    ui.add_space(10.0);
                    let room = ui.available_width() - 440.0;
                    let n = w.layers.len();
                    let used = stat(ui, &p, &text::count(w.point_count()), "points", true, room);
                    if n > 1 {
                        stat(ui, &p, &n.to_string(), "datasets", false, room - used);
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    let icon = |ui: &mut Ui, icon, on, tip: &str| widgets::icon_button(ui, &p, icon, 34.0, on, tip).clicked();
                    let news = self.updater.has_news();
                    let info = widgets::icon_button(ui, &p, Icon::Info, 34.0, false, if news { "There is a new version" } else { "About PointCloud View, and updates" });
                    if news {
                        ui.painter().circle_filled(info.rect.right_top() + vec2(-9.0, 9.0), 3.5, p.red);
                    }
                    if info.clicked() {
                        self.dialog = Some(Dialog::About);
                    }
                    if icon(ui, Icon::Help, false, "Keys and mouse (F1)") {
                        self.dialog = Some(Dialog::Keys);
                    }
                    if icon(ui, if p.dark { Icon::Sun } else { Icon::Moon }, false, "Light or dark") {
                        self.shell.settings.theme = self.shell.settings.theme.other();
                        self.shell.p = self.shell.settings.theme.palette();
                        theme::apply(ctx, self.shell.settings.theme);
                    }
                    let full = fills_screen(ctx);
                    if icon(ui, if full { Icon::SmallScreen } else { Icon::FullScreen }, false, if full { "Back to a window (F11)" } else { "Fill the screen (F11)" }) {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
                    }
                    if !shown {
                        return;
                    }
                    if icon(ui, Icon::Panel, self.shell.settings.panel, "Show or hide the panel (\\)") {
                        self.shell.settings.panel = !self.shell.settings.panel;
                    }
                    if icon(ui, Icon::Camera, false, "Save the view as a PNG file (Ctrl+S)") {
                        self.ask_files(ctx, frame, Asked::Picture, false);
                    }
                    ui.add_space(8.0);
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if let Some(way) = open_menu(ui, &p, Button::new("Add").icon(Icon::Plus).height(34.0), "Show another cloud together with this one (Ctrl+Shift+O)") {
                        self.shell.wishes.push(Wish::Ask(way, false));
                    }
                    if let Some(way) = open_menu(ui, &p, Button::new("Open").icon(Icon::File).kind(Kind::Primary).height(34.0), "Open something else (Ctrl+O)") {
                        self.shell.wishes.push(Wish::Ask(way, true));
                    }
                });
            });
        });
    }

    fn progress_card(&mut self, ui: &mut Ui, rect: Rect) {
        let Some(o) = &self.opening else { return };
        // most clouds open faster than a message can be read
        if o.since.elapsed() < Duration::from_millis(250) || o.ask.is_some() {
            return;
        }
        let p = self.shell.p;
        let (stage, share) = o.progress.state();
        let size = vec2(380.0, 128.0);
        // clouds can be looked at while others are still coming in
        let place = if self.home || self.world.is_none() {
            Rect::from_center_size(rect.center(), size)
        } else {
            Rect::from_center_size(rect.center_bottom() - vec2(0.0, size.y * 0.5 + 58.0), size)
        };
        ui.interact(place, ui.id().with("progress"), Sense::click_and_drag());
        ui.painter().rect(place, 16.0, p.card, stroke(1.0, p.border), StrokeKind::Inside);
        let mut cancel = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(place.shrink2(vec2(20.0, 16.0))), |ui| {
            let name = if o.total > 1 { format!("{} of {} clouds", (o.done + 1).min(o.total), o.total) } else { o.name.clone() };
            ui.add(egui::Label::new(egui::RichText::new(name).font(medium(14.0)).color(p.text)).truncate());
            let mut text = stage.to_string();
            if let Some(s) = share {
                text += &format!("  {:.0} %", s * 100.0);
            }
            ui.label(egui::RichText::new(text).font(regular(12.5)).color(p.muted));
            ui.add_space(3.0);
            let width = ui.available_width();
            let all = if o.total > 1 { Some((o.done as f32 + share.unwrap_or(0.0)) / o.total as f32) } else { share };
            widgets::progress(ui, &p, all, width);
            ui.add_space(3.0);
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                cancel = Button::new("Cancel").kind(Kind::Ghost).show(ui, &p).clicked();
            });
        });
        if cancel {
            o.progress.cancel();
            // a slow server doesn't have to be waited for
            if o.remote {
                if let Some(mut o) = self.opening.take() {
                    // as if its answer had been that it is cancelled
                    o.done += 1;
                    self.cancelled(ui.ctx(), o);
                }
            }
        }
    }

    fn foot(&self, ui: &mut Ui, rect: Rect) {
        let (p, Some(w)) = (self.shell.p, &self.world) else { return };
        let unit = w.unit();
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(16.0, 0.0))).layout(Layout::left_to_right(Align::Center)));
        let word = |ui: &mut Ui, t: String, font, colour| ui.add(egui::Label::new(egui::RichText::new(t).font(font).color(colour)).truncate());
        ui.spacing_mut().item_spacing.x = 7.0;
        match &w.hover {
            Some(h) => {
                for (name, v) in [("E", h.pos.x), ("N", h.pos.y), ("Z", h.pos.z)] {
                    word(&mut ui, name.into(), regular(11.5), p.faint);
                    word(&mut ui, format!("{v:.3}"), regular(12.4), p.text_2);
                    ui.add_space(5.0);
                }
                word(&mut ui, unit.into(), regular(11.5), p.faint);
            }
            None => {
                word(&mut ui, "Point at the cloud to see coordinates".into(), regular(11.8), p.faint);
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (status, more) = panels::status(w);
            let loading = w.status == Status::Loading;
            // the same width for every state, or what is beside it would jump
            let (r, response) = ui.allocate_exact_size(vec2(94.0, 20.0), Sense::hover());
            let colour = if loading { p.warning.1 } else if w.status == Status::Full { p.positive.1 } else { p.muted };
            ui.painter().circle_filled(pos2(r.left() + 5.0, r.center().y), 3.5, colour);
            let text = if loading { format!("{status} {more}") } else { status.to_string() };
            ui.painter().text(pos2(r.left() + 14.0, r.center().y), Align2::LEFT_CENTER, text, regular(11.8), p.muted);
            if !loading {
                response.on_hover_text(more);
            }
            word(ui, format!("{} points in view", text::count(w.drawn_points() as u64)), regular(11.8), p.muted);
            ui.add_space(8.0);
            let crs = w.crs().map(|c| c.label()).unwrap_or_default();
            if ui.available_width() > 140.0 {
                word(ui, if crs.is_empty() { "No coordinate system".into() } else { crs }, regular(11.8), p.faint);
            }
        });
    }

    fn toasts(&mut self, ctx: &egui::Context, right_bottom: egui::Pos2) {
        let now = Instant::now();
        self.shell.toasts.retain(|t| t.until > now);
        if let Some(next) = self.shell.toasts.iter().map(|t| t.until - now).min() {
            ctx.request_repaint_after(next);
        }
        let p = self.shell.p;
        let mut done = None;
        let mut bottom = right_bottom.y;
        for (i, t) in self.shell.toasts.iter().enumerate().rev() {
            let area = egui::Area::new(egui::Id::new(("toast", &t.text)))
                .order(egui::Order::Foreground)
                .pivot(Align2::RIGHT_BOTTOM)
                .fixed_pos(pos2(right_bottom.x, bottom));
            let shown = area.show(ctx, |ui| {
                let frame = egui::Frame::NONE.fill(p.card).stroke(stroke(1.0, p.border)).corner_radius(12).inner_margin(Margin::symmetric(14, 10)).shadow(ctx.style().visuals.popup_shadow);
                frame.show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.set_max_width(430.0);
                        let (r, _) = ui.allocate_exact_size(vec2(8.0, 18.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 4.0, if t.tone == Tone::Bad { p.negative.1 } else { p.positive.1 });
                        let room = 400.0 - if t.action.is_some() { 80.0 } else { 0.0 };
                        ui.scope(|ui| {
                            ui.set_max_width(room);
                            ui.add(egui::Label::new(egui::RichText::new(&t.text).font(regular(12.8)).color(p.text)).wrap());
                        });
                        if let Some((name, _)) = &t.action {
                            if Button::new(name).show(ui, &p).clicked() {
                                done = Some((i, true));
                            }
                        }
                        if widgets::row_icon(ui, &p, Icon::Close, Kind::Ghost, "Close").clicked() {
                            done = Some((i, false));
                        }
                    });
                });
            });
            bottom = shown.response.rect.top() - 8.0;
        }
        if let Some((i, act)) = done {
            let t = self.shell.toasts.remove(i);
            if let (true, Some((_, a))) = (act, t.action) {
                self.act(a);
            }
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &self.dialog else { return };
        let p = self.shell.p;
        let frame = egui::Frame::NONE.fill(p.card).stroke(stroke(1.0, p.border)).corner_radius(16).inner_margin(Margin { left: 26, right: 26, top: 22, bottom: 18 }).shadow(ctx.style().visuals.window_shadow);
        let modal = egui::Modal::new(egui::Id::new("dialog")).backdrop_color(p.scrim).frame(frame);
        let title = |ui: &mut Ui, t: &str| {
            ui.label(egui::RichText::new(t).font(medium(19.0)).color(p.text));
            ui.add_space(6.0);
        };
        let body = |ui: &mut Ui, t: &str| ui.add(egui::Label::new(egui::RichText::new(t).font(regular(13.0)).color(p.text_2)).wrap());
        let mut close = false;
        let mut open: Option<(Scene, bool)> = None;
        let mut answer: Option<Answer> = None;
        let mut converter = false;
        match dialog {
            Dialog::Keys => {
                let r = modal.show(ctx, |ui| {
                    ui.set_width(700.0f32.min(ctx.screen_rect().width() - 90.0));
                    title(ui, "Keys and mouse");
                    ui.columns(2, |c| {
                        for (ui, list) in c.iter_mut().zip([&KEYS[..19], &KEYS[19..]]) {
                            egui::Grid::new(list.as_ptr()).num_columns(2).spacing([14.0, 5.0]).show(ui, |ui| {
                                for (keys, what) in list {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 3.0;
                                        keys.split(' ').for_each(|k| widgets::key_cap(ui, &p, &k.replace('_', " ")));
                                    });
                                    ui.label(egui::RichText::new(*what).font(regular(12.8)).color(p.text_2));
                                    ui.end_row();
                                }
                            });
                        }
                    });
                    ui.add_space(10.0);
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| close = Button::new("Close").height(34.0).show(ui, &p).clicked());
                });
                close |= r.should_close();
            }
            Dialog::About => {
                let r = modal.show(ctx, |ui| {
                    ui.set_width(610.0f32.min(ctx.screen_rect().width() - 90.0));
                    about::show(ui, &p, &self.updater, &mut self.shell.settings)
                });
                close |= r.should_close();
                match r.inner {
                    Some(about::Act::Look) => self.updater.look(ctx, false),
                    Some(about::Act::Install) => self.updater.install(ctx),
                    Some(about::Act::Restart) => {
                        self.restart = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    Some(about::Act::Page(url)) => ctx.open_url(egui::OpenUrl::new_tab(url)),
                    Some(about::Act::Close) => close = true,
                    None => {}
                }
            }
            Dialog::Link(replace) => {
                let r = modal.show(ctx, |ui| {
                    ui.set_width(520.0f32.min(ctx.screen_rect().width() - 90.0));
                    title(ui, if *replace { "Open a link" } else { "Add a link" });
                    body(ui, "The address of a COPC file (.copc.laz), a virtual point cloud (.vpc) or a Potree 2.0 folder. Only the parts that you look at are downloaded. Signed links from S3 and Azure work too.");
                    ui.add_space(8.0);
                    let width = ui.available_width();
                    let field = widgets::text_field(ui, &p, &mut self.link, "https://…", width);
                    if self.focus_link {
                        field.request_focus();
                        self.focus_link = false;
                    }
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    let location = Location::parse(&self.link);
                    let usable = location.is_url() && location.host().is_some_and(|h| !h.is_empty());
                    if !self.link.trim().is_empty() && !usable {
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new("The address has to start with https:// or s3://").font(regular(12.0)).color(p.warning.1));
                    }
                    ui.add_space(12.0);
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        let name = if *replace { "Open" } else { "Add" };
                        let go = ui.add_enabled_ui(usable, |ui| Button::new(name).kind(Kind::Primary).height(34.0).show(ui, &p).clicked()).inner;
                        close = Button::new("Cancel").kind(Kind::Ghost).height(34.0).show(ui, &p).clicked();
                        if usable && (go || enter) {
                            open = Some((vec![location], *replace));
                        }
                    });
                });
                close |= r.should_close();
            }
            Dialog::Dropped(files) => {
                let r = modal.show(ctx, |ui| {
                    ui.set_width(460.0f32.min(ctx.screen_rect().width() - 90.0));
                    let name = files.first().map(Location::name).unwrap_or_default();
                    title(ui, &if files.len() > 1 { format!("{} clouds", files.len()) } else { name });
                    body(ui, "Show it together with what is open, or open it instead?");
                    ui.add_space(14.0);
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        if Button::new("Add to the scene").icon(Icon::Plus).kind(Kind::Primary).height(34.0).show(ui, &p).clicked() {
                            open = Some((files.clone(), false));
                        }
                        if Button::new("Open instead").height(34.0).show(ui, &p).clicked() {
                            open = Some((files.clone(), true));
                        }
                        close = Button::new("Cancel").kind(Kind::Ghost).height(34.0).show(ui, &p).clicked();
                    });
                });
                close |= r.should_close();
            }
            Dialog::Costly(cost) => {
                let r = modal.show(ctx, |ui| {
                    ui.set_width(560.0f32.min(ctx.screen_rect().width() - 90.0));
                    let (t, text) = costly(cost);
                    title(ui, &t);
                    body(ui, &text);
                    ui.add_space(14.0);
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        let mut kind = Kind::Primary;
                        if cost.clouds > 1 && !cost.part.is_empty() {
                            let n = cost.part.len();
                            let name = if n == 1 { "Open 1 of them".to_string() } else { format!("Open {n} of them") };
                            if Button::new(&name).kind(kind).height(34.0).show(ui, &p).clicked() {
                                answer = Some(Answer::Part);
                            }
                            kind = Kind::Normal;
                        }
                        if let Some(thin) = cost.thin {
                            let name = match (thin, cost.remote) {
                                (1, _) => format!("Download {}", text::bytes(cost.bytes)),
                                (n, true) => format!("Download {}, show 1 of {n} points", text::bytes(cost.bytes)),
                                (n, false) => format!("Open all, 1 of {n} points"),
                            };
                            if Button::new(&name).kind(kind).height(34.0).show(ui, &p).clicked() {
                                answer = Some(Answer::All);
                            }
                        }
                        close = Button::new("Cancel").kind(Kind::Ghost).height(34.0).show(ui, &p).clicked();
                        ui.with_layout(Layout::left_to_right(Align::Min), |ui| converter = Button::new("Get COPC Converter").icon(Icon::Link).kind(Kind::Ghost).height(34.0).show(ui, &p).clicked());
                    });
                });
                close |= r.should_close();
                if close || answer.is_some() {
                    if let Some(o) = &mut self.opening {
                        if let (Some(say), Some(a)) = (o.ask.take(), answer) {
                            o.part_of = (a == Answer::Part).then_some(cost.clouds);
                            let _ = say.send(a);
                        }
                        o.since = Instant::now();
                    }
                    close = true;
                }
            }
            Dialog::Slow(s) => {
                let r = modal.show(ctx, |ui| {
                    ui.set_width(540.0f32.min(ctx.screen_rect().width() - 90.0));
                    let (t, text) = slow(s);
                    title(ui, &t);
                    body(ui, &text);
                    ui.add_space(14.0);
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        converter = Button::new("Get COPC Converter").icon(Icon::Link).kind(Kind::Primary).height(34.0).show(ui, &p).clicked();
                        close = Button::new("Go on").height(34.0).show(ui, &p).clicked();
                        ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                            if Button::new("Don't show again").kind(Kind::Ghost).height(34.0).show(ui, &p).on_hover_text("It can be switched on again under Advanced").clicked() {
                                self.shell.settings.suggest_copc = false;
                                close = true;
                            }
                        });
                    });
                });
                close |= r.should_close() || converter;
            }
            Dialog::Problem { title: t, text } => {
                let r = modal.show(ctx, |ui| {
                    ui.set_width(480.0f32.min(ctx.screen_rect().width() - 90.0));
                    title(ui, t);
                    body(ui, text);
                    ui.add_space(14.0);
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| close = Button::new("Close").height(34.0).show(ui, &p).clicked());
                });
                close |= r.should_close();
            }
            Dialog::Unsaved => {
                modal.show(ctx, |ui| {
                    ui.set_width(500.0f32.min(ctx.screen_rect().width() - 90.0));
                    title(ui, "The notes are not saved");
                    let layers = self.world.iter_mut().flat_map(|w| &mut w.layers).filter(|l| !l.notes.is_saved());
                    let mut layers: Vec<&mut Layer> = layers.collect();
                    let error = layers.first().and_then(|l| l.notes.error.clone()).unwrap_or_default();
                    let error = error.trim_start_matches("The notes are not saved: ");
                    body(ui, &format!("{error}\n\nThey can be kept in your documents instead. This program finds them there when you open the cloud again."));
                    ui.add_space(14.0);
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        if Button::new("Keep in Documents").kind(Kind::Primary).height(34.0).show(ui, &p).clicked() {
                            for l in &mut layers {
                                let info = l.source.info().clone();
                                l.notes.move_to_documents(&info.location, &info.display_name);
                            }
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        if Button::new("Close without them").kind(Kind::Danger).height(34.0).show(ui, &p).clicked() {
                            self.closing = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        close = Button::new("Back").kind(Kind::Ghost).height(34.0).show(ui, &p).clicked();
                    });
                });
            }
        }
        if converter {
            ctx.open_url(egui::OpenUrl::new_tab(CONVERTER));
        }
        if close {
            self.dialog = None;
        }
        if let Some((scene, replace)) = open {
            self.open(ctx, scene, replace);
        }
    }

    // ------------------------------------------------------------------ what comes from outside

    fn listen_to_card(&mut self, ctx: &egui::Context) {
        if crate::CARD_LOST.load(Ordering::Relaxed) {
            // nothing can be drawn any more, so all that is left is to look after the notes
            if !self.closing {
                self.closing = true;
                for l in self.world.iter_mut().flat_map(|w| &mut w.layers) {
                    l.notes.save_now();
                    if !l.notes.is_saved() {
                        let info = l.source.info().clone();
                        l.notes.move_to_documents(&info.location, &info.display_name);
                    }
                }
                crate::show_error(crate::CARD_LOST_TEXT);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }
        {
            let mut r = self.report.lock().unwrap_or_else(|e| e.into_inner());
            for t in r.times.drain(..) {
                self.shell.tuner.learn(t.work, t.points);
                t.after.into_iter().for_each(|ms| self.shell.tuner.learn_after(ms));
            }
        }
        let list = std::mem::take(&mut *self.complaints.lock().unwrap_or_else(|e| e.into_inner()));
        if list.full {
            self.shell.tuner.less_room();
            if self.shell.settings.detail == Detail::Own {
                self.shell.settings.memory = (self.shell.settings.memory * 0.5).max(256.0);
            }
            self.shell.warn("The memory of the graphics card is full. Less of it is used for points from now on.");
        }
        if let Some(e) = list.other {
            self.shell.warn(format!("The graphics card reports: {e}"));
        }
    }

    /// Notes must not get lost when the window is closed.
    fn closing(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) || self.closing {
            return;
        }
        let mut lost = false;
        for l in self.world.iter_mut().flat_map(|w| &mut w.layers) {
            l.notes.save_now();
            lost |= !l.notes.is_saved();
        }
        if lost {
            self.restart = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.dialog = Some(Dialog::Unsaved);
        }
    }

    fn keep_settings(&mut self, ctx: &egui::Context) {
        let window = ctx.input(|i| Some((i.viewport().inner_rect?.size(), i.viewport().maximized.unwrap_or(false), i.viewport().fullscreen.unwrap_or(false))));
        // the whole screen is for now, not for the next start
        if let Some((size, maximized, false)) = window {
            self.shell.settings.maximized = maximized;
            if !maximized {
                self.shell.settings.window = Some([size.x.round(), size.y.round()]);
            }
        }
        if self.shell.settings == self.saved {
            self.save_at = None;
            return;
        }
        // not at every step of a slider
        let at = *self.save_at.get_or_insert_with(|| Instant::now() + Duration::from_secs(1));
        if Instant::now() >= at {
            self.shell.settings.save();
            self.saved = self.shell.settings.clone();
            self.save_at = None;
        } else {
            ctx.request_repaint_after(at - Instant::now());
        }
    }

    fn dropped(&mut self, ctx: &egui::Context) {
        let (files, text) = ctx.input(|i| {
            let paste = i.events.iter().find_map(|e| if let egui::Event::Paste(t) = e { Some(t.clone()) } else { None });
            (i.raw.dropped_files.clone(), paste)
        });
        let mut scene: Scene = files.into_iter().filter_map(|f| f.path).map(Location::File).collect();
        // a copied address can be pasted right into the window
        let writing = ctx.memory(|m| m.focused().is_some()) || self.dialog.is_some();
        scene.extend(text.filter(|_| !writing).map(|t| Location::parse(&t)).filter(Location::is_url));
        if scene.is_empty() {
            return;
        }
        if self.world.is_some() && !self.home {
            self.dialog = Some(Dialog::Dropped(scene));
        } else {
            self.open(ctx, scene, true);
        }
    }
}

const KEYS: [(&str, &str); 37] = [
    ("Drag", "Turn the view around that point"),
    ("Right_drag", "Move (or Shift and drag)"),
    ("Wheel", "Zoom to the cursor"),
    ("Double-click", "Put a point in the middle"),
    ("Click", "Values of a point"),
    ("Right-click", "What to do with a point"),
    ("W A S D", "Walk (faster with Shift)"),
    ("Q E", "Down and up"),
    ("Arrow_keys", "Move the picture"),
    ("Page_Up Page_Down", "Zoom"),
    ("F", "Show everything"),
    ("1 2 3", "Plan, front, side"),
    ("O", "Parallel or perspective view"),
    ("Space", "Only the view, on the whole screen"),
    ("F11", "Fill the screen"),
    ("\\", "Panel on or off"),
    ("Home", "Start page"),
    ("Esc", "Step back"),
    ("F1", "This page"),
    ("V", "Move around"),
    ("M", "Measure"),
    ("Enter", "End a path or an area"),
    ("Backspace", "Take back its last point"),
    ("P", "Profile between two points"),
    ("N", "Add a note"),
    ("Del", "Delete the open note"),
    ("H", "Height slice on or off"),
    ("C", "Clipping box on or off"),
    ("X", "Look through what is close"),
    ("G", "Go to coordinates"),
    ("Ctrl Z", "Take back a removal"),
    ("Ctrl O", "Open files"),
    ("Ctrl Shift O", "Add files to the scene"),
    ("Ctrl L", "Open a link"),
    ("Ctrl V", "Open a copied link"),
    ("Ctrl S", "Save a picture"),
    ("Tab", "Go through the controls"),
];

/// Shows a figure if there is room for it. Returns how much of the room is gone.
fn stat(ui: &mut Ui, p: &Palette, value: &str, name: &str, first: bool, room: f32) -> f32 {
    let v = ui.painter().layout_no_wrap(value.to_string(), light(23.0), p.text);
    let n = ui.painter().layout_no_wrap(name.to_string(), regular(12.0), p.muted);
    let lead = if first { 0.0 } else { 13.0 };
    let width = lead + v.size().x + 6.0 + n.size().x + 7.0;
    if width > room {
        return f32::INFINITY;
    }
    let (r, _) = ui.allocate_exact_size(vec2(width, 36.0), Sense::hover());
    if !first {
        ui.painter().vline(r.left(), r.y_range(), stroke(1.0, p.border));
    }
    let base = r.center().y + 8.0;
    ui.painter().galley(pos2(r.left() + lead, base - v.size().y * 0.79), v.clone(), p.text);
    ui.painter().galley(pos2(r.left() + lead + v.size().x + 6.0, base - n.size().y * 0.79), n, p.muted);
    width + 6.0
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let busy = self.world.as_ref().filter(|_| !self.home).map_or(0.0, |w| w.busy(&self.shell.tuner));
        // while more and more points are added to a picture at rest, its parts say nothing about the speed
        let moves = self.home || self.world.as_ref().is_none_or(|w| w.is_moving());
        let follows = self.shell.speed.goes_on;
        if let Some(period) = self.beat.wait(Duration::from_secs_f64(busy / 1000.0), follows && moves) {
            self.shell.tuner.follow_screen(period.as_secs_f64() * 1000.0);
        }
        self.shell.speed.frame(follows && moves);
        if let Some(w) = &mut self.world {
            w.follows = follows;
        }
        if std::mem::take(&mut self.maximize) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
        }
        self.closing(ctx);
        self.receive(ctx, frame);
        self.answers(ctx, frame);
        self.dropped(ctx);
        self.keys(ctx, frame);
        self.listen_to_card(ctx);
        self.previews(ctx, frame);
        if let Some(new) = self.updater.tick() {
            self.shell.offer(format!("Version {new} of PointCloud View is available."), "Show", ToastAction::About);
        }
        let s = &self.shell.settings;
        let wanted = (s.ramp, s.reverse, s.steps);
        if wanted != self.shell.table_of {
            self.shell.table_of = wanted;
            self.shell.colour_table = Colours::table(wanted.0, wanted.1, wanted.2);
        }
        if let Some(w) = &mut self.world {
            w.tick(ctx, &mut self.shell);
            let (nodes, bytes) = w.arrived();
            self.shell.loading.frame(w.status == Status::Loading, nodes, bytes);
        }

        let p = self.shell.p;
        let shown = self.world.is_some() && !self.home;
        if !shown && self.shell.only_view {
            self.shell.toggle_only_view(ctx);
        }
        let only_view = self.shell.only_view && shown;
        if !only_view {
            self.top_bar(ctx, frame);
        }
        let ground = |left, right, bottom| {
            let margin = if only_view { Margin::ZERO } else { Margin { left, right, top: 0, bottom } };
            egui::Frame::NONE.fill(p.ground).inner_margin(margin)
        };
        let card = |ui: &mut Ui| {
            let r = ui.max_rect();
            ui.painter().rect(r, 16.0, p.card, stroke(1.0, p.border), StrokeKind::Inside);
            ui.set_clip_rect(r.shrink(1.0));
        };
        let panel = self.shell.settings.panel && shown && !only_view;
        if let (Some(world), true) = (&mut self.world, panel) {
            egui::SidePanel::right("panel").exact_width(374.0).resizable(false).show_separator_line(false).frame(ground(12, 14, 14)).show(ctx, |ui| {
                card(ui);
                panels::show(ui, &mut self.shell, world);
            });
        }
        let gap = if panel { 0 } else { 14 };
        let mut below = 14;
        if let Some(world) = self.world.as_mut().filter(|w| shown && w.profile.is_some() && w.profile_view.open) {
            below = 12;
            egui::TopBottomPanel::bottom("profile").resizable(true).show_separator_line(false).default_height(250.0).height_range(150.0..=560.0).frame(ground(14, gap, 14)).show(ctx, |ui| {
                card(ui);
                profile_view::show(ui, &mut self.shell, world);
            });
        }
        let stage = egui::CentralPanel::default().frame(ground(14, gap, below)).show(ctx, |ui| {
            let rect = ui.max_rect();
            ui.painter().rect_filled(rect, if only_view { 0.0 } else { 16.0 }, p.card);
            let border = stroke(1.0, p.border);
            let mut stage = rect;
            if let Some(mut world) = self.world.take_if(|_| shown) {
                if !only_view {
                    stage.set_bottom(rect.bottom() - 34.0);
                }
                if std::mem::take(&mut self.fit_new) {
                    let room = room(glam::dvec2(stage.width() as f64, stage.height() as f64));
                    let others: Vec<u32> = world.layers.iter().skip(1).map(|l| l.id).collect();
                    match world.far_away(&others) {
                        (far, _) if far.is_empty() => world.camera.fit(room, false),
                        (_, near) => world.camera.fit_box(near, room, false),
                    }
                }
                // the picture of the points has square corners, so the two at the top are painted over
                view3d::show(ui, &mut self.shell, &mut world, stage);
                self.world = Some(world);
                if !only_view {
                    ui.painter().hline(stage.x_range(), stage.bottom() + 0.5, border);
                    self.foot(ui, Rect::from_min_max(pos2(rect.left(), stage.bottom()), rect.max));
                }
            } else {
                let open = self.world.is_some().then(|| self.listed.clone());
                self.start.show(ui, &mut self.shell, rect.shrink(1.0), &self.recent, open, self.opening.is_some());
            }
            if !only_view {
                widgets::round_corners(ui.painter(), rect, 16.0, p.ground, border);
            }
            self.progress_card(ui, stage);
            if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
                ui.painter().rect(rect.shrink(10.0), 14.0, p.scrim, stroke(2.0, p.accent), StrokeKind::Inside);
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, if shown { "Drop to open or to add" } else { "Drop to open" }, regular(22.0), Color32::WHITE);
            }
            stage
        });
        self.toasts(ctx, stage.inner.right_bottom() - vec2(if shown { 64.0 } else { 14.0 }, 14.0));
        self.dialogs(ctx);
        self.wishes(ctx, frame);
        self.keep_settings(ctx);

        let title = match self.world.as_ref().filter(|_| shown).map(|w| w.layers.as_slice()) {
            Some([one]) => format!("{} – PointCloud View", one.name()),
            Some([first, rest @ ..]) => format!("{} and {} more – PointCloud View", first.name(), rest.len()),
            _ => NAME.to_string(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        self.shell.speed.goes_on = ctx.has_requested_repaint();
    }

    fn on_exit(&mut self) {
        source::memory::ENDING.store(true, Ordering::Relaxed);
        system::hide_windows();
        self.world.iter_mut().flat_map(|w| &mut w.layers).for_each(|l| l.notes.save_now());
        if let Some(w) = self.world.as_ref().filter(|_| self.recent.contains(&self.listed)) {
            Left::of(w).store(&self.listed);
        }
        // a picture that is still being written
        if let Some(w) = self.writing.take() {
            let _ = w.recv_timeout(Duration::from_secs(20));
        }
        self.shell.settings.save();
        if self.restart {
            // the address of a private link is not shown to other programs
            let open = if self.world.is_some() && !self.listed.iter().any(Location::has_query) { self.listed.as_slice() } else { &[] };
            update::start_again(&open.iter().map(|l| l.to_string()).collect::<Vec<_>>());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_come_with_the_beat_of_the_screen() {
        const PERIOD: f64 = 10.0;
        let ms = |v: f64| Duration::from_secs_f64(v / 1000.0);
        // times between pictures. The program needs `own` ms for each and the card `busy` ms.
        let gaps = |own: &dyn Fn(usize) -> f64, busy: &dyn Fn(usize) -> f64| {
            let (mut beat, mut now, mut last, mut all) = (Beat::default(), 3.0f64, None, Vec::new());
            for i in 0..400 {
                let since = last.map_or(100.0, |l| now - l);
                beat.adapt(if last.is_some() { f64::max(busy(i), since) } else { busy(i) } / PERIOD);
                let next = PERIOD - now % PERIOD;
                now += Beat::pause(ms(since), ms(next), ms(PERIOD), beat.each).as_secs_f64() * 1000.0;
                all.extend(last.map(|l| now - l));
                last = Some(now);
                now += own(i);
            }
            all
        };
        let even = |all: &[f64], gap: f64| all[20..].iter().all(|g| (g - gap).abs() < 0.01);
        for (own, busy, gap) in [(0.5, 2.0, 10.0), (4.0, 9.0, 10.0), (1.0, 14.0, 20.0), (3.0, 25.0, 30.0), (12.0, 1.0, 20.0)] {
            let all = gaps(&|_| own, &|_| busy);
            assert!(even(&all, gap), "{own} {busy}: {all:?}");
        }
        // right at the border between one refresh and two, or with a picture now and then that takes the program longer,
        // all get the same time
        assert!(even(&gaps(&|_| 1.0, &|i| if i % 3 == 0 { 9.8 } else { 9.2 }), 20.0));
        assert!(even(&gaps(&|i| if i % 4 == 0 { 12.0 } else { 3.0 }, &|_| 2.0), 20.0));
        // a single late one changes nothing, and when it is quick again for a while, so are the pictures
        assert!(even(&gaps(&|i| if i == 200 { 14.0 } else { 3.0 }, &|_| 2.0)[..180], 10.0));
        let once = gaps(&|i| if i == 200 { 14.0 } else { 3.0 }, &|_| 2.0);
        assert_eq!(once[20..].iter().filter(|g| **g > 10.1).count(), 1);
        assert!(even(&gaps(&|_| 1.0, &|i| if i < 100 { 15.0 } else { 5.0 })[200..], 10.0));
        // where the program itself is very slow, it doesn't wait on top of that
        assert!(gaps(&|_| 57.0, &|_| 5.0)[1..].iter().all(|g| *g < 57.1));
    }
}
