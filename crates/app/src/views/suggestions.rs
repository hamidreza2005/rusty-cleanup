use super::{arrow, icon, item_menu, items, mark_box, rule, on_screen, size, verdict};
use crate::app::{Action, Scanned};
use crate::theme::bold;
use eframe::egui::{self, Align, Label, Layout, RichText, Ui, vec2};
use rusty_cleanup_core::marks::Marks;
use rusty_cleanup_core::rules::{Finding, Verdict};

/// More rows than anyone reads; the button still covers all of them.
const SHOW: usize = 100;
/// Wider than this, sizes end up too far from the names they belong to.
pub const WIDTH: f32 = 980.0;

pub fn show(ui: &mut Ui, data: &Scanned, marks: &Marks, actions: &mut Vec<Action>) {
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.set_max_width(ui.available_width().min(WIDTH));
        if data.findings.is_empty() {
            ui.weak("Nothing recognised in this scan.");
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
            ui.horizontal(|ui| {
                icon(ui, sign, color);
                ui.label(bold(word).size(16.0));
                ui.label(RichText::new(size(total)).size(16.0));
                ui.weak(about);
            });
            ui.add_space(2.0);
            for f in group {
                rule(ui);
                finding(ui, data, marks, f, actions);
            }
            ui.add_space(22.0);
        }
    });
}

fn finding(ui: &mut Ui, data: &Scanned, marks: &Marks, f: &Finding, actions: &mut Vec<Action>) {
    let id = ui.make_persistent_id(("finding", &f.rule.title));
    let was_open = ui.data(|d| d.get_temp(id).unwrap_or(false));
    let mut open = was_open;
    let right = Layout::right_to_left(Align::Center);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 44.0), right, |ui| {
        // Sizes line up whether or not there is a button beside them.
        ui.allocate_ui_with_layout(vec2(92.0, 28.0), right, |ui| {
            ui.set_min_width(92.0);
            if f.rule.in_bulk() {
                let all = f.nodes.iter().all(|&n| marks.covers(&data.tree, n));
                let button = egui::Button::new(if all { "Marked" } else { "Mark all" });
                let hint = "Adds them to the delete list. Nothing is deleted until you review and confirm.";
                if ui.add_enabled(!all, button).on_hover_text(hint).clicked() {
                    actions.push(Action::MarkAll(f.nodes.clone()));
                }
            }
        });
        ui.label(bold(size(f.total)));
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            open ^= arrow(ui, was_open).clicked();
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.spacing_mut().interact_size.y = 18.0;
                ui.add_space(if f.rule.note.is_empty() { 12.0 } else { 4.0 });
                ui.horizontal(|ui| {
                    let title = Label::new(&f.rule.title).selectable(false).sense(egui::Sense::click());
                    open ^= ui.add(title).clicked();
                    ui.weak(RichText::new(items(f.nodes.len())).small());
                });
                if !f.rule.note.is_empty() {
                    ui.add(Label::new(RichText::new(&f.rule.note).weak().small()).truncate());
                }
            });
        });
    });
    if open != was_open {
        ui.data_mut(|d| d.insert_temp(id, open));
    }
    if !was_open {
        return;
    }
    for &n in f.nodes.iter().take(SHOW) {
        ui.horizontal(|ui| {
            ui.add_space(22.0);
            if f.rule.verdict != Verdict::Leave {
                mark_box(ui, data, marks, n, actions);
            }
            ui.with_layout(right, |ui| {
                ui.add_space(100.0);
                ui.label(size(data.tree.node(n).alloc));
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let path = on_screen(ui, RichText::new(data.tree.path(n).display().to_string()).weak());
                    let r = ui.add(Label::new(path).truncate().sense(egui::Sense::click()));
                    if r.double_clicked() {
                        actions.push(Action::ShowInTree(n));
                    }
                    item_menu(&r, data, n, false, actions);
                });
            });
        });
    }
    if f.nodes.len() > SHOW {
        ui.weak(format!("…and {} smaller ones", f.nodes.len() - SHOW));
    }
    ui.add_space(8.0);
}
