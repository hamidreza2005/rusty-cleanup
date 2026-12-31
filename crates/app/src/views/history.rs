//! Everything this app has deleted, from the log in `core::history`.

use super::{HEAD, ROW, empty_page, heading, number, on_screen, size, utc_offset};
use crate::app::Action;
use crate::theme::palette;
use eframe::egui::{self, Ui};
use egui_extras::{Column, TableBuilder};
use rusty_cleanup_core::format;
use rusty_cleanup_core::history::{Entry, How, Status};
use rusty_cleanup_core::platform::BIN_NAME;
use std::path::PathBuf;

pub fn show(ui: &mut Ui, entries: &[Entry], actions: &mut Vec<Action>) {
    if entries.is_empty() {
        let text = "Whatever you delete with this app is written down here.";
        return empty_page(ui, "Nothing deleted yet", text, |_| ());
    }
    TableBuilder::new(ui)
        .id_salt("history")
        .auto_shrink(false)
        .sense(egui::Sense::click())
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::exact(124.0))
        .column(Column::remainder().at_least(160.0).clip(true))
        .column(Column::exact(90.0))
        .column(Column::exact(130.0))
        .column(Column::exact(120.0).clip(true))
        .header(HEAD, |mut h| {
            for title in ["When", "What", "Size", "How", "Result"] {
                h.col(|ui| heading(ui, title));
            }
        })
        .body(|body| {
            body.rows(ROW, entries.len(), |mut row| {
                let e = &entries[row.index()];
                row.col(|ui| {
                    ui.weak(format::date_time(e.at, utc_offset()));
                });
                row.col(|ui| {
                    let what = match e.how {
                        How::EmptiedBin => format!("{BIN_NAME} of {}", e.path),
                        _ => e.path.clone(),
                    };
                    let what = on_screen(ui, what);
                    ui.add(egui::Label::new(what).truncate().selectable(false));
                });
                number(&mut row, size(e.size));
                row.col(|ui| {
                    ui.weak(match e.how {
                        How::RecycleBin => format!("To {BIN_NAME}"),
                        How::Permanent => "Permanently".into(),
                        How::EmptiedBin => "Bin emptied".into(),
                    });
                });
                row.col(|ui| result(ui, e));
                let r = row.response();
                if e.how != How::EmptiedBin {
                    r.context_menu(|ui| {
                        if ui.button("Copy path").clicked() {
                            actions.push(Action::Copy(PathBuf::from(&e.path)));
                            ui.close();
                        }
                    });
                }
            });
        });
}

fn result(ui: &mut Ui, e: &Entry) {
    let p = palette(ui);
    let (word, color, why) = match e.status {
        Status::Deleted => ("Done", p.weak, None),
        Status::Partly => ("Partly", p.warning, Some("Some of it couldn't be deleted and is still there.")),
        Status::Failed => ("Not deleted", p.danger, Some("It is still there.")),
        Status::Started => ("Interrupted", p.warning, Some("The app was closed before this finished.")),
    };
    let label = ui.colored_label(color, word);
    if let Some(why) = why {
        let reason = e.reason.as_deref().unwrap_or_default();
        let more = if e.problems > 1 { format!("\n{} items had a problem.", e.problems) } else { String::new() };
        label.on_hover_text(format!("{why}\n{reason}{more}"));
    }
}
