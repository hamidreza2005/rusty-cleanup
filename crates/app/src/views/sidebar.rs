//! The left side: drives to scan, pages to open, and the Recycle Bin.

use super::{bar, on_screen, size};
use crate::app::{Action, Tab};
use crate::theme::{bold, bold_font, palette, quiet};
use eframe::egui::{self, Align, Layout, RichText, Ui, WidgetInfo, Role, vec2};
use rusty_cleanup_core::drives::Drive;
use rusty_cleanup_core::platform::{BIN_NAME, BinInfo};

pub struct Sidebar<'a> {
    pub drives: &'a [Drive],
    pub scanning: bool,
    pub elevated: bool,
    pub bin: Option<BinInfo>,
    pub bin_busy: bool,
}

impl Sidebar<'_> {
    pub fn show(&self, ui: &mut Ui, tab: &mut Tab, actions: &mut Vec<Action>) {
        // Laid out first, so it keeps its place however many drives there are.
        egui::Panel::bottom("side-bottom")
            .show_separator_line(false)
            .frame(egui::Frame::new())
            .show(ui, |ui| self.bottom(ui, actions));
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for d in self.drives {
                inset(ui, |ui| self.drive(ui, d, actions));
                ui.add_space(8.0);
            }
            if ui.add_enabled(!self.scanning, wide("Scan a folder…", ui)).clicked() {
                actions.push(Action::PickFolder);
            }
            ui.add_space(14.0);
            for (t, name) in [
                (Tab::Folders, "Folders"),
                (Tab::Largest, "Largest files"),
                (Tab::Suggestions, "Suggestions"),
                (Tab::Growth, "Growth"),
                (Tab::Dupes, "Duplicates"),
                (Tab::History, "History"),
            ] {
                if page_link(ui, name, *tab == t) {
                    *tab = t;
                }
            }
        });
    }

    fn drive(&self, ui: &mut Ui, d: &Drive, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            let mount = on_screen(ui, bold(d.mount.display().to_string()));
            ui.label(mount);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add_enabled(!self.scanning, egui::Button::new("Scan")).clicked() {
                    actions.push(Action::Scan(d.mount.clone()));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let label = on_screen(ui, RichText::new(&d.label).weak());
                    ui.add(egui::Label::new(label).truncate());
                });
            });
        });
        bar(ui, d.used() as f32 / d.total as f32);
        ui.weak(RichText::new(format!("{} free of {}", size(d.free), size(d.total))).small());
    }

    fn bottom(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        if let Some(bin) = self.bin.filter(|b| b.items > 0) {
            inset(ui, |ui| ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(BIN_NAME);
                    ui.weak(RichText::new(size(bin.bytes)).small());
                })
                .response
                .on_hover_text("Recycled items keep using space until the bin is emptied.");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add_enabled(!self.bin_busy, egui::Button::new("Empty…")).clicked() {
                        actions.push(Action::AskEmptyBin);
                    }
                });
            }));
        }
        if self.elevated {
            inset(ui, |ui| ui.weak(RichText::new("Running as administrator").small()));
        } else if ui
            .add(wide("Restart as administrator", ui))
            .on_hover_text("Lets the scan see folders that are off limits to normal programs")
            .clicked()
        {
            actions.push(Action::RestartElevated);
        }
    }
}

/// Lines text up with the names of the pages.
fn inset<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 0)).show(ui, add).inner
}

fn wide<'a>(text: &'a str, ui: &Ui) -> egui::Button<'a> {
    quiet(text).right_text("").min_size(vec2(ui.available_width(), 0.0))
}

fn page_link(ui: &mut Ui, name: &str, current: bool) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), egui::Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, current, name));
    let p = palette(ui);
    if current || r.hovered() || r.has_focus() {
        ui.painter().rect_filled(rect, 6.0, if current { p.line } else { p.hover });
    }
    let font = if current { bold_font(13.5) } else { egui::FontId::proportional(13.5) };
    let at = rect.left_center() + vec2(12.0, 0.0);
    ui.painter().text(at, egui::Align2::LEFT_CENTER, name, font, if current { p.text } else { p.weak });
    r.clicked()
}
