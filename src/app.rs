//! The window: top bar, start page, messages and dialogs, and what happens between an address and an open cloud.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, Key, Layout, Margin, Modifiers, Rect, Sense, StrokeKind, Ui};
use eframe::egui_wgpu::wgpu;

use crate::camera::{room, Preset};
use crate::cloud::{Cloud, Tool};
use crate::colour::{Colours, Ramp};
use crate::findings::{Finding, Project};
use crate::icons::{self, Icon};
use crate::renderer::Renderer;
use crate::settings::{self, Settings};
use crate::source::location::Location;
use crate::source::{self, PointSource, Progress};
use crate::theme::{self, light, medium, regular, semibold, stroke, Palette};
use crate::tools::Measurement;
use crate::widgets::{self, Button, Kind};
use crate::{panels, picture, profile_view, text, view3d};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Tab {
    Data,
    Display,
    Findings,
    Tools,
    Stats,
}

pub enum ToastAction {
    RestoreFinding(usize, Box<Finding>),
    RestoreMeasurements(Vec<Measurement>),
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
}

impl Speed {
    /// `follows` is true if this picture was asked for right after the last one, and not by an event some time later.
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

/// What all parts of the window share.
pub struct Shell {
    pub settings: Settings,
    pub p: Palette,
    pub tool: Tool,
    pub tab: Tab,
    pub colour_table: Arc<[u32]>,
    table_ramp: Ramp,
    /// The title of a new finding gets the keyboard.
    pub focus_title: bool,
    pub speed: Speed,
    /// Name of the graphics card and how it is used.
    pub card: (String, String),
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

