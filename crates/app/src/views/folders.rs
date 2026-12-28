use super::treemap::TreemapView;
use super::{ROW, badge, bar, item_menu, mark_box, number, size};
use crate::app::{Action, Scanned};
use eframe::egui::{self, Key, RichText, Ui};
use egui_extras::{Column, TableBuilder};
use rusty_cleanup_core::marks::Marks;
use rusty_cleanup_core::{NodeId, Tree, format};
use std::collections::HashSet;

struct Row {
    id: NodeId,
    depth: u16,
    has_children: bool,
}

pub struct FoldersView {
    pub treemap: bool,
    map: TreemapView,
    expanded: HashSet<NodeId>,
    selected: Option<NodeId>,
    scroll_to_selected: bool,
    rows: Vec<Row>,
    /// Tree version the rows were built for; `None` to rebuild.
    built: Option<u64>,
}

impl FoldersView {
    pub fn new(treemap: bool) -> Self {
        FoldersView {
            treemap,
            map: TreemapView::default(),
            expanded: HashSet::from([Tree::ROOT]),
            selected: None,
            scroll_to_selected: false,
            rows: Vec::new(),
            built: None,
        }
    }

    pub fn reset(&mut self) {
        *self = FoldersView::new(self.treemap);
    }

    /// Selects an item and opens the folders around it.
    pub fn select(&mut self, tree: &Tree, id: NodeId) {
        self.selected = Some(id);
        self.expanded.extend(tree.ancestors(id));
        self.scroll_to_selected = true;
        self.built = None;
    }

    pub fn zoom(&mut self, id: NodeId) {
        self.map.root = id;
        self.treemap = true;
    }

    fn toggle(&mut self, id: NodeId) {
        if !self.expanded.remove(&id) {
            self.expanded.insert(id);
        }
        self.built = None;
    }

    fn rebuild(&mut self, data: &Scanned) {
        if self.built == Some(data.version) {
            return;
        }
        self.built = Some(data.version);
        self.rows.clear();
        let mut stack = vec![(Tree::ROOT, 0u16)];
        while let Some((id, depth)) = stack.pop() {
            let has_children = data.tree.has_children(id);
            self.rows.push(Row { id, depth, has_children });
            if has_children && self.expanded.contains(&id) {
                stack.extend(data.tree.children_by_size(id).into_iter().rev().map(|c| (c, depth + 1)));
            }
        }
        if self.selected.is_some_and(|s| data.tree.node(s).is_removed()) {
            self.selected = None;
        }
    }

