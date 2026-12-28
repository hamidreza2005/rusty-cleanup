#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod theme;
mod views;

use eframe::egui;

fn main() -> eframe::Result {
    let data_dir = rusty_cleanup_core::platform::app_data_dir();
    // `rusty-cleanup.exe D:\Games` starts by scanning that folder.
    let folder = std::env::args_os().nth(1).and_then(|f| std::path::absolute(f).ok());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Rusty Cleanup")
            .with_inner_size([1240.0, 800.0])
            .with_min_inner_size([920.0, 560.0])
            .with_icon(icon()),
        persistence_path: data_dir.as_ref().map(|d| d.join("settings.ron")),
        ..Default::default()
    };
    eframe::run_native("Rusty Cleanup", options, Box::new(|cc| Ok(Box::new(app::App::new(cc, data_dir, folder)))))
}

/// A little treemap, drawn here so there is no image file to ship.
fn icon() -> egui::IconData {
    const SIZE: usize = 64;
    let blocks: [(std::ops::Range<usize>, std::ops::Range<usize>, [u8; 3]); 4] = [
        (4..36, 4..60, [0x25, 0x7d, 0xe0]),
        (39..60, 4..30, [0xf4, 0x72, 0x30]),
        (39..60, 33..47, [0x00, 0xb8, 0x94]),
        (39..60, 50..60, [0xf2, 0xa6, 0x00]),
    ];
    let mut rgba = vec![0; SIZE * SIZE * 4];
    for (xs, ys, [r, g, b]) in blocks {
        for y in ys {
            for x in xs.clone() {
                rgba[(y * SIZE + x) * 4..][..4].copy_from_slice(&[r, g, b, 255]);
            }
        }
    }
    egui::IconData { rgba, width: SIZE as u32, height: SIZE as u32 }
}
