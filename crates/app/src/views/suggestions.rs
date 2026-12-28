use super::{icon, item_menu, items, mark_box, size, verdict};
use crate::app::{Action, Scanned};
use eframe::egui::{self, RichText, Ui};
use rusty_cleanup_core::marks::Marks;
use rusty_cleanup_core::rules::{Finding, Verdict};

/// More rows than anyone reads; the button still covers all of them.
const SHOW: usize = 100;

pub fn show(ui: &mut Ui, data: &Scanned, marks: &Marks, actions: &mut Vec<Action>) {
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        if data.findings.is_empty() {
            ui.label("Nothing recognised in this scan.");
        }
        for (v, about) in [
            (Verdict::Safe, "Rebuilt or downloaded again when needed."),
            (Verdict::Yours, "Takes real space, but only you know if you still need it."),
            (Verdict::Leave, "Shown so you know where the space goes. These can't be marked."),
        ] {
            let group: Vec<&Finding> = data.findings.iter().filter(|f| f.rule.verdict == v).collect();
            if group.is_empty() {
                continue;
            }
            let total: u64 = group.iter().map(|f| f.total).sum();
            let (sign, word, color) = verdict(ui, v);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                icon(ui, sign, color);
                ui.label(RichText::new(word).color(color).size(17.0));
                ui.label(RichText::new(size(total)).size(17.0));
                ui.weak(about);
            });
            for f in group {
                finding(ui, data, marks, f, actions);
            }
        }
    });
}

fn finding(ui: &mut Ui, data: &Scanned, marks: &Marks, f: &Finding, actions: &mut Vec<Action>) {
    let can_mark = f.rule.verdict != Verdict::Leave;
    let id = ui.make_persistent_id(("finding", &f.rule.title));
    egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false)
        .show_header(ui, |ui| {
            ui.add_sized([76.0, 18.0], egui::Label::new(RichText::new(size(f.total)).monospace()));
            ui.strong(&f.rule.title);
            ui.weak(items(f.nodes.len()));
            if f.rule.in_bulk() {
                let all = f.nodes.iter().all(|&n| marks.covers(&data.tree, n));
                let button = egui::Button::new(if all { "All marked" } else { "Mark all" }).small();
                let hint = "Adds them to the delete list. Nothing is deleted until you review and confirm.";
                if ui.add_enabled(!all, button).on_hover_text(hint).clicked() {
                    actions.push(Action::MarkAll(f.nodes.clone()));
                }
            }
        })
        .body(|ui| {
            for &n in f.nodes.iter().take(SHOW) {
                ui.horizontal(|ui| {
                    if can_mark {
                        mark_box(ui, data, marks, n, actions);
                    }
                    ui.add_sized([76.0, 18.0], egui::Label::new(RichText::new(size(data.tree.node(n).alloc)).monospace()));
                    let path = data.tree.path(n).display().to_string();
                    let r = ui.add(egui::Label::new(path).truncate().sense(egui::Sense::click()));
                    if r.double_clicked() {
                        actions.push(Action::ShowInTree(n));
                    }
                    item_menu(&r, data, n, false, actions);
                });
            }
            if f.nodes.len() > SHOW {
                ui.weak(format!("…and {} smaller ones", f.nodes.len() - SHOW));
            }
        });
    if !f.rule.note.is_empty() {
        ui.indent(id.with("note"), |ui| ui.weak(&f.rule.note));
    }
}
