//! The only way to delete anything: a list of exactly what will go, and a
//! button the user has to click. Approvals are made nowhere else.

use super::dupes::DupesView;
use super::{items, size, warn};
use crate::app::{DeleteJob, Scanned};
use crate::theme::{bold, bold_font, destructive, padded, palette, primary};
use eframe::egui::{self, RichText, Role, Stroke, Ui, WidgetInfo};
use rusty_cleanup_core::delete::{Approval, BinApproval, Listed, Mode, Outcome};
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
        let frame = egui::Frame::popup(&ctx.global_style()).corner_radius(12).inner_margin(24);
        let shown = egui::Modal::new(egui::Id::unique("delete")).frame(frame).show(ctx, |ui| {
            ui.set_width(580.0);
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
        ui.label(bold(format!("Delete {count} forever?")).size(19.0));
        ui.label(format!("{total} will be erased. This can't be undone, and nothing goes to the Recycle Bin."));
        item_list(ui, list, 220.0);
        let mut go = false;
        buttons(ui, |ui| {
            go = ui.add(destructive("Delete forever")).clicked();
            if ui.button("Go back").clicked() {
                *asking_again = false;
            }
        });
        return if go { approve(list, *mode) } else { Answer::None };
    }

    ui.label(bold(format!("Delete {count}, {total}?")).size(19.0));
    item_list(ui, list, 300.0);
    if !lost.is_empty() {
        let names = lost.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
        let more = if lost.len() > 3 { format!(" and {} more", lost.len() - 3) } else { String::new() };
        warn(ui, format!("You marked every copy of: {names}{more}. No copy will be left."));
    }
    ui.add_space(4.0);
    let bin = "You can restore them. The space is freed once you empty the bin.";
    choice(ui, mode, Mode::RecycleBin, "Move to the Recycle Bin", bin);
    choice(ui, mode, Mode::Permanent, "Delete permanently", "Frees the space now. Can't be undone.");
    let mut answer = Answer::None;
    buttons(ui, |ui| {
        match mode {
            Mode::RecycleBin => {
                if ui.add(primary("Move to Recycle Bin")).clicked() {
                    answer = approve(list, *mode);
                }
            }
            Mode::Permanent => {
                if ui.add(destructive("Delete permanently…")).clicked() {
                    *asking_again = true;
                }
            }
        }
        if ui.button("Cancel").clicked() {
            answer = Answer::Close;
        }
    });
    answer
}

/// One of the ways to delete, as a card to pick.
fn choice(ui: &mut Ui, mode: &mut Mode, this: Mode, title: &str, text: &str) {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 54.0), egui::Sense::click());
    let chosen = *mode == this;
    r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, chosen, format!("{title}. {text}")));
    let (p, painter) = (palette(ui), ui.painter());
    if r.hovered() || r.has_focus() {
        painter.rect_filled(rect, 8.0, p.hover);
    }
    let line = if chosen { Stroke::new(1.5, p.accent) } else { Stroke::new(1.0, p.line) };
    painter.rect_stroke(rect, 8.0, line, egui::StrokeKind::Inside);
    let dot = rect.left_center() + egui::vec2(20.0, 0.0);
    painter.circle_stroke(dot, 7.0, Stroke::new(1.5, if chosen { p.accent } else { p.weak }));
    if chosen {
        painter.circle_filled(dot, 3.5, p.accent);
    }
    let at = rect.left_center() + egui::vec2(38.0, 0.0);
    let put = |dy: f32, text: &str, font: egui::FontId, color| {
        painter.text(at + egui::vec2(0.0, dy), egui::Align2::LEFT_CENTER, text, font, color);
    };
    put(-9.0, title, bold_font(13.5), p.text);
    put(10.0, text, egui::FontId::proportional(12.0), p.weak);
    if r.clicked() {
        *mode = this;
    }
}

/// The row of buttons at the end of a dialog, the main one on the right.
fn buttons(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.add_space(14.0);
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 32.0),
        egui::Layout::right_to_left(egui::Align::Center),
        add,
    );
}

/// The user clicked the final button while looking at `list`.
fn approve(list: &[Item], mode: Mode) -> Answer {
    let approval = Approval::given_by_user(list.iter().map(|i| Listed { path: i.path.clone(), size: i.size }).collect(), mode);
    Answer::Delete { approval, items: list.to_vec(), mode }
}

fn item_list(ui: &mut Ui, list: &[Item], height: f32) {
    ui.add_space(8.0);
    padded(palette(ui).side, 14, 10).corner_radius(8).show(ui, |ui| {
        egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
            for i in list {
                let right = egui::Layout::right_to_left(egui::Align::Center);
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 22.0), right, |ui| {
                    ui.add_space(10.0);
                    ui.weak(size(i.size));
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(i.path.display().to_string()).truncate());
                    });
                });
                if let Some(note) = &i.note {
                    ui.weak(RichText::new(note).small());
                }
            }
        });
    });
    ui.add_space(8.0);
}

