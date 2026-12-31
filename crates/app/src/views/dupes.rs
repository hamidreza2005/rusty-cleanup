use super::largest::min_size_box;
use super::{bar, item_menu, mark_box, rule, on_screen, size, suggestions::WIDTH, warn};
use crate::app::{Action, DupeJob, Scanned};
use crate::theme::{bold, primary};
use eframe::egui::{self, Ui};
use rusty_cleanup_core::dupes::DupeGroup;
use rusty_cleanup_core::marks::Marks;
use rusty_cleanup_core::{NodeId, format};
use std::sync::atomic::Ordering::Relaxed;

const SHOW: usize = 300;

pub struct DupesView {
    pub min_mb: u64,
    pub groups: Option<Vec<DupeGroup>>,
    pub unreadable: u64,
}

impl DupesView {
    pub fn new(min_mb: u64) -> Self {
        DupesView { min_mb, groups: None, unreadable: 0 }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        data: &Scanned,
        marks: &Marks,
        job: Option<&DupeJob>,
        actions: &mut Vec<Action>,
    ) {
        ui.horizontal(|ui| {
            ui.label("Files of at least");
            min_size_box(ui, "dupes-min", &mut self.min_mb, &[(1, "1 MB"), (10, "10 MB"), (100, "100 MB"), (1024, "1 GB")]);
            match job {
                None => {
                    if ui.add(primary("Find duplicates")).clicked() {
                        actions.push(Action::FindDupes(self.min_mb << 20));
                    }
                }
                Some(job) => {
                    let (done, todo) = (job.progress.done.load(Relaxed), job.progress.todo.load(Relaxed));
                    ui.spinner();
                    if todo == 0 {
                        ui.label("Comparing the ends of files of the same size…");
                    } else {
                        ui.label(format!("Comparing contents: {} of {}", size(done), size(todo)));
                        ui.allocate_ui(egui::vec2(160.0, 8.0), |ui| bar(ui, done as f32 / todo as f32));
                    }
                    if ui.button("Stop").clicked() {
                        actions.push(Action::StopDupes);
                    }
                }
            }
        });
        let Some(groups) = &self.groups else {
            ui.weak("Finds files with exactly the same contents. It only reads them, and never marks anything by itself.");
            return;
        };
        let present: Vec<(Vec<NodeId>, &DupeGroup)> = groups
            .iter()
            .map(|g| (g.files.iter().copied().filter(|&f| !data.tree.node(f).is_removed()).collect(), g))
            .filter(|(files, _): &(Vec<_>, _)| files.len() > 1)
            .collect();
        let wasted: u64 = present.iter().map(|(files, g)| spare(files.len(), g)).sum();
        let sets = match present.len() {
            1 => "1 set".to_string(),
            n => format!("{} sets", format::count(n as u64)),
        };
        ui.label(format!("{sets} of identical files. The extra copies use {}.", size(wasted)));
        if self.unreadable > 0 {
            ui.weak(format!("{} files couldn't be read or changed since the scan.", format::count(self.unreadable)));
        }
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.set_max_width(ui.available_width().min(WIDTH));
            for (files, g) in present.iter().take(SHOW) {
                ui.push_id(files[0], |ui| group(ui, data, marks, files, g, actions));
            }
            if present.len() > SHOW {
                ui.weak(format!("…and {} sets that waste less", present.len() - SHOW));
            }
        });
    }

    /// Files whose every copy is about to be deleted.
    pub fn losing_all_copies(&self, data: &Scanned, marks: &Marks) -> Vec<String> {
        let mut lost = Vec::new();
        for g in self.groups.iter().flatten() {
            let mut left = g.files.iter().filter(|&&f| !data.tree.node(f).is_removed()).peekable();
            if left.peek().is_some() && left.all(|&f| marks.covers(&data.tree, f)) {
                lost.push(data.tree.name(g.files[0]).to_string());
            }
        }
        lost
    }
}

fn spare(copies: usize, g: &DupeGroup) -> u64 {
    g.wasted / (g.files.len() as u64 - 1) * (copies as u64 - 1)
}

fn group(ui: &mut Ui, data: &Scanned, marks: &Marks, files: &[NodeId], g: &DupeGroup, actions: &mut Vec<Action>) {
    ui.add_space(4.0);
    rule(ui);
    ui.horizontal(|ui| {
        ui.label(bold(size(spare(files.len(), g))));
        ui.weak(format!("{} copies of {} each", files.len(), size(g.size)));
        // Files are newest first.
        if ui.button("Mark all but newest").clicked() {
            actions.push(Action::MarkAll(files[1..].to_vec()));
        }
        if ui.button("Mark all but oldest").clicked() {
            actions.push(Action::MarkAll(files[..files.len() - 1].to_vec()));
        }
        if files.iter().all(|&f| marks.covers(&data.tree, f)) {
            warn(ui, "Every copy is marked");
        }
    });
    for &f in files {
        ui.horizontal(|ui| {
            mark_box(ui, data, marks, f, actions);
            ui.weak(super::date(data.tree.node(f).modified));
            let path = on_screen(ui, data.tree.path(f).display().to_string());
            let r = ui.add(egui::Label::new(path).truncate().sense(egui::Sense::click()));
            if r.double_clicked() {
                actions.push(Action::ShowInTree(f));
            }
            item_menu(&r, data, f, false, actions);
        });
    }
}
