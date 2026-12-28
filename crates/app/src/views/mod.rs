//! Drawing. Views read the app's state and report what the user asked for.

pub mod delete_dialog;
pub mod drives;
pub mod dupes;
pub mod folders;
pub mod growth;
pub mod largest;
pub mod suggestions;
pub mod treemap;

use crate::app::{Action, Scanned};
use eframe::egui::{self, Color32, RichText, Ui};
use egui_extras::{Column, TableBuilder, TableRow};
use rusty_cleanup_core::NodeId;
use rusty_cleanup_core::format;
use rusty_cleanup_core::marks::Marks;
use rusty_cleanup_core::rules::Verdict;

pub use format::size;

pub const ROW: f32 = 20.0;

pub fn utc_offset() -> i32 {
    static OFFSET: std::sync::LazyLock<i32> = std::sync::LazyLock::new(rusty_cleanup_core::platform::local_offset_secs);
    *OFFSET
}

/// Local date.
pub fn date(unix: u32) -> String {
    format::date(unix, utc_offset())
}

pub fn items(n: usize) -> String {
    if n == 1 { "1 item".into() } else { format!("{} items", format::count(n as u64)) }
}

/// Text colours that stay readable on both themes.
fn warning(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_rgb(0xfb, 0xb3, 0x15) } else { Color32::from_rgb(0x8a, 0x5a, 0x00) }
}

pub fn danger(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_rgb(0xff, 0x8a, 0x8a) } else { Color32::from_rgb(0xb0, 0x20, 0x22) }
}

fn good(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_rgb(0x4c, 0xcf, 0x5f) } else { Color32::from_rgb(0x00, 0x6c, 0x10) }
}

/// Wording and colour of a verdict. Shown with its [`icon`], never by colour
/// alone.
pub fn verdict(ui: &Ui, v: Verdict) -> (Icon, &'static str, Color32) {
    match v {
        Verdict::Safe => (Icon::Tick, "Safe to clear", good(ui)),
        Verdict::Yours => (Icon::Letter("?"), "Your call", warning(ui)),
        Verdict::Leave => (Icon::Bar, "Leave alone", ui.visuals().weak_text_color()),
    }
}

/// Small signs in a circle. Drawn, because not every font has the symbols.
#[derive(Clone, Copy)]
pub enum Icon {
    Tick,
    Bar,
    Letter(&'static str),
}

pub fn icon(ui: &mut Ui, icon: Icon, color: Color32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(14.0), egui::Sense::hover());
    let (c, p) = (rect.center(), ui.painter());
    let line = egui::Stroke::new(1.6, color);
    p.circle_stroke(c, 6.3, egui::Stroke::new(1.2, color));
    match icon {
        Icon::Tick => {
            let bend = c + egui::vec2(-0.8, 2.6);
            p.line_segment([c + egui::vec2(-3.2, 0.2), bend], line);
            p.line_segment([bend, c + egui::vec2(3.2, -2.6)], line);
        }
        Icon::Bar => {
            p.line_segment([c - egui::vec2(3.2, 0.0), c + egui::vec2(3.2, 0.0)], line);
        }
        Icon::Letter(l) => {
            p.text(c, egui::Align2::CENTER_CENTER, l, egui::FontId::proportional(10.5), color);
        }
    }
    response
}

/// A line of text that needs attention.
pub fn warn(ui: &mut Ui, text: impl Into<String>) -> egui::Response {
    let color = warning(ui);
    ui.horizontal(|ui| {
        icon(ui, Icon::Letter("!"), color);
        ui.colored_label(color, text.into())
    })
    .inner
}

/// The delete-list tick box. Things inside a marked folder show as ticked too.
pub fn mark_box(ui: &mut Ui, data: &Scanned, marks: &Marks, id: NodeId, actions: &mut Vec<Action>) {
    let own = marks.contains(id);
    let mut ticked = own || marks.covers(&data.tree, id);
    let locked = ticked && !own;
    let r = ui.add_enabled(!locked, egui::Checkbox::without_text(&mut ticked));
    if r.on_hover_text("Put on the delete list").on_disabled_hover_text("Inside a marked folder").clicked() {
        actions.push(Action::SetMark(id, ticked));
    }
}