fn running(ui: &mut Ui, job: &DeleteJob) -> Answer {
    let title = match job.mode {
        Mode::RecycleBin => "Moving to the Recycle Bin…",
        Mode::Permanent => "Deleting…",
    };
    ui.label(bold(title).size(19.0));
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
    let title = match mode {
        Mode::RecycleBin => format!("Moved {} to the Recycle Bin, {}", items(gone), size(moved)),
        Mode::Permanent => format!("Deleted {}, {}", items(gone), size(moved)),
    };
    ui.label(bold(title).size(19.0));
    if mode == Mode::RecycleBin && gone > 0 {
        ui.label("The space is freed once you empty the Recycle Bin.");
    }
    let skipped = list.len() - outcomes.len();
    if skipped > 0 {
        ui.label(format!("Stopped before {} could be handled.", items(skipped)));
    }
    if let Some(why) = outcomes.iter().find_map(|o| o.not_logged.as_ref()) {
        warn(ui, format!("Not everything could be written to the history: {why}"));
    }
    let failed: usize = outcomes.iter().map(|o| o.failure_count).sum();
    if failed > 0 {
        warn(ui, format!("{} couldn't be deleted:", items(failed)));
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
    let mut answer = Answer::None;
    buttons(ui, |ui| {
        if ui.add(primary("Close")).clicked() {
            answer = Answer::Close;
        }
    });
    answer
}

fn empty_bin(ui: &mut Ui, drive: &std::path::Path, bin: Option<BinInfo>) -> Answer {
    let bin = bin.unwrap_or_default();
    ui.label(bold(format!("Empty the Recycle Bin of {}?", drive.display())).size(19.0));
    ui.label(format!(
        "{}, {}, will be erased, including things other programs put there. This can't be undone.",
        items(bin.items as usize),
        size(bin.bytes)
    ));
    let mut answer = Answer::None;
    buttons(ui, |ui| {
        if ui.add(destructive("Empty Recycle Bin")).clicked() {
            answer = Answer::EmptyBin(BinApproval::bin_given_by_user(drive.to_path_buf()));
        }
        if ui.button("Cancel").clicked() {
            answer = Answer::Close;
        }
    });
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use rusty_cleanup_core::delete::{DeleteProgress, run};
    use rusty_cleanup_core::history::Log;

    struct State {
        dialog: DeleteDialog,
        /// Every answer other than "nothing yet".
        answers: Vec<Answer>,
    }

    fn harness<'a>(path: PathBuf) -> Harness<'a, State> {
        let item = Item { node: NodeId(1), path, size: 5, note: Some("a note".into()) };
        let dialog =
            DeleteDialog::Review { items: vec![item], lost: Vec::new(), mode: Mode::RecycleBin, asking_again: false };
        Harness::new_ui_state(
            |ui, s: &mut State| {
                let ctx = ui.ctx().clone();
                crate::theme::install(&ctx);
                match s.dialog.show(&ctx, None) {
                    Answer::None => {}
                    a => s.answers.push(a),
                }
            },
            State { dialog, answers: Vec::new() },
        )
    }

    fn click(h: &mut Harness<'_, State>, label: &str) {
        h.get_by_label_contains(label).click();
        h.run();
    }

    #[test]
    fn showing_the_dialog_approves_nothing() {
        let mut h = harness("x".into());
        h.run_steps(30);
        h.key_press(egui::Key::Enter);
        h.key_press(egui::Key::Space);
        h.key_press(egui::Key::Delete);
        h.run();
        assert!(h.state().answers.is_empty());
    }

    #[test]
    fn cancel_and_escape_only_close() {
        let mut h = harness("x".into());
        click(&mut h, "Cancel");
        assert!(matches!(h.state().answers[..], [Answer::Close]));

        let mut h = harness("x".into());
        h.run();
        h.key_press(egui::Key::Escape);
        h.run();
        assert!(!h.state().answers.is_empty());
        assert!(h.state().answers.iter().all(|a| matches!(a, Answer::Close)));
    }

    #[test]
    fn recycling_takes_one_click_on_its_button() {
        let mut h = harness("some file".into());
        click(&mut h, "Move to Recycle Bin");
        let [Answer::Delete { items, mode, .. }] = &h.state().answers[..] else { panic!() };
        assert_eq!(*mode, Mode::RecycleBin);
        assert_eq!(items[0].path, PathBuf::from("some file"));
    }

    #[test]
    fn permanent_deletion_asks_twice() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f");
        std::fs::write(&file, b"x").unwrap();

        let mut h = harness(file.clone());
        click(&mut h, "Delete permanently. Frees");
        assert!(matches!(h.state().dialog, DeleteDialog::Review { mode: Mode::Permanent, .. }));
        assert!(h.state().answers.is_empty());
        click(&mut h, "Delete permanently…");
        assert!(h.state().answers.is_empty(), "one click must not be enough");
        click(&mut h, "Go back");
        click(&mut h, "Delete permanently…");
        assert!(h.state().answers.is_empty());
        assert!(file.exists());
        click(&mut h, "Delete forever");
        let answer = h.state_mut().answers.pop();
        let Some(Answer::Delete { approval, mode: Mode::Permanent, .. }) = answer else { panic!() };
        assert!(file.exists(), "the dialog itself deletes nothing");
        run(approval, &Log::new(Some(dir.path())), &DeleteProgress::default(), |o| assert!(o.gone));
        assert!(!file.exists());
    }

    #[test]
    fn emptying_the_bin_needs_its_button() {
        let make = || {
            let mut h = harness("x".into());
            h.state_mut().dialog = DeleteDialog::EmptyBin { drive: "C:/".into() };
            h.run();
            h
        };
        let mut h = make();
        click(&mut h, "Cancel");
        assert!(matches!(h.state().answers[..], [Answer::Close]));
        let mut h = make();
        assert!(h.state().answers.is_empty());
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Empty Recycle Bin").click();
        h.run();
        // Only the approval is checked here. It is never carried out.
        assert!(matches!(h.state().answers[..], [Answer::EmptyBin(_)]));
    }
}
