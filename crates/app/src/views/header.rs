//! What a page starts with: its name, what was scanned, and a running scan.

use super::{apart, bar, empty_page, on_screen, size, warn};
use crate::app::{Action, ScanJob, Scanned};
use crate::theme::{bold, primary_with, quiet};
use eframe::egui::{self, Color32, RichText, Ui, vec2};
use rusty_cleanup_core::drives::Drive;
use rusty_cleanup_core::format;
use std::sync::atomic::Ordering::Relaxed;

/// Shown until there is a scan to look at.
pub fn start(ui: &mut Ui, drives: &[Drive], actions: &mut Vec<Action>) {
    empty_page(ui, "See what fills your drives", "Scanning only reads folder listings. It changes nothing.", |ui| {
        for d in drives {
            let name = format!("Scan {}", d.mount.display());
            let name = on_screen(ui, bold(name).color(Color32::WHITE));
            if ui.add(primary_with(name).min_size(vec2(200.0, 36.0))).clicked() {
                actions.push(Action::Scan(d.mount.clone()));
            }
        }
        if ui.add(quiet("or pick a folder…").min_size(vec2(200.0, 32.0))).clicked() {
            actions.push(Action::PickFolder);
        }
    });
}

/// The first scan has the page to itself.
pub fn first_scan(ui: &mut Ui, job: &ScanJob, actions: &mut Vec<Action>) {
    let (files, bytes) = counts(job);
    let title = format!("Scanning {}", job.root.display());
    let text = format!("{} files, {} s", format::count(files), job.started.elapsed().as_secs());
    empty_page(ui, &title, &text, |ui| {
        ui.label(bold(size(bytes)).size(34.0));
        ui.add_space(6.0);
        if let Some(expected) = job.expected {
            ui.allocate_ui(vec2(320.0, 4.0), |ui| bar(ui, bytes as f32 / expected as f32));
        }
        ui.allocate_ui(vec2(480.0, 18.0), |ui| {
            let path = job.progress.current().display().to_string();
            let path = on_screen(ui, RichText::new(path).weak().small());
            ui.add(egui::Label::new(path).truncate());
        });
        ui.add_space(8.0);
        if ui.button("Stop").clicked() {
            actions.push(Action::StopScan);
        }
    });
}

/// A later scan runs while the last one stays in view.
pub fn next_scan(ui: &mut Ui, job: &ScanJob, actions: &mut Vec<Action>) {
    let (files, bytes) = counts(job);
    ui.horizontal(|ui| {
        ui.spinner();
        let root = apart(job.root.display());
        let text = format!("Scanning {root}: {}, {} files", size(bytes), format::count(files));
        let text = on_screen(ui, text);
        ui.label(text);
        if ui.button("Stop").clicked() {
            actions.push(Action::StopScan);
        }
    });
    if let Some(expected) = job.expected {
        bar(ui, bytes as f32 / expected as f32);
    }
}

fn counts(job: &ScanJob) -> (u64, u64) {
    (job.progress.files.load(Relaxed), job.progress.bytes.load(Relaxed))
}

/// One line on what was scanned and what the scan couldn't see.
pub fn summary(ui: &mut Ui, d: &Scanned) {
    let root = d.tree.node(rusty_cleanup_core::Tree::ROOT);
    ui.horizontal(|ui| {
        let text = format!(
            "{}   {} in {} files",
            apart(d.tree.root_path().display()),
            size(root.alloc),
            format::count(root.files.into()),
        );
        let text = on_screen(ui, RichText::new(text).weak());
        ui.label(text).on_hover_text(format!("Scanned in {:.1} s", d.took.as_secs_f32()));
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
            let text = on_screen(ui, text);
            warn(ui, format!("{count} couldn't be read")).on_hover_text(text);
        }
    });
}
