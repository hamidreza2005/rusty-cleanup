//! The only way to delete anything: a list of exactly what will go, and a
//! button the user has to click. Approvals are made nowhere else.

use super::dupes::DupesView;
use super::{danger, items, size, warning};
use crate::app::{DeleteJob, Scanned};
use eframe::egui::{self, RichText, Ui};
use rusty_cleanup_core::delete::{Approval, BinApproval, Mode, Outcome};
use rusty_cleanup_core::marks::Marks;
use rusty_cleanup_core::platform::BinInfo;
use rusty_cleanup_core::{NodeId, format};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;

#[derive(Clone)]
pub struct Item {
    pub node: NodeId,
    pub path: PathBuf,
    pub size: u64,
    /// What the rules know about it, worth reading before deleting.
    note: Option<String>,
}

pub enum DeleteDialog {
    Review {
        items: Vec<Item>,
        lost: Vec<String>,
        mode: Mode,
        /// The extra question before a permanent deletion is on screen.
        asking_again: bool,
    },
    Running(DeleteJob),
    Done {
        items: Vec<Item>,
        outcomes: Vec<Outcome>,
        mode: Mode,
    },
    EmptyBin {
        drive: PathBuf,
    },
}

pub enum Answer {
    None,
    Close,
    Delete { approval: Approval, items: Vec<Item>, mode: Mode },
    EmptyBin(BinApproval),
}

impl DeleteDialog {
    pub fn review(data: &Scanned, marks: &Marks, dupes: &DupesView) -> Self {
        let mut items: Vec<Item> = marks
            .iter()
            .map(|node| Item {
                node,
                path: data.tree.path(node),
                size: data.tree.node(node).alloc,
                note: data.finding(node).map(|f| f.rule.note.clone()).filter(|n| !n.is_empty()),
            })
            .collect();
        items.sort_by_key(|i| std::cmp::Reverse(i.size));
        let lost = dupes.losing_all_copies(data, marks);
        DeleteDialog::Review { items, lost, mode: Mode::RecycleBin, asking_again: false }
    }

    pub fn show(&mut self, ctx: &egui::Context, bin: Option<BinInfo>) -> Answer {
        let shown = egui::Modal::new(egui::Id::unique("delete")).show(ctx, |ui| {
            ui.set_width(620.0);
            match self {
                DeleteDialog::Review { items, lost, mode, asking_again } => review(ui, items, lost, mode, asking_again),
                DeleteDialog::Running(job) => running(ui, job),
                DeleteDialog::Done { items, outcomes, mode } => done(ui, items, outcomes, *mode),
                DeleteDialog::EmptyBin { drive } => empty_bin(ui, drive, bin),
            }
        });
        // Clicking outside or pressing Escape always means "no".
        let can_close = !matches!(self, DeleteDialog::Running(_));
        if matches!(shown.inner, Answer::None) && can_close && shown.should_close() {
            return Answer::Close;
        }
        shown.inner
    }
}

fn review(ui: &mut Ui, list: &[Item], lost: &[String], mode: &mut Mode, asking_again: &mut bool) -> Answer {
    let total = size(list.iter().map(|i| i.size).sum());
    let count = items(list.len());

    if *asking_again {
        ui.heading(format!("Delete {count} forever?"));
        ui.label(format!("{total} will be erased. This can't be undone, and nothing goes to the Recycle Bin."));
        item_list(ui, list, 220.0);
        let mut go = false;
        ui.horizontal(|ui| {
            if ui.button("Go back").clicked() {
                *asking_again = false;
            }
            go = ui.button(RichText::new("Delete forever").color(danger(ui))).clicked();
        });
        return if go { approve(list, *mode) } else { Answer::None };
    }

    ui.heading(format!("Delete {count}, {total}?"));
    item_list(ui, list, 300.0);
    if !lost.is_empty() {
        let names = lost.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
        let more = if lost.len() > 3 { format!(" and {} more", lost.len() - 3) } else { String::new() };
        ui.colored_label(warning(ui), format!("⚠ You marked every copy of: {names}{more}. No copy will be left."));
    }
    ui.add_space(4.0);
    ui.radio_value(mode, Mode::RecycleBin, "Move to the Recycle Bin. You can restore them; space is freed once you empty it.");
    ui.radio_value(mode, Mode::Permanent, "Delete permanently. Frees the space now, can't be undone.");
    ui.add_space(4.0);
    let mut answer = Answer::None;
    ui.horizontal(|ui| {
        if ui.button("Cancel").clicked() {
            answer = Answer::Close;
        }
        match mode {
            Mode::RecycleBin => {
                if ui.button("Move to Recycle Bin").clicked() {
                    answer = approve(list, *mode);
                }
            }
            Mode::Permanent => {
                if ui.button(RichText::new("Delete permanently…").color(danger(ui))).clicked() {
                    *asking_again = true;
                }
            }
        }
    });
    answer
}

