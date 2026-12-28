use super::{bar, size, warn};
use crate::app::{Action, ScanJob, Scanned};
use eframe::egui::{self, Ui};
use rusty_cleanup_core::drives::Drive;
use rusty_cleanup_core::format;
use std::sync::atomic::Ordering::Relaxed;

pub fn show(
    ui: &mut Ui,
    drives: &[Drive],
    scan: Option<&ScanJob>,
    data: Option<&Scanned>,
    elevated: bool,
    actions: &mut Vec<Action>,
) {
    ui.horizontal_wrapped(|ui| {
        for d in drives {
            ui.group(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(210.0);
                    ui.horizontal(|ui| {
                        ui.strong(d.mount.display().to_string());
                        ui.weak(format!("{} {}", d.label, d.file_system));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add_enabled(scan.is_none(), egui::Button::new("Scan")).clicked() {
                                actions.push(Action::Scan(d.mount.clone()));
                            }
                        });
                    });
                    bar(ui, d.used() as f32 / d.total as f32);
                    ui.label(format!("{} used, {} free", size(d.used()), size(d.free)));
                });
            });
        }
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                if ui.add_enabled(scan.is_none(), egui::Button::new("Scan a folder…")).clicked() {
                    actions.push(Action::PickFolder);
                }
                if elevated {
                    ui.weak("Running as administrator");
                } else if ui
                    .button("Restart as administrator")
                    .on_hover_text("Lets the scan see folders that are off limits to normal programs")
                    .clicked()
                {
                    actions.push(Action::RestartElevated);
                }
            });
            match (scan, data) {
                (Some(job), _) => progress(ui, job, actions),
                (None, Some(d)) => summary(ui, d),
                (None, None) => {}
            }
        });
    });
}

fn progress(ui: &mut Ui, job: &ScanJob, actions: &mut Vec<Action>) {
    let (files, bytes) = (job.progress.files.load(Relaxed), job.progress.bytes.load(Relaxed));
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label(format!(
            "Scanning {}: {} files, {}, {} s",
            job.root.display(),
            format::count(files),
            size(bytes),
            job.started.elapsed().as_secs()
        ));
        if ui.button("Stop").clicked() {
            actions.push(Action::StopScan);
        }
    });
    if let Some(expected) = job.expected {
        ui.allocate_ui(egui::vec2(360.0, 8.0), |ui| bar(ui, bytes as f32 / expected as f32));
    }
    ui.add(egui::Label::new(egui::RichText::new(job.progress.current().display().to_string()).weak()).truncate());
}

fn summary(ui: &mut Ui, d: &Scanned) {
    let root = d.tree.node(rusty_cleanup_core::Tree::ROOT);
    ui.label(format!(
        "{}: {} in {} files, scanned in {:.1} s",
        d.tree.root_path().display(),
        size(root.alloc),
        format::count(root.files.into()),
        d.took.as_secs_f32()
    ));
    ui.horizontal(|ui| {
        if !d.unreadable.is_empty() {
            let shown: Vec<String> =
                d.unreadable.iter().take(25).map(|&i| d.tree.path(i).display().to_string()).collect();
            let more = d.unreadable.len().saturating_sub(shown.len());
            let mut text = shown.join("\n");
            if more > 0 {
                text += &format!("\n…and {more} more");
            }
            let count = match d.unreadable.len() {
                1 => "1 folder".to_string(),
                n => format!("{} folders", format::count(n as u64)),
            };
            warn(ui, format!("{count} couldn't be read")).on_hover_text(text);
        }
        if let Some(drive) = &d.drive {
            let missing = drive.used() as i64 - root.alloc as i64;
            if missing > 0 {
                ui.weak(format!("{} unaccounted for", size(missing as u64))).on_hover_text(
                    "Used on the drive but not found by the scan: folders that couldn't be read, \
                     restore points and the file system's own bookkeeping.",
                );
            } else {
                ui.weak(format!("{} counted more than once", size(missing.unsigned_abs()))).on_hover_text(
                    "Some files have several names, mostly in the Windows folder. \
                     Each name is counted, so folder sizes there are higher than the space they really use.",
                );
            }
        }
    });
}
