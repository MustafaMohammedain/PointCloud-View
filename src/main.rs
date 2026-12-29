#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod camera;
mod cloud;
mod colour;
mod findings;
mod icons;
mod lod;
mod octree;
mod packed;
mod panels;
mod picture;
mod profile_view;
mod renderer;
mod settings;
mod source;
mod stream;
mod system;
mod text;
mod theme;
mod tools;
mod view3d;
mod widgets;

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{anyhow, Result};
use eframe::egui_wgpu::{wgpu, WgpuSetup, WgpuSetupCreateNew};

use octree::VoxelKey;
use settings::Settings;
use source::location::Location;

/// Set when the connection to the graphics card is gone. Often the library then ends the program at once.
static CARD_LOST: AtomicBool = AtomicBool::new(false);
const CARD_LOST_TEXT: &str = "The connection to the graphics card is lost. That happens when its driver starts again, for example after an update or after a picture that took too long.\n\nPlease start PointCloud View again. If it happens often, set \"Points at once\" in the Display tab to a lower value.";

/// Texts of a windowed program go nowhere unless it is connected to the console it was started from.
#[cfg(windows)]
fn attach_console() {
    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(process: u32) -> i32;
    }
    const PARENT: u32 = u32::MAX;
    unsafe { AttachConsole(PARENT) };
}

#[cfg(not(windows))]
fn attach_console() {}

fn icon() -> eframe::egui::IconData {
    eframe::egui::IconData { rgba: include_bytes!("../assets/icon_64.rgba").to_vec(), width: 64, height: 64 }
}

fn show_error(text: &str) {
    rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("PointCloud View").set_description(text).show();
}

/// Prints what is known about a cloud, for scripts and for a quick look.
fn print_info(location: &Location) -> Result<()> {
    let start = Instant::now();
    let source = source::open(location, &source::Progress::default())?;
    let opened = start.elapsed().as_secs_f64();
    let i = source.info();
    let start = Instant::now();
    let root = source.decode(VoxelKey::ROOT)?;
    let read = start.elapsed().as_secs_f64();
    println!("Cloud:         {}", i.location);
    println!("Format:        {}", i.format_label);
    println!("Points:        {}", text::grouped(i.point_count));
    println!("Coordinates:   {}", if i.crs.is_empty() { "no coordinate system".into() } else { i.crs.label() });
    println!("Lower corner:  {:.3}, {:.3}, {:.3}", i.bounds.min.x, i.bounds.min.y, i.bounds.min.z);
    println!("Upper corner:  {:.3}, {:.3}, {:.3}", i.bounds.max.x, i.bounds.max.y, i.bounds.max.z);
    let (nodes, levels) = (source.tree().len(), source.max_level() as usize + 1);
    println!("Octree:        {} node{}, {levels} level{}", text::grouped(nodes as u64), text::s(nodes), text::s(levels));
    println!("Opened in:     {}", text::duration(opened));
    println!("First node:    {} points in {}", text::grouped(root.points.len() as u64), text::duration(read));
    i.notes.iter().for_each(|n| println!("Note:          {n}"));
    Ok(())
}

/// Writes crashes to a file and tells about them. Threads that read points report theirs in the window instead.
fn watch_for_crashes() {
    std::panic::set_hook(Box::new(|info| {
        if std::thread::current().name() == Some(stream::THREAD_NAME) {
            return;
        }
        let text = format!("PointCloud View {}\n{}\n{info}\n", env!("CARGO_PKG_VERSION"), findings::now());
        let folder = system::settings_folder();
        let _ = std::fs::create_dir_all(&folder);
        let log = folder.join("crash.log");
        let _ = std::fs::OpenOptions::new().create(true).append(true).open(&log).and_then(|mut f| f.write_all(text.as_bytes()));
        eprintln!("{text}");
        if CARD_LOST.load(Ordering::Relaxed) {
            return show_error(CARD_LOST_TEXT);
        }
        show_error(&format!("PointCloud View has to close because of an error.\n\n{info}\n\nDetails: {}", log.display()));
    }));
}

fn graphics() -> eframe::egui_wgpu::WgpuConfiguration {
    let setup = WgpuSetupCreateNew {
        instance_descriptor: wgpu::InstanceDescriptor {
            // on Windows this is Vulkan; with OpenGL the points would not appear
            backends: wgpu::Backends::PRIMARY,
            ..Default::default()
        },
        // the fast card of a laptop with two
        power_preference: wgpu::PowerPreference::HighPerformance,
        device_descriptor: Arc::new(|adapter| wgpu::DeviceDescriptor {
            label: Some("PointCloud View"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits {
                max_texture_dimension_2d: adapter.limits().max_texture_dimension_2d.min(16_384),
                ..Default::default()
            },
            memory_hints: wgpu::MemoryHints::Performance,
        }),
        ..Default::default()
    };
    eframe::egui_wgpu::WgpuConfiguration { wgpu_setup: WgpuSetup::CreateNew(setup), ..Default::default() }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).filter(|a| !a.trim().is_empty()).collect();
    match args.first().map(String::as_str) {
        Some("--help" | "-h" | "/?") => {
            attach_console();
            println!("PointCloud View {}\n", env!("CARGO_PKG_VERSION"));
            println!("  \"PointCloud View.exe\" [file, Potree folder or web address]");
            println!("  \"PointCloud View.exe\" --info <file, Potree folder or web address>");
            return Ok(());
        }
        Some("--info") => {
            attach_console();
            let cloud = args.get(1).ok_or_else(|| anyhow!("Usage: --info <file, Potree folder or web address>"))?;
            return print_info(&Location::parse(cloud));
        }
        _ => {}
    }
    watch_for_crashes();

    let settings = Settings::load();
    const LEAST: [f32; 2] = [900.0, 580.0];
    let [w, h] = settings.window.map_or([1440.0, 880.0], |[w, h]| [w.max(LEAST[0]), h.max(LEAST[1])]);
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("PointCloud View")
            .with_inner_size([w, h])
            .with_min_inner_size(LEAST)
            .with_maximized(settings.maximized)
            .with_drag_and_drop(true)
            .with_icon(icon()),
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: graphics(),
        ..Default::default()
    };
    let first = args.first().map(|a| Location::parse(a));
    let run = eframe::run_native("PointCloud View", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, settings, first)))));
    run.map_err(|e| {
        show_error(&format!("PointCloud View could not start.\n\n{e}\n\nIt needs a graphics card with a Vulkan driver. The current drivers from NVIDIA, AMD and Intel contain it. In a remote desktop session it can be missing."));
        anyhow!("{e}")
    })
}