/// The user clicked the final button while looking at `list`.
fn approve(list: &[Item], mode: Mode) -> Answer {
    let approval = Approval::given_by_user(list.iter().map(|i| i.path.clone()).collect(), mode);
    Answer::Delete { approval, items: list.to_vec(), mode }
}

fn item_list(ui: &mut Ui, list: &[Item], height: f32) {
    egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
        for i in list {
            ui.horizontal(|ui| {
                ui.add_sized([76.0, 18.0], egui::Label::new(RichText::new(size(i.size)).monospace()));
                ui.add(egui::Label::new(i.path.display().to_string()).truncate());
            });
            if let Some(note) = &i.note {
                ui.indent(i.node, |ui| ui.weak(note));
            }
        }
    });
}

fn running(ui: &mut Ui, job: &DeleteJob) -> Answer {
    ui.heading(match job.mode {
        Mode::RecycleBin => "Moving to the Recycle Bin…",
        Mode::Permanent => "Deleting…",
    });
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label(format!("{} of {} done", job.outcomes.len(), items(job.items.len())));
        if job.mode == Mode::Permanent {
            let (files, freed) = (job.progress.files.load(Relaxed), job.progress.freed.load(Relaxed));
            ui.label(format!("{} files, {}", format::count(files), size(freed)));
        }
    });
    ui.add(egui::Label::new(RichText::new(job.progress.current().display().to_string()).weak()).truncate());
    if job.progress.is_cancelled() {
        ui.weak("Stopping…");
    } else if ui.button("Stop").clicked() {
        job.progress.cancel();
    }
    Answer::None
}

fn done(ui: &mut Ui, list: &[Item], outcomes: &[Outcome], mode: Mode) -> Answer {
    let gone = outcomes.iter().filter(|o| o.gone).count();
    let moved: u64 = list.iter().zip(outcomes).filter(|(_, o)| o.gone).map(|(i, _)| i.size).sum();
    ui.heading(match mode {
        Mode::RecycleBin => format!("Moved {} to the Recycle Bin, {}", items(gone), size(moved)),
        Mode::Permanent => format!("Deleted {}, {}", items(gone), size(moved)),
    });
    if mode == Mode::RecycleBin && gone > 0 {
        ui.label("The space is freed once you empty the Recycle Bin.");
    }
    let skipped = list.len() - outcomes.len();
    if skipped > 0 {
        ui.label(format!("Stopped before {} could be handled.", items(skipped)));
    }
    let failed: usize = outcomes.iter().map(|o| o.failure_count).sum();
    if failed > 0 {
        ui.colored_label(warning(ui), format!("⚠ {} couldn't be deleted:", items(failed)));
        egui::ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
            let shown: Vec<_> = outcomes.iter().flat_map(|o| &o.failures).take(200).collect();
            for f in &shown {
                ui.label(f.path.display().to_string());
                ui.indent(&f.path, |ui| ui.weak(&f.reason));
            }
            if failed > shown.len() {
                ui.weak(format!("…and {} more", failed - shown.len()));
            }
        });
    }
    if ui.button("Close").clicked() { Answer::Close } else { Answer::None }
}

fn empty_bin(ui: &mut Ui, drive: &std::path::Path, bin: Option<BinInfo>) -> Answer {
    let bin = bin.unwrap_or_default();
    ui.heading(format!("Empty the Recycle Bin of {}?", drive.display()));
    ui.label(format!(
        "{}, {}, will be erased, including things other programs put there. This can't be undone.",
        items(bin.items as usize),
        size(bin.bytes)
    ));
    let mut answer = Answer::None;
    ui.horizontal(|ui| {
        if ui.button("Cancel").clicked() {
            answer = Answer::Close;
        }
        if ui.button(RichText::new("Empty Recycle Bin").color(danger(ui))).clicked() {
            answer = Answer::EmptyBin(BinApproval::bin_given_by_user(drive.to_path_buf()));
        }
    });
    answer
}
