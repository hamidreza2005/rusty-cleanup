//! Drawing. Views read the app's state and report what the user asked for.

pub mod bidi;
pub mod delete_dialog;
pub mod dupes;
pub mod folders;
pub mod growth;
pub mod header;
pub mod history;
pub mod largest;
pub mod sidebar;
pub mod suggestions;
pub mod treemap;

use crate::app::{Action, Scanned};
use crate::theme::{bold, palette};
use eframe::egui::{self, Color32, RichText, Stroke, Ui, WidgetInfo, Role};
use egui_extras::{Column, TableBuilder, TableRow};
use rusty_cleanup_core::NodeId;
use rusty_cleanup_core::format;
use rusty_cleanup_core::marks::Marks;
use rusty_cleanup_core::rules::Verdict;

pub use bidi::{apart, on_screen};
pub use format::size;

pub const ROW: f32 = 28.0;
pub const HEAD: f32 = 26.0;
/// Keeps numbers clear of the column after them.
const NUMBER_GAP: f32 = 10.0;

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

/// Wording and colour of a verdict. Shown with its [`icon`], never by colour
/// alone.
pub fn verdict(ui: &Ui, v: Verdict) -> (Icon, &'static str, Color32) {
    match v {
        Verdict::Safe => (Icon::Tick, "Safe to clear", palette(ui).good),
        Verdict::Yours => (Icon::Letter("?"), "Your call", palette(ui).warning),
        Verdict::Leave => (Icon::Bar, "Leave alone", palette(ui).weak),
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
            tick(p, c, line);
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
    let color = palette(ui).warning;
    ui.horizontal(|ui| {
        icon(ui, Icon::Letter("!"), color);
        let text = on_screen(ui, RichText::new(text).color(color));
        ui.label(text)
    })
    .inner
}

/// The delete-list tick box. Things inside a marked folder show as ticked too.
pub fn mark_box(ui: &mut Ui, data: &Scanned, marks: &Marks, id: NodeId, actions: &mut Vec<Action>) {
    let own = marks.contains(id);
    let ticked = own || marks.covers(&data.tree, id);
    let locked = ticked && !own;
    let p = palette(ui);
    let r = ui
        .add_enabled_ui(!locked, |ui| {
            let (rect, r) = ui.allocate_exact_size(egui::Vec2::splat(18.0), egui::Sense::click());
            let name = "Put on the delete list";
            r.widget_info(|| WidgetInfo::selected(Role::CheckBox, !locked, ticked, name));
            let square = rect.shrink(1.5);
            if ticked {
                ui.painter().rect_filled(square, 4.0, p.accent);
                tick(ui.painter(), square.center(), Stroke::new(1.8, Color32::WHITE));
            } else {
                let line = if r.hovered() || r.has_focus() { p.accent } else { p.weak.gamma_multiply(0.6) };
                ui.painter().rect_stroke(square, 4.0, Stroke::new(1.2, line), egui::StrokeKind::Inside);
            }
            r
        })
        .inner;
    if r.on_hover_text("Put on the delete list").on_disabled_hover_text("Inside a marked folder").clicked() {
        actions.push(Action::SetMark(id, !ticked));
    }
}

fn tick(p: &egui::Painter, c: egui::Pos2, line: Stroke) {
    let bend = c + egui::vec2(-0.8, 2.6);
    p.line_segment([c + egui::vec2(-3.4, 0.1), bend], line);
    p.line_segment([bend, c + egui::vec2(3.4, -2.7)], line);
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
        .auto_shrink(false)
        .sense(egui::Sense::click())
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::exact(24.0))
        .column(Column::initial(280.0).at_least(120.0).resizable(true).clip(true))
        .column(Column::exact(88.0))
        .column(Column::exact(84.0))
        .column(Column::remainder().clip(true))
        .header(HEAD, |mut h| {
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
                    let name = on_screen(ui, data.tree.name(id));
                    ui.add(egui::Label::new(name).truncate().selectable(false));
                });
                number(&mut row, size(node.alloc));
                row.col(|ui| {
                    ui.weak(date(node.modified));
                });
                row.col(|ui| {
                    let folder = data.tree.parent(id).map(|p| data.tree.path(p)).unwrap_or_default();
                    let text = on_screen(ui, RichText::new(folder.display().to_string()).weak());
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
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(NUMBER_GAP);
            ui.weak(RichText::new(title).small());
        });
    } else {
        ui.weak(RichText::new(title).small());
    }
}

pub fn number(row: &mut TableRow<'_, '_>, text: String) {
    row.col(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(NUMBER_GAP);
            ui.add(egui::Label::new(text).selectable(false));
        });
    });
}

/// A thin horizontal bar showing `part` of a whole.
pub fn bar(ui: &mut Ui, part: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 4.0), egui::Sense::hover());
    let p = palette(ui);
    ui.painter().rect_filled(rect, 2.0, p.line);
    let mut fill = rect;
    fill.set_width(rect.width() * part.clamp(0.0, 1.0));
    ui.painter().rect_filled(fill, 2.0, p.accent);
}

const ARROW: f32 = 14.0;

/// Drawn rather than typed, so it doesn't depend on a font having the symbol.
pub fn arrow(ui: &mut Ui, open: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(ARROW), egui::Sense::click());
    let c = rect.center();
    let points = if open {
        [egui::vec2(-3.5, -1.7), egui::vec2(0.0, 1.8), egui::vec2(3.5, -1.7)]
    } else {
        [egui::vec2(-1.7, -3.5), egui::vec2(1.8, 0.0), egui::vec2(-1.7, 3.5)]
    };
    let p = palette(ui);
    let color = if response.hovered() { p.text } else { p.weak };
    ui.painter().add(egui::Shape::line(points.map(|v| c + v).to_vec(), Stroke::new(1.5, color)));
    response.accessible_name(if open { "Collapse" } else { "Expand" })
}

/// A hairline across the page.
pub fn rule(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0, palette(ui).line));
}

/// A message in the middle of an empty page.
pub fn empty_page<R>(ui: &mut Ui, title: &str, text: &str, more: impl FnOnce(&mut Ui) -> R) -> R {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.3);
        let title = on_screen(ui, bold(title).size(21.0));
        ui.label(title);
        ui.weak(text);
        ui.add_space(12.0);
        more(ui)
    })
    .inner
}
