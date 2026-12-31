use super::{HEAD, ROW, file_table, item_menu, number, on_screen, size, utc_offset, warn};
use crate::app::{Action, Scanned};
use eframe::egui::{self, Ui};
use egui_extras::{Column, TableBuilder};
use rusty_cleanup_core::marks::Marks;
use rusty_cleanup_core::snapshot::{self, Change, Header};
use rusty_cleanup_core::{NodeId, format};

#[derive(Default)]
pub struct GrowthView {
    new_files: bool,
    rows: Vec<NodeId>,
    built: Option<(u64, u32)>,
}

impl GrowthView {
    pub fn reset(&mut self) {
        *self = GrowthView { new_files: self.new_files, ..Default::default() };
    }

    pub fn show(&mut self, ui: &mut Ui, data: &Scanned, marks: &Marks, elevated: bool, actions: &mut Vec<Action>) {
        if let Some(e) = &data.growth_error {
            warn(ui, e.as_str());
        }
        if data.earlier.is_empty() {
            ui.label("This is the first scan of this place. It has been saved.");
            ui.label("Scan again later to see what grew in between.");
            return;
        }
        let name = |h: &Header| format!("{}   {}", format::date_time(h.taken_at, utc_offset()), size(h.total));
        ui.horizontal(|ui| {
            ui.label("Compared with the scan of");
            let current = data.growth.as_ref().map(|(h, _)| name(h)).unwrap_or_else(|| "choose one".into());
            egui::ComboBox::from_id_salt("earlier").width(230.0).selected_text(current).show_ui(ui, |ui| {
                for s in &data.earlier {
                    let is_current = data.growth.as_ref().is_some_and(|(h, _)| *h == s.header);
                    if ui.selectable_label(is_current, name(&s.header)).clicked() {
                        actions.push(Action::Compare(s.path.clone()));
                    }
                }
            });
            ui.selectable_value(&mut self.new_files, false, "What changed");
            ui.selectable_value(&mut self.new_files, true, "New large files");
        });
        let Some((old, rows)) = &data.growth else { return };
        if old.elevated != elevated {
            let (then, now) = if old.elevated { ("with", "without") } else { ("without", "with") };
            warn(
                ui,
                format!(
                    "That scan ran {then} administrator rights and this one {now}, so some of the \
                     difference may just be folders one of them couldn't read."
                ),
            );
        }
        if self.new_files {
            if self.built != Some((data.version, old.taken_at)) {
                self.rows = snapshot::created_since(&data.tree, old.taken_at);
                self.built = Some((data.version, old.taken_at));
            }
            ui.weak("Files of 50 MB or more created since that scan.");
            file_table(ui, "created", data, marks, &self.rows, actions);
            return;
        }

        let total: i64 = rows.iter().map(|r| r.delta).sum();
        ui.weak(format!("{} in total between the two scans. The rows add up to that.", format::delta(total)));
        TableBuilder::new(ui)
            .id_salt("growth")
            .auto_shrink(false)
            .sense(egui::Sense::click())
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::exact(104.0))
            .column(Column::exact(64.0))
            .column(Column::remainder().clip(true))
            .header(HEAD, |mut h| {
                for title in ["Change", "", "Where"] {
                    h.col(|ui| super::heading(ui, title));
                }
            })
            .body(|body| {
                body.rows(ROW, rows.len(), |mut row| {
                    let g = &rows[row.index()];
                    number(&mut row, format::delta(g.delta));
                    let still_there = g.node.filter(|&n| !data.tree.node(n).is_removed());
                    row.col(|ui| {
                        ui.weak(match (g.change, still_there) {
                            (Change::Gone, _) | (_, None) => "gone",
                            (Change::New, _) => "new",
                            (Change::Resized, _) if g.delta < 0 => "shrank",
                            (Change::Resized, _) => "grew",
                        });
                    });
                    row.col(|ui| {
                        let mut path = g.path.display().to_string();
                        if g.partial {
                            path += "  (everything else in here)";
                        }
                        let path = on_screen(ui, path);
                        ui.add(egui::Label::new(path).truncate().selectable(false));
                    });
                    if let Some(id) = still_there {
                        let r = row.response();
                        if r.double_clicked() {
                            actions.push(Action::ShowInTree(id));
                        }
                        item_menu(&r, data, id, false, actions);
                    }
                });
            });
    }
}