    /// Opens the panel at a tab.
    pub fn show(&mut self, tab: Tab) {
        self.tab = tab;
        self.settings.panel = true;
    }
}

enum Dialog {
    Keys,
    Link,
    /// A cloud could not be opened.
    Problem { title: String, text: String },
    /// The window is closing, but the findings could not be saved.
    Unsaved,
}

type Opened = (Arc<dyn PointSource>, Project);

/// A cloud that is being opened in the background.
struct Opening {
    location: Location,
    progress: Arc<Progress>,
    result: Receiver<Result<Opened, String>>,
    since: Instant,
}

/// What the graphics card has complained about since the last picture.
#[derive(Default)]
struct Complaints {
    full: bool,
    other: Option<String>,
}

/// What a file dialog was opened for.
enum Asked {
    Open,
    Picture,
}

pub struct App {
    shell: Shell,
    cloud: Option<Box<Cloud>>,
    opening: Option<Opening>,
    dialog: Option<Dialog>,
    link: String,
    recent: Vec<Location>,
    asked: Option<(Asked, Receiver<Option<PathBuf>>)>,
    /// Where the last picture was saved.
    pictures: Option<PathBuf>,
    /// A picture that is being written.
    writing: Option<Receiver<Result<PathBuf, String>>>,
    saved: Settings,
    save_at: Option<Instant>,
    complaints: Arc<Mutex<Complaints>>,
    title: String,
    started: Instant,
    /// The window closes although the findings are not saved.
    closing: bool,
    /// The new cloud has not been shown yet.
    fit_new: bool,
    focus_link: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, settings: Settings, first: Option<Location>) -> Self {
        cc.egui_ctx.set_fonts(theme::fonts());
        theme::apply(&cc.egui_ctx, settings.theme);
        let complaints = Arc::new(Mutex::new(Complaints::default()));
        let mut card = (String::new(), String::new());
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
            let renderer = Renderer::new(&rs.device, rs.target_format);
            rs.renderer.write().callback_resources.insert(renderer);
            let info = rs.adapter.get_info();
            card = (info.name, format!("{:?}", info.backend));
        }
        let mut app = Self {
            shell: Shell {
                p: settings.theme.palette(),
                tool: Tool::Navigate,
                tab: Tab::Data,
                colour_table: Colours::table(settings.ramp),
                table_ramp: settings.ramp,
                focus_title: false,
                speed: Speed::default(),
                card,
                toasts: Vec::new(),
                settings: settings.clone(),
            },
            cloud: None,
            opening: None,
            dialog: None,
            link: String::new(),
            recent: settings::load_recent(),
            asked: None,
            pictures: None,
            writing: None,
            saved: settings,
            save_at: None,
            complaints,
            title: String::new(),
            started: Instant::now(),
            closing: false,
            fit_new: false,
            focus_link: false,
        };
        if let Some(l) = first {
            app.open(&cc.egui_ctx, l);
        }
        app
    }

    /// Opens a cloud in the background. The current one stays until the new one is there.
    fn open(&mut self, ctx: &egui::Context, location: Location) {
        if let Some(o) = &self.opening {
            o.progress.cancel();
        }
        let progress = Arc::new(Progress::default());
        progress.start("Opening", 0);
        let (send, result) = channel();
        let (from, tell, repaint) = (location.clone(), progress.clone(), ctx.clone());
        let work = move || {
            let open = || -> Result<Opened, String> {
                let source = source::open(&from, &tell).map_err(|e| format!("{e:#}"))?;
                let info = source.info();
                let project = Project::open(&info.location, &info.display_name);
                Ok((source, project))
            };
            let r = catch_unwind(AssertUnwindSafe(open)).unwrap_or_else(|_| Err("The file is damaged in a way that this program can't handle.".into()));
            let _ = send.send(r);
            repaint.request_repaint();
        };
        let thread = std::thread::Builder::new().name(crate::stream::THREAD_NAME.into()).spawn(work);
        match thread {
            Ok(_) => self.opening = Some(Opening { location, progress, result, since: Instant::now() }),
            Err(e) => self.shell.warn(format!("The cloud can't be opened: {e}")),
        }
        self.dialog = None;
    }

    /// Takes over a cloud that has finished opening.
    fn receive(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let Some(o) = &self.opening else { return };
        // progress is shown while it runs
        ctx.request_repaint_after(Duration::from_millis(50));
        let Ok(result) = o.result.try_recv() else { return };
        let Some(o) = self.opening.take() else { return };
        match result {
            Ok((source, project)) => {
                if let Some(old) = &mut self.cloud {
                    old.project.save_now();
                    if !old.project.is_saved() {
                        // they must not get lost with the old cloud
                        let info = old.source.info().clone();
                        old.project.move_to_documents(&info.location, &info.display_name);
                        old.project.save_now();
                        if !old.project.is_saved() {
                            let error = old.project.error.clone().unwrap_or_default();
                            let text = format!("{error}\n\nThey can't be written next to the cloud, nor in your documents. So this cloud stays open.");
                            self.dialog = Some(Dialog::Problem { title: "The findings are not saved".into(), text });
                            return;
                        }
                        let place = old.project.path.display();
                        self.shell.warn(format!("The findings of {} could not be saved next to it. They are in {place}", info.display_name));
                    }
                }
                let uploader = frame.wgpu_render_state().and_then(|rs| {
                    let mut r = rs.renderer.write();
                    let r = r.callback_resources.get_mut::<Renderer>()?;
                    r.forget();
                    Some(r.uploader())
                });
                let location = source.info().location.clone();
                settings::remember(&mut self.recent, &location);
                self.shell.tool = Tool::Navigate;
                self.cloud = Some(Box::new(Cloud::new(ctx, source, project, uploader, &self.shell.settings, o.since.elapsed())));
                self.fit_new = true;
            }
            Err(e) if e == "Cancelled" => self.shell.say("Cancelled"),
            Err(e) => {
                // gone files would stay at the top of the list for ever
                if o.location.path().is_some_and(|p| !p.exists()) {
                    self.recent.retain(|r| *r != o.location);
                    settings::save_recent(&self.recent);
                }
                self.dialog = Some(Dialog::Problem { title: format!("{} can't be opened", o.location.name()), text: e });
            }
        }
    }

    fn ask(&mut self, ctx: &egui::Context, frame: &eframe::Frame, what: Asked, folder: bool) {
        if self.asked.is_some() {
            return;
        }
        let mut d = rfd::FileDialog::new().set_parent(frame);
        let last = self.recent.iter().find_map(|l| l.path()).and_then(|p| p.parent()).filter(|p| p.is_dir());
        match what {
            Asked::Open => {
                if let Some(l) = last {
                    d = d.set_directory(l);
                }
                if !folder {
                    d = d.add_filter("Point clouds", &source::EXTENSIONS).add_filter("All files", &["*"]);
                }
            }
            Asked::Picture => {
                let beside = self.cloud.as_ref().and_then(|c| c.source.info().location.path()).and_then(|p| p.parent()).filter(|p| p.is_dir());
                if let Some(folder) = self.pictures.as_deref().or(beside) {
                    d = d.set_directory(folder);
                }
                let info = self.cloud.as_ref().map(|c| c.source.info());
                let name = info.map_or("picture".into(), |i| crate::findings::stem(&i.location, &i.display_name));
                d = d.set_file_name(format!("{name}.png")).add_filter("PNG picture", &["png"]);
            }
        }
        let (send, receive) = channel();
        let repaint = ctx.clone();
        let save = matches!(what, Asked::Picture);
        // in a thread of its own, or the window would freeze and forget which keys are down
        let run = move || {
            let answer = if save { d.save_file() } else if folder { d.pick_folder() } else { d.pick_file() };
            let _ = send.send(answer);
            repaint.request_repaint();
        };
        if std::thread::Builder::new().name("dialog".into()).spawn(run).is_ok() {
            self.asked = Some((what, receive));
        }
    }

    fn ask_link(&mut self) {
        self.dialog = Some(Dialog::Link);
        self.focus_link = true;
    }

    fn answers(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if let Some((_, r)) = &self.asked {
            match r.try_recv() {
                Ok(answer) => {
                    let what = self.asked.take().map(|a| a.0);
                    match (what, answer) {
                        (Some(Asked::Open), Some(path)) => self.open(ctx, Location::File(path)),
                        (Some(Asked::Picture), Some(path)) => self.save_picture(ctx, frame, path),
                        _ => {}
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.asked = None,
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
        let (Some(cloud), Some(rs)) = (&self.cloud, frame.wgpu_render_state()) else { return };
        match picture::take(rs, &self.shell, cloud) {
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
            if m.command && !m.alt {
                match key {
                    Key::O => self.ask(ctx, frame, Asked::Open, m.shift),
                    Key::L => self.ask_link(),
                    Key::S if self.cloud.is_some() => self.ask(ctx, frame, Asked::Picture, false),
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
            if key == Key::Backslash {
                self.shell.settings.panel = !self.shell.settings.panel;
                continue;
            }
            let Some(cloud) = &mut self.cloud else { continue };
            let shell = &mut self.shell;
            if m.shift {
                continue;
            }
            match key {
                Key::V => view3d::choose_tool(shell, cloud, Tool::Navigate),
                Key::P => view3d::choose_tool(shell, cloud, Tool::Inspect),
                Key::D => view3d::choose_tool(shell, cloud, Tool::Measure),
                Key::H => view3d::choose_tool(shell, cloud, Tool::Profile),
                Key::A => view3d::choose_tool(shell, cloud, Tool::Pin),
                Key::B => view3d::choose_tool(shell, cloud, Tool::Box),
                Key::C => view3d::toggle_clip(shell, cloud),
                Key::Z => view3d::toggle_slice(cloud),
                Key::O => view3d::toggle_parallel(cloud),
                Key::F | Key::R => cloud.fit(),
                Key::Num1 => cloud.look(Preset::Plan),
                Key::Num2 => cloud.look(Preset::Front),
                Key::Num3 => cloud.look(Preset::Side),
                Key::Delete if shell.tab == Tab::Findings && shell.settings.panel => {
                    if let Some(id) = cloud.finding.clone() {
                        panels::delete_finding(shell, cloud, &id);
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
        } else if writing {
            ctx.memory_mut(|m| m.stop_text_input());
        } else if let Some(cloud) = &mut self.cloud {
            if !cloud.escape() {
                self.shell.tool = Tool::Navigate;
            }
        }
    }

    /// Takes back the last removal that is still offered.
    fn undo(&mut self) {
        let last = self.shell.toasts.iter().rposition(|t| t.action.is_some());
        if let Some((_, a)) = last.and_then(|i| self.shell.toasts.remove(i).action) {
            self.act(a);
        }
    }

    fn act(&mut self, a: ToastAction) {
        let Some(cloud) = &mut self.cloud else { return };
        match a {
            ToastAction::RestoreFinding(at, f) => {
                cloud.finding = Some(f.id.clone());
                cloud.project.restore(at, *f);
            }
            ToastAction::RestoreMeasurements(all) => {
                let new = std::mem::take(&mut cloud.measurements);
                cloud.measurements = all.into_iter().chain(new).collect();
            }
        }
    }

    fn top_bar(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let p = self.shell.p;
        let bar = egui::Frame::NONE.fill(p.ground).inner_margin(Margin { left: 20, right: 14, top: 0, bottom: 0 });
        egui::TopBottomPanel::top("top").exact_height(58.0).frame(bar).show_separator_line(false).show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (r, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
                widgets::brand_mark(ui.painter(), r.center(), 16.0, p.dark);
                ui.add_space(5.0);
                ui.label(egui::RichText::new("PointCloud View").font(semibold(17.0)).color(p.text));
                if let Some(c) = &self.cloud {
                    // as many figures as there is room for beside the buttons
                    let mut room = ui.available_width() - 580.0;
                    ui.add_space(20.0);
                    let figures = [(c.source.info().point_count, "points"), (c.drawn_points as u64, "in view")];
                    for (i, (n, name)) in figures.into_iter().enumerate() {
                        room -= stat(ui, &p, &text::count(n), name, i == 0, room);
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::icon_button(ui, &p, Icon::Help, 36.0, false, "Keys and mouse (F1)").clicked() {
                        self.dialog = Some(Dialog::Keys);
                    }
                    let icon = if p.dark { Icon::Sun } else { Icon::Moon };
                    if widgets::icon_button(ui, &p, icon, 36.0, false, "Light or dark").clicked() {
                        self.shell.settings.theme = self.shell.settings.theme.other();
                        self.shell.p = self.shell.settings.theme.palette();
                        theme::apply(ctx, self.shell.settings.theme);
                    }
                    if self.cloud.is_some() {
                        let on = self.shell.settings.panel;
                        if widgets::icon_button(ui, &p, Icon::Panel, 36.0, on, "Show or hide the panel (\\)").clicked() {
                            self.shell.settings.panel = !on;
                        }
                        ui.add_space(4.0);
                        if Button::new("Picture").icon(Icon::Camera).height(34.0).show(ui, &p).on_hover_text("Save the view as a PNG file (Ctrl+S)").clicked() {
                            self.ask(ctx, frame, Asked::Picture, false);
                        }
                        self.open_buttons(ui, ctx, frame, 34.0);
                    }
                });
            });
        });
    }

    fn open_buttons(&mut self, ui: &mut Ui, ctx: &egui::Context, frame: &eframe::Frame, height: f32) {
        let p = self.shell.p;
        // right to left in the top bar, so the main one comes first
        let mut order = vec![0, 1, 2];
        if ui.layout().main_dir() == egui::Direction::RightToLeft {
            order.reverse();
        }
        let button = |ui: &mut Ui, text: &str, icon, kind, tip: &str| Button::new(text).icon(icon).kind(kind).height(height).show(ui, &p).on_hover_text(tip).clicked();
        for i in order {
            match i {
                0 if button(ui, "Open file", Icon::File, Kind::Primary, "COPC, LAS, LAZ, E57, PLY, PCD, PTS, PTX, XYZ, TXT, CSV (Ctrl+O)") => {
                    self.ask(ctx, frame, Asked::Open, false)
                }
                1 if button(ui, "Potree folder", Icon::Folder, Kind::Normal, "A folder made by PotreeConverter 2 (Ctrl+Shift+O)") => {
                    self.ask(ctx, frame, Asked::Open, true)
                }
                2 if button(ui, "Link", Icon::Link, Kind::Normal, "A COPC file or Potree cloud on a web server (Ctrl+L)") => {
                    self.ask_link()
                }
                _ => {}
            }
        }
    }

    fn start_page(&mut self, ui: &mut Ui, ctx: &egui::Context, frame: &eframe::Frame, rect: Rect) {
        let p = self.shell.p;
        let t = self.started.elapsed().as_secs_f32();
        widgets::dot_field(ui.painter(), rect, t, if p.dark { Color32::from_rgb(0xB6, 0xC0, 0xCB) } else { p.control });
        // a cloud is coming, `progress_card` tells how far it is
        if self.opening.is_some() {
            return;
        }
        // calm, and only while somebody can see it
        if ctx.input(|i| i.focused) {
            ctx.request_repaint_after(Duration::from_millis(40));
        }
        let recent = self.recent.len().min(5) as f32;
        let height = 250.0 + if recent > 0.0 { 34.0 + recent * 38.0 } else { 0.0 };
        let place = Rect::from_center_size(rect.center(), vec2(520.0f32.min(rect.width() - 24.0), height.min(rect.height() - 16.0)));
        let mut open = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(place), |ui| {
            let card = egui::Frame::NONE.fill(p.glass).stroke(stroke(1.0, p.border)).corner_radius(16);
            card.show(ui, |ui| {
                ui.set_width(place.width());
                ui.vertical_centered(|ui| {
                    ui.add_space(22.0);
                    let (r, _) = ui.allocate_exact_size(vec2(58.0, 58.0), Sense::hover());
                    widgets::brand_mark(ui.painter(), r.center(), 27.0, p.dark);
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("Open a point cloud").font(regular(21.0)).color(p.text));
                    ui.add_space(3.0);
                    ui.label(egui::RichText::new("COPC and Potree clouds of any size open at once.\nLAS, LAZ, E57, PLY, PCD and text files are read first.").font(regular(13.0)).color(p.muted));
                    ui.add_space(12.0);
                });
                // in the middle, with the width that they had in the last picture
                let id = ui.id().with("open buttons");
                let width = ui.data(|d| d.get_temp(id)).unwrap_or(321.0f32);
                let now = ui.horizontal(|ui| {
                    ui.add_space(((place.width() - width) * 0.5).max(8.0));
                    ui.scope(|ui| self.open_buttons(ui, ctx, frame, 34.0)).response.rect.width()
                });
                ui.data_mut(|d| d.insert_temp(id, now.inner));
                ui.add_space(8.0);
                ui.vertical_centered(|ui| {
                    ui.label(egui::RichText::new("Or drop a file or folder anywhere on this window.").font(regular(12.0)).color(p.faint));
                });
                ui.add_space(14.0);
                if self.recent.is_empty() {
                    return;
                }
                ui.spacing_mut().item_spacing.y = 0.0;
                for l in self.recent.iter().take(5) {
                    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
                    ui.painter().hline(r.x_range(), r.top(), stroke(1.0, p.rule));
                    if response.hovered() {
                        ui.painter().rect_filled(r, 0.0, p.hover);
                    }
                    icons::paint(ui.painter(), if l.is_url() { Icon::Link } else { Icon::Cube }, pos2(r.left() + 28.0, r.center().y), 16.0, p.muted);
                    let line = |text: String, font, colour, room: f32| {
                        let mut job = egui::text::LayoutJob::simple_singleline(text, font, colour);
                        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
                        ui.fonts(|f| f.layout_job(job))
                    };
                    let name = line(l.name(), medium(12.8), p.text, r.width() * 0.52);
                    let width = name.size().x;
                    ui.painter().galley(pos2(r.left() + 46.0, r.center().y - name.size().y * 0.5), name, p.text);
                    let folder = line(l.folder().to_string(), regular(11.6), p.faint, r.width() - width - 82.0);
                    ui.painter().galley(pos2(r.right() - 16.0 - folder.size().x, r.center().y - folder.size().y * 0.5), folder, p.faint);
                    if response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(l.to_string()).clicked() {
                        open = Some(l.clone());
                    }
                }
            });
        });
        if let Some(l) = open {
            self.open(ctx, l);
        }
    }

    fn progress_card(&mut self, ui: &mut Ui, rect: Rect) {
        let Some(o) = &self.opening else { return };
        // most clouds open faster than a message can be read
        if o.since.elapsed() < Duration::from_millis(250) {
            return;
        }
        let p = self.shell.p;
        let (stage, share) = o.progress.state();
        let place = Rect::from_center_size(rect.center(), vec2(380.0, 128.0));
        ui.interact(place, ui.id().with("progress"), Sense::click_and_drag());
        ui.painter().rect(place, 16.0, p.card, stroke(1.0, p.border), StrokeKind::Inside);
        let mut cancel = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(place.shrink2(vec2(20.0, 16.0))), |ui| {
            ui.add(egui::Label::new(egui::RichText::new(o.location.name()).font(medium(14.0)).color(p.text)).truncate());
            let mut text = stage.to_string();
            if let Some(s) = share {
                text += &format!("  {:.0} %", s * 100.0);
            }
            ui.label(egui::RichText::new(text).font(regular(12.5)).color(p.muted));
            ui.add_space(3.0);
            let width = ui.available_width();
            widgets::progress(ui, &p, share, width);
            ui.add_space(3.0);
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                cancel = Button::new("Cancel").kind(Kind::Ghost).show(ui, &p).clicked();
            });
        });
        if cancel {
            o.progress.cancel();
            // a slow server doesn't have to be waited for
            if o.location.is_url() {
                self.opening = None;
            }
        }
    }

    fn foot(&self, ui: &mut Ui, rect: Rect) {
        let (p, Some(c)) = (self.shell.p, &self.cloud) else { return };
        let unit = c.unit();
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(16.0, 0.0))).layout(Layout::left_to_right(Align::Center)));
        let word = |ui: &mut Ui, t: String, font, colour| ui.add(egui::Label::new(egui::RichText::new(t).font(font).color(colour)).truncate());
        ui.spacing_mut().item_spacing.x = 7.0;
        match &c.hover {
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
            let (waiting, busy) = c.stream.pending();
            if waiting + busy > 0 {
                ui.add(egui::Spinner::new().size(12.0).color(p.muted));
                let n = waiting + busy;
                word(ui, format!("Reading {n} node{}", text::s(n)), regular(11.8), p.muted);
                ui.add_space(8.0);
            }
            let crs = c.source.info().crs.label();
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
        let mut open = None;
        match dialog {
            Dialog::Keys => {
                let r = modal.show(ctx, |ui| {
                    ui.set_width(660.0f32.min(ctx.screen_rect().width() - 90.0));
                    title(ui, "Keys and mouse");
                    ui.columns(2, |c| {
                        for (ui, list) in c.iter_mut().zip([&KEYS[..14], &KEYS[14..]]) {
                            egui::Grid::new(list.as_ptr()).num_columns(2).spacing([14.0, 6.0]).show(ui, |ui| {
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
                    ui.add_space(12.0);
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| close = Button::new("Close").height(34.0).show(ui, &p).clicked());
                });
                close |= r.should_close();
            }
            Dialog::Link => {
                let r = modal.show(ctx, |ui| {
                    ui.set_width(520.0f32.min(ctx.screen_rect().width() - 90.0));
                    title(ui, "Open a link");
                    body(ui, "The address of a COPC file (.copc.laz) or of a Potree 2.0 folder. Only the parts that you look at are downloaded. Signed links from S3 and Azure work too.");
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
                        let go = ui.add_enabled_ui(usable, |ui| Button::new("Open").kind(Kind::Primary).height(34.0).show(ui, &p).clicked()).inner;
                        close = Button::new("Cancel").kind(Kind::Ghost).height(34.0).show(ui, &p).clicked();
                        if usable && (go || enter) {
                            open = Some(location);
                        }
                    });
                });
                close |= r.should_close();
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
                    title(ui, "The findings are not saved");
                    let error = self.cloud.as_ref().and_then(|c| c.project.error.clone()).unwrap_or_default();
                    let error = error.trim_start_matches("The findings are not saved: ");
                    body(ui, &format!("{error}\n\nThey can be kept in your documents instead. This program finds them there when you open the cloud again."));
                    ui.add_space(14.0);
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        if Button::new("Keep in Documents").kind(Kind::Primary).height(34.0).show(ui, &p).clicked() {
                            if let Some(c) = &mut self.cloud {
                                let info = c.source.info().clone();
                                c.project.move_to_documents(&info.location, &info.display_name);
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
        if close {
            self.dialog = None;
        }
        if let Some(l) = open {
            self.open(ctx, l);
        }
    }

    fn listen_to_card(&mut self, ctx: &egui::Context) {
        if crate::CARD_LOST.load(Ordering::Relaxed) {
            // nothing can be drawn any more, so all that is left is to look after the findings
            if !self.closing {
                self.closing = true;
                if let Some(c) = &mut self.cloud {
                    c.project.save_now();
                    if !c.project.is_saved() {
                        let info = c.source.info().clone();
                        c.project.move_to_documents(&info.location, &info.display_name);
                    }
                }
                crate::show_error(crate::CARD_LOST_TEXT);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }
        let list = std::mem::take(&mut *self.complaints.lock().unwrap_or_else(|e| e.into_inner()));
        if list.full {
            self.shell.settings.memory = (self.shell.settings.memory * 0.5).max(256.0);
            self.shell.warn("The memory of the graphics card is full. Less of it is used for points from now on.");
        }
        if let Some(e) = list.other {
            self.shell.warn(format!("The graphics card reports: {e}"));
        }
    }

    /// Findings must not get lost when the window is closed.
    fn closing(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) || self.closing {
            return;
        }
        if let Some(c) = &mut self.cloud {
            c.project.save_now();
            if !c.project.is_saved() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.dialog = Some(Dialog::Unsaved);
            }
        }
    }

    fn keep_settings(&mut self, ctx: &egui::Context) {
        if let Some((size, maximized)) = ctx.input(|i| Some((i.viewport().inner_rect?.size(), i.viewport().maximized.unwrap_or(false)))) {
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
        if let Some(path) = files.iter().find_map(|f| f.path.clone()) {
            if files.len() > 1 {
                self.shell.say("One cloud at a time: only the first of the files is opened.");
            }
            self.open(ctx, Location::File(path));
        }
        // a copied address can be pasted right into the window
        let writing = ctx.memory(|m| m.focused().is_some()) || self.dialog.is_some();
        if let Some(l) = text.filter(|_| !writing).map(|t| Location::parse(&t)).filter(|l| l.is_url()) {
            self.open(ctx, l);
        }
    }
}

const KEYS: [(&str, &str); 28] = [
    ("Drag", "Turn the view around that point"),
    ("Right_drag", "Move (or Shift and drag)"),
    ("Wheel", "Zoom to the cursor"),
    ("Double-click", "Put a point in the middle"),
    ("Arrow_keys", "Move"),
    ("Page_Up Page_Down", "Zoom"),
    ("F", "Show the whole cloud"),
    ("1 2 3", "Plan, front, side"),
    ("O", "Parallel or perspective view"),
    ("Z", "Height slice on or off"),
    ("C", "Clipping box on or off"),
    ("\\", "Panel on or off"),
    ("Esc", "Step back"),
    ("F1", "This page"),
    ("V", "Navigate"),
    ("P", "Values of a point"),
    ("D", "Measure a distance"),
    ("H", "Profile between two points"),
    ("A", "Add a point finding"),
    ("B", "Add a box finding"),
    ("Del", "Delete the chosen finding"),
    ("Ctrl Z", "Take back a deletion"),
    ("Ctrl O", "Open a file"),
    ("Ctrl Shift O", "Open a Potree folder"),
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
        self.shell.speed.frame(ctx.requested_repaint_last_pass());
        self.closing(ctx);
        self.receive(ctx, frame);
        self.answers(ctx, frame);
        self.dropped(ctx);
        self.keys(ctx, frame);
        self.listen_to_card(ctx);
        if self.shell.settings.ramp != self.shell.table_ramp {
            self.shell.table_ramp = self.shell.settings.ramp;
            self.shell.colour_table = Colours::table(self.shell.settings.ramp);
        }
        if let Some(c) = &mut self.cloud {
            c.tick(ctx, &mut self.shell);
        }

        let p = self.shell.p;
        self.top_bar(ctx, frame);
        let ground = |left, right, bottom| egui::Frame::NONE.fill(p.ground).inner_margin(Margin { left, right, top: 0, bottom });
        let card = |ui: &mut Ui| {
            let r = ui.max_rect();
            ui.painter().rect(r, 16.0, p.card, stroke(1.0, p.border), StrokeKind::Inside);
            ui.set_clip_rect(r.shrink(1.0));
        };
        if let (Some(cloud), true) = (&mut self.cloud, self.shell.settings.panel) {
            egui::SidePanel::right("panel").exact_width(374.0).resizable(false).show_separator_line(false).frame(ground(12, 14, 14)).show(ctx, |ui| {
                card(ui);
                panels::show(ui, &mut self.shell, cloud);
            });
        }
        let gap = if self.cloud.is_some() && self.shell.settings.panel { 0 } else { 14 };
        if let Some(cloud) = self.cloud.as_mut().filter(|c| c.profile.is_some() && c.profile_view.open) {
            egui::TopBottomPanel::bottom("profile").resizable(true).show_separator_line(false).default_height(250.0).height_range(150.0..=560.0).frame(ground(14, gap, 14)).show(ctx, |ui| {
                card(ui);
                profile_view::show(ui, &mut self.shell, cloud);
            });
        }
        let below = if self.cloud.as_ref().is_some_and(|c| c.profile.is_some() && c.profile_view.open) { 12 } else { 14 };
        let shown = egui::CentralPanel::default().frame(ground(14, gap, below)).show(ctx, |ui| {
            let rect = ui.max_rect();
            ui.painter().rect_filled(rect, 16.0, p.card);
            let border = stroke(1.0, p.border);
            let mut stage = rect;
            if let Some(mut cloud) = self.cloud.take() {
                stage.set_bottom(rect.bottom() - 34.0);
                if std::mem::take(&mut self.fit_new) {
                    cloud.camera.fit(room(glam::dvec2(stage.width() as f64, stage.height() as f64)), false);
                }
                // the picture of the points has square corners, so the two at the top are painted over
                view3d::show(ui, &mut self.shell, &mut cloud, stage);
                self.cloud = Some(cloud);
                ui.painter().hline(stage.x_range(), stage.bottom() + 0.5, border);
                self.foot(ui, Rect::from_min_max(pos2(rect.left(), stage.bottom()), rect.max));
            } else {
                self.start_page(ui, ctx, frame, rect.shrink(1.0));
            }
            widgets::round_corners(ui.painter(), rect, 16.0, p.ground, border);
            self.progress_card(ui, stage);
            if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
                ui.painter().rect(rect.shrink(10.0), 14.0, p.scrim, stroke(2.0, p.accent), StrokeKind::Inside);
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Drop to open", regular(22.0), Color32::WHITE);
            }
            stage
        });
        self.toasts(ctx, shown.inner.right_bottom() - vec2(if self.cloud.is_some() { 64.0 } else { 14.0 }, 14.0));
        self.dialogs(ctx);
        self.keep_settings(ctx);

        let title = match &self.cloud {
            Some(c) => format!("{} – PointCloud View", c.source.info().display_name),
            None => "PointCloud View".to_string(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    fn on_exit(&mut self) {
        if let Some(c) = &mut self.cloud {
            c.project.save_now();
        }
        // a picture that is still being written
        if let Some(w) = self.writing.take() {
            let _ = w.recv_timeout(Duration::from_secs(20));
        }
        self.shell.settings.save();
    }
}