    pub fn show(&mut self, ui: &mut Ui, data: &Scanned, marks: &Marks, keys: bool, actions: &mut Vec<Action>) {
        self.rebuild(data);
        if keys && ui.ctx().memory(|m| m.focused()).is_none() {
            self.keyboard(ui, data, marks, actions);
            self.rebuild(data);
        }
        if self.treemap {
            egui::Panel::right("map")
                .resizable(true)
                .default_size(ui.available_width() * 0.5)
                .min_size(200.0)
                .show(ui, |ui| self.map.show(ui, data, marks, self.selected, actions));
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            ui.checkbox(&mut self.treemap, "Show map");
            self.table(ui, data, marks, actions);
        });
    }

    fn table(&mut self, ui: &mut Ui, data: &Scanned, marks: &Marks, actions: &mut Vec<Action>) {
        let mut table = TableBuilder::new(ui)
            .id_salt("folders")
            .striped(true)
            .auto_shrink(false)
            .sense(egui::Sense::click())
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::exact(22.0))
            .column(Column::remainder().at_least(120.0).clip(true))
            .column(Column::exact(80.0))
            .column(Column::exact(80.0))
            .column(Column::exact(76.0))
            .column(Column::exact(84.0));
        if std::mem::take(&mut self.scroll_to_selected)
            && let Some(at) = self.rows.iter().position(|r| Some(r.id) == self.selected)
        {
            table = table.scroll_to_row(at, None);
        }
        let mut toggled = None;
        table
            .header(ROW, |mut h| {
                for title in ["", "Name", "Share", "Size", "Files", "Changed"] {
                    h.col(|ui| super::heading(ui, title));
                }
            })
            .body(|body| {
                body.rows(ROW, self.rows.len(), |mut row| {
                    let Row { id, depth, has_children } = self.rows[row.index()];
                    let node = data.tree.node(id);
                    row.set_selected(self.selected == Some(id));
                    row.col(|ui| {
                        if id != Tree::ROOT {
                            mark_box(ui, data, marks, id, actions);
                        }
                    });
                    row.col(|ui| {
                        ui.add_space(f32::from(depth) * 14.0);
                        if has_children {
                            if arrow(ui, self.expanded.contains(&id)).clicked() {
                                toggled = Some(id);
                            }
                        } else {
                            ui.add_space(ARROW + ui.spacing().item_spacing.x);
                        }
                        badge(ui, data, id);
                        let name = if id == Tree::ROOT {
                            data.tree.root_path().display().to_string()
                        } else {
                            data.tree.name(id).to_string()
                        };
                        let mut text = RichText::new(name);
                        if node.is_link() || node.is_unreadable() {
                            text = text.weak();
                        }
                        let label = ui.add(egui::Label::new(text).truncate().selectable(false));
                        if node.is_link() {
                            label.on_hover_text("A link to somewhere else. Its target is not counted here.");
                        } else if node.is_unreadable() {
                            label.on_hover_text("This folder couldn't be read, so its size is incomplete.");
                        } else if node.is_cloud() {
                            label.on_hover_text("Stored in the cloud. Takes little or no space here.");
                        }
                    });
                    row.col(|ui| {
                        let whole = data.tree.parent(id).map_or(node.alloc, |p| data.tree.node(p).alloc);
                        if whole > 0 {
                            bar(ui, node.alloc as f32 / whole as f32);
                        }
                    });
                    number(&mut row, size(node.alloc));
                    number(&mut row, if node.is_dir() { format::count(node.files.into()) } else { String::new() });
                    row.col(|ui| {
                        ui.weak(super::date(node.modified));
                    });
                    let r = row.response();
                    if r.clicked() {
                        actions.push(Action::Select(id));
                    }
                    if r.double_clicked() && has_children {
                        toggled = Some(id);
                    }
                    item_menu(&r, data, id, true, actions);
                });
            });
        if let Some(id) = toggled {
            self.toggle(id);
        }
    }

    /// Arrows move and open, Space or Delete ticks for the delete list.
    fn keyboard(&mut self, ui: &Ui, data: &Scanned, marks: &Marks, actions: &mut Vec<Action>) {
        let pressed = |k| ui.input(|i| i.key_pressed(k));
        let at = self.selected.and_then(|s| self.rows.iter().position(|r| r.id == s));
        let step = i64::from(pressed(Key::ArrowDown)) - i64::from(pressed(Key::ArrowUp));
        if step != 0 {
            let next = at.map_or(0, |i| (i as i64 + step).clamp(0, self.rows.len() as i64 - 1) as usize);
            actions.push(Action::Select(self.rows[next].id));
        }
        let Some(id) = self.selected else { return };
        let open = self.expanded.contains(&id);
        if pressed(Key::ArrowRight) && !open && data.tree.has_children(id) {
            self.toggle(id);
        }
        if pressed(Key::ArrowLeft) {
            if open && data.tree.has_children(id) {
                self.toggle(id);
            } else if let Some(p) = data.tree.parent(id) {
                actions.push(Action::Select(p));
            }
        }
        if pressed(Key::Delete) || pressed(Key::Space) {
            let own = marks.contains(id);
            if own || !marks.covers(&data.tree, id) {
                actions.push(Action::SetMark(id, !own));
            }
        }
    }
}

const ARROW: f32 = 14.0;

/// Drawn rather than typed, so it doesn't depend on a font having the symbol.
fn arrow(ui: &mut Ui, open: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(ARROW), egui::Sense::click());
    let c = rect.center();
    let (a, b) = (4.5, 3.0);
    let points = if open {
        [egui::vec2(-a, -b), egui::vec2(a, -b), egui::vec2(0.0, b)]
    } else {
        [egui::vec2(-b, -a), egui::vec2(b, 0.0), egui::vec2(-b, a)]
    };
    let color = ui.style().interact(&response).text_color();
    let points = points.iter().map(|&p| c + p).collect();
    ui.painter().add(egui::Shape::convex_polygon(points, color, egui::Stroke::NONE));
    response.accessible_name(if open { "Close folder" } else { "Open folder" })
}
