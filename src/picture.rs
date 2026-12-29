//! Saves the view as a PNG file, with everything that is marked in it and with twice as many pixels as on the screen.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use eframe::egui::{self, pos2, vec2, Align2, Rect};
use eframe::egui_wgpu::{self, wgpu};

use crate::app::Shell;
use crate::cloud::{backdrop, Cloud, Tool};
use crate::renderer::{Picture, Renderer};
use crate::theme;
use crate::view3d::{legend, marks, Overlay};
use crate::widgets;

/// Longest side that every graphics card supports.
const LONGEST: f64 = 8192.0;

pub struct Image {
    pub size: [u32; 2],
    pub rgba: Vec<u8>,
}

/// Makes the picture. The caller writes it, which takes longer.
pub fn take(rs: &egui_wgpu::RenderState, shell: &Shell, cloud: &Cloud) -> Result<Image> {
    let view = cloud.view.as_ref().context("There is nothing to see yet")?;
    let scale = (LONGEST / view.size.max_element()).min(2.0);
    let (scene, view) = cloud
        .picture(&shell.settings, backdrop(&shell.settings), &shell.colour_table, scale)
        .context("There is nothing to see yet")?;
    let size = scene.size;
    let picture = Picture::new(&rs.device, size);
    let target = picture.view();
    rs.renderer.write().callback_resources.get_mut::<Renderer>().context("The graphics card is not ready")?.draw_into(
        &rs.device,
        &rs.queue,
        &scene,
        &target,
    );

    // the marks and the scale, drawn by a second window that exists only in memory
    let density = (cloud.density * scale) as f32;
    let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(size[0] as f32, size[1] as f32) / density);
    let ctx = egui::Context::default();
    ctx.set_fonts(theme::fonts());
    theme::apply(&ctx, shell.settings.theme);
    ctx.set_pixels_per_point(density);
    let mut renderer = egui_wgpu::Renderer::new(&rs.device, wgpu::TextureFormat::Rgba8Unorm, None, 1, false);
    let input = || egui::RawInput { screen_rect: Some(area), ..Default::default() };
    // the first pass only sets the resolution
    let mut shapes = Vec::new();
    for last in [false, true] {
        let out = ctx.run(input(), |ctx| {
            if !last {
                return;
            }
            let painter = ctx.layer_painter(egui::LayerId::background());
            let o = Overlay { painter: &painter, view: &view, origin: area.min, density: density as f64, p: &shell.p };
            marks(&o, cloud, Tool::Navigate, false);
            let inner = area.shrink(12.0);
            let upp = cloud.camera.metres_per_point(area.height() as f64);
            let exact = cloud.camera.parallel && cloud.camera.is_plan();
            let end = widgets::scale_bar(&painter, &shell.p, inner.left_bottom(), upp, exact, cloud.unit());
            legend(&painter, &shell.p, cloud, pos2(end + 8.0, inner.bottom()));
            widgets::compass(&painter, &shell.p, inner.right_bottom() - vec2(20.0, 20.0), cloud.camera.pose.yaw, false);
            if cloud.source.info().thinned > 1 {
                let text = format!("1 of {} points", cloud.source.info().thinned);
                painter.text(inner.right_top(), Align2::RIGHT_TOP, text, theme::regular(12.0), shell.p.muted);
            }
        });
        for (id, delta) in &out.textures_delta.set {
            renderer.update_texture(&rs.device, &rs.queue, *id, delta);
        }
        shapes = out.shapes;
    }
    let jobs = ctx.tessellate(shapes, density);
    let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: size, pixels_per_point: density };
    let mut encoder = rs.device.create_command_encoder(&Default::default());
    let mut buffers = renderer.update_buffers(&rs.device, &rs.queue, &mut encoder, &jobs, &screen);
    {
        let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("marks"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        renderer.render(&mut pass.forget_lifetime(), &jobs, &screen);
    }
    buffers.push(encoder.finish());
    rs.queue.submit(buffers);
    Ok(Image { size, rgba: picture.read(&rs.device, &rs.queue)? })
}

/// What is written is a PNG file, so that is what it is called. If this changes the name that was chosen, it doesn't
/// replace a file that nobody was asked about.
fn png_name(path: &Path) -> PathBuf {
    let ending = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if ending == "png" {
        return path.to_path_buf();
    }
    let mut name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    if ["jpg", "jpeg", "bmp", "gif", "tif", "tiff", "webp"].contains(&ending.as_str()) {
        name.truncate(name.len() - ending.len() - 1);
    }
    let free = |n: u32| path.with_file_name(if n == 1 { format!("{name}.png") } else { format!("{name} ({n}).png") });
    (1..1000).map(free).find(|p| !p.exists()).unwrap_or_else(|| free(1))
}

pub fn write(path: &Path, image: Image) -> Result<PathBuf> {
    let path = png_name(path);
    let [w, h] = image.size;
    let rgb: Vec<u8> = image.rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    let picture = image::RgbImage::from_raw(w, h, rgb).context("The picture has a wrong size")?;
    let mut data = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut data, image::ImageFormat::Png)?;
    crate::system::write_safely(&path, data.get_ref())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_called_png_and_replace_nothing_unasked() {
        let folder = std::env::temp_dir().join(format!("pcv-names-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let name = |n: &str| png_name(&folder.join(n)).file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(name("a.png"), "a.png");
        assert_eq!(name("a.PNG"), "a.PNG");
        assert_eq!(name("a.jpg"), "a.png");
        assert_eq!(name("survey 12.05.2026"), "survey 12.05.2026.png");
        std::fs::write(folder.join("a.png"), "x").unwrap();
        assert_eq!((name("a"), name("a.jpeg"), name("a.png")), ("a (2).png".into(), "a (2).png".into(), "a.png".into()));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
