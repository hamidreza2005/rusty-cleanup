use super::file_table;
use crate::app::{Action, Scanned};
use eframe::egui::{self, Ui};
use rusty_cleanup_core::NodeId;
use rusty_cleanup_core::marks::Marks;

const LIMIT: usize = 2000;
pub const MIN_CHOICES: [(u64, &str); 5] = [(0, "Any size"), (10, "10 MB"), (100, "100 MB"), (500, "500 MB"), (1024, "1 GB")];

pub struct LargestView {
    pub min_mb: u64,
    kinds: String,
    rows: Vec<NodeId>,
    built: Option<(u64, u64, String)>,
}

impl LargestView {
    pub fn new(min_mb: u64) -> Self {
        LargestView { min_mb, kinds: String::new(), rows: Vec::new(), built: None }
    }

    pub fn show(&mut self, ui: &mut Ui, data: &Scanned, marks: &Marks, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            ui.label("At least");
            min_size_box(ui, "largest-min", &mut self.min_mb, &MIN_CHOICES);
            ui.label("File types");
            ui.add(egui::TextEdit::singleline(&mut self.kinds).hint_text("all, or e.g. iso zip mkv").desired_width(180.0));
            ui.weak(match self.rows.len() {
                LIMIT => format!("the {LIMIT} largest"),
                n => format!("{n} files"),
            });
        });
        let key = (data.version, self.min_mb, self.kinds.clone());
        if self.built.as_ref() != Some(&key) {
            let kinds: Vec<String> = self
                .kinds
                .split([' ', ',', ';'])
                .map(|k| k.trim_start_matches(['*', '.']).to_lowercase())
                .filter(|k| !k.is_empty())
                .collect();
            let min = self.min_mb << 20;
            self.rows = data.tree.largest_files(LIMIT, |id, n| {
                n.alloc >= min
                    && (kinds.is_empty()
                        || data.tree.name(id).rsplit_once('.').is_some_and(|(_, e)| kinds.contains(&e.to_lowercase())))
            });
            self.built = Some(key);
        }
        file_table(ui, "largest", data, marks, &self.rows, actions);
    }
}

pub fn min_size_box(ui: &mut Ui, salt: &str, value: &mut u64, choices: &[(u64, &str)]) {
    let current = choices.iter().find(|c| c.0 == *value).map_or("Custom", |c| c.1);
    egui::ComboBox::from_id_salt(salt).selected_text(current).show_ui(ui, |ui| {
        for (mb, name) in choices {
            ui.selectable_value(value, *mb, *name);
        }
    });
}