pub fn badge(ui: &mut Ui, data: &Scanned, id: NodeId) {
    if let Some(f) = data.finding(id) {
        let (sign, word, color) = verdict(ui, f.rule.verdict);
        icon(ui, sign, color).on_hover_text(format!("{word}: {}\n{}", f.rule.title, f.rule.note));
    }
}

pub fn item_menu(response: &egui::Response, data: &Scanned, id: NodeId, in_tree: bool, actions: &mut Vec<Action>) {
    response.context_menu(|ui| {
        let path = || data.tree.path(id);
        let mut choice = |ui: &mut Ui, text: &str, action: &dyn Fn() -> Action| {
            if ui.button(text).clicked() {
                actions.push(action());
                ui.close();
            }
        };
        choice(ui, "Show in Explorer", &|| Action::Reveal(path()));
        choice(ui, "Copy path", &|| Action::Copy(path()));
        if !in_tree {
            choice(ui, "Show in Folders tab", &|| Action::ShowInTree(id));
        }
        if data.tree.node(id).is_dir() {
            choice(ui, "Zoom the map here", &|| Action::Zoom(id));
            choice(ui, "Scan this folder again", &|| Action::Rescan(id));
        }
    });
}

/// A table of files with a tick box, name, folder, size and date.
pub fn file_table(
    ui: &mut Ui,
    salt: &str,
    data: &Scanned,
    marks: &Marks,
    nodes: &[NodeId],
    actions: &mut Vec<Action>,
) {
    TableBuilder::new(ui)
        .id_salt(salt)
        .striped(true)
        .auto_shrink(false)
        .sense(egui::Sense::click())
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::exact(22.0))
        .column(Column::initial(280.0).at_least(120.0).resizable(true).clip(true))
        .column(Column::exact(80.0))
        .column(Column::exact(84.0))
        .column(Column::remainder().clip(true))
        .header(ROW, |mut h| {
            for title in ["", "Name", "Size", "Changed", "Folder"] {
                h.col(|ui| heading(ui, title));
            }
        })
        .body(|body| {
            body.rows(ROW, nodes.len(), |mut row| {
                let id = nodes[row.index()];
                let node = data.tree.node(id);
                row.col(|ui| mark_box(ui, data, marks, id, actions));
                row.col(|ui| {
                    badge(ui, data, id);
                    ui.add(egui::Label::new(data.tree.name(id)).truncate().selectable(false));
                });
                number(&mut row, size(node.alloc));
                row.col(|ui| {
                    ui.weak(date(node.modified));
                });
                row.col(|ui| {
                    let folder = data.tree.parent(id).map(|p| data.tree.path(p)).unwrap_or_default();
                    let text = RichText::new(folder.display().to_string()).weak();
                    ui.add(egui::Label::new(text).truncate().selectable(false));
                });
                let r = row.response();
                if r.double_clicked() {
                    actions.push(Action::ShowInTree(id));
                }
                item_menu(&r, data, id, false, actions);
            });
        });
}

/// Column title, on the same side as the values below it.
pub fn heading(ui: &mut Ui, title: &str) {
    if matches!(title, "Size" | "Files" | "Change") {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.strong(title));
    } else {
        ui.strong(title);
    }
}

pub fn number(row: &mut TableRow<'_, '_>, text: String) {
    row.col(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(egui::Label::new(RichText::new(text).monospace()).selectable(false));
        });
    });
}

/// A thin horizontal bar showing `part` of a whole.
pub fn bar(ui: &mut Ui, part: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 8.0), egui::Sense::hover());
    let blue = if ui.visuals().dark_mode { Color32::from_rgb(0x33, 0x8c, 0xed) } else { Color32::from_rgb(0x25, 0x7d, 0xe0) };
    ui.painter().rect_filled(rect, 2.0, ui.visuals().faint_bg_color);
    let mut fill = rect;
    fill.set_width(rect.width() * part.clamp(0.0, 1.0));
    ui.painter().rect_filled(fill, 2.0, blue);
}
