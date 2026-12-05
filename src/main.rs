#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app_data;
mod dense_mesh;
mod dice;
mod dice_dialog;
mod editor;
mod font_library;
mod lettering;
mod model;
mod svg;
mod viewport;

use eframe::{egui, egui_wgpu::wgpu};

fn main() -> eframe::Result {
    let path = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
        .expect("valid bundled app icon");
    let result = eframe::run_native(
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
                            backends: if cfg!(target_os = "macos") {
                                wgpu::Backends::METAL
                            } else {
                                wgpu::Backends::DX12 | wgpu::Backends::VULKAN
                            },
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
    );
    #[cfg(windows)]
    if let Err(error) = &result {
        rfd::MessageDialog::new()
            .set_title("Workplane could not start")
            .set_description(error.to_string())
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
    result
}
