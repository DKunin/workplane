mod editor;
mod model;
mod viewport;

use eframe::{egui, egui_wgpu::wgpu};

fn main() -> eframe::Result {
    let path = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
        .expect("valid bundled app icon");
    eframe::run_native(
        "Workplane",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([1120., 740.])
                .with_min_inner_size([800., 540.])
                .with_icon(icon),
            renderer: eframe::Renderer::Wgpu,
            depth_buffer: 32,
            wgpu_options: eframe::egui_wgpu::WgpuConfiguration {
                wgpu_setup: eframe::egui_wgpu::WgpuSetup::CreateNew(
                    eframe::egui_wgpu::WgpuSetupCreateNew {
                        instance_descriptor: wgpu::InstanceDescriptor {
                            backends: wgpu::Backends::METAL,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                ),
                ..Default::default()
            },
            ..Default::default()
        },
        Box::new(move |cc| {
            viewport::initialize(cc.wgpu_render_state.as_ref().expect("wgpu renderer"));
            Ok(Box::new(editor::Editor::new(&cc.egui_ctx, path)))
        }),
    )
}
