//! The only way to delete anything: a list of exactly what will go, and a
//! button the user has to click. Approvals are made nowhere else. A big list
//! also needs its size typed, and too big a list gets no button at all.

use super::dupes::DupesView;
use super::{apart, date, items, on_screen, size, warn};
use crate::app::{DeleteJob, Scanned};
use crate::theme::{bold, bold_font, destructive, padded, palette, primary};
use eframe::egui::{self, RichText, Role, Stroke, Ui, WidgetInfo};
use rusty_cleanup_core::delete::{Approval, BinApproval, Listed, Mode, Outcome};
use rusty_cleanup_core::limits::{self, LIMITS, Level};
use rusty_cleanup_core::marks::Marks;
use rusty_cleanup_core::platform::{self, BIN_NAME, BinInfo};
use rusty_cleanup_core::{NodeId, Tree, format};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

#[derive(Clone)]
pub struct Item {
    pub node: NodeId,
    pub path: PathBuf,
    pub size: u64,
    /// What the rules know about it, worth reading before deleting.
    note: Option<String>,
}

/// What a list adds up to, and whether that is too much to take lightly.
pub struct Weight {
    /// The folder whose scan the items were picked from.
    scanned: PathBuf,
    files: u64,
    level: Level,
    /// The biggest things that would go.
    inside: Vec<(PathBuf, u64)>,
    /// When the latest change among them was made.
    newest: u32,
    /// Why none of it can be deleted.
    stop: Option<&'static str>,
    /// Why deleting permanently isn't offered.
    no_permanent: Option<&'static str>,
}

/// How much is on the drive, and so how much is a lot.
fn weigh(tree: &Tree, list: &[Item], used: Option<u64>) -> Weight {
    let nodes = || list.iter().map(|i| tree.node(i.node));
    let files = nodes().map(|n| u64::from(n.files)).sum();
    let total = list.iter().map(|i| i.size).sum();
    let single_file = list.len() == 1 && nodes().all(|n| n.is_file());
    let level = used.map_or(Level::Normal, |used| LIMITS.level(total, files, single_file, used));
    let stop = platform::deleting_blocked().or(match (used, level) {
        (None, _) => Some("Can't tell how full the drive is, so nothing can be deleted."),
        (_, Level::TooBig) => {
            Some("This is more than half of everything on the drive. Delete it in smaller parts.")
        }
        _ => None,
    });
    let mut inside: Vec<NodeId> = list
        .iter()
        .flat_map(|i| {
            let children: Vec<_> = tree.children(i.node).collect();
            if children.is_empty() { vec![i.node] } else { children }
        })
        .collect();
    inside.sort_by_key(|&n| std::cmp::Reverse(tree.node(n).alloc));
    inside.truncate(5);
    Weight {
        scanned: tree.root_path().to_path_buf(),
        files,
        level,
        inside: inside.into_iter().map(|n| (tree.path(n), tree.node(n).alloc)).collect(),
        newest: nodes().map(|n| n.modified).max().unwrap_or(0),
        stop,
        no_permanent: platform::permanent_blocked(),
    }
}

pub enum DeleteDialog {
    Review {
        items: Vec<Item>,
        weight: Weight,
        /// What is in the box where the size is typed.
        typed: String,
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
        /// What is on the drive, if it can be told.
        used: Option<u64>,
        typed: String,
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
        let weight = weigh(&data.tree, &items, platform::used_space(data.tree.root_path()));
        DeleteDialog::Review { items, weight, typed: String::new(), lost, mode: Mode::RecycleBin, asking_again: false }
    }

    pub fn empty_bin(drive: PathBuf) -> Self {
        let used = platform::used_space(&drive);
        DeleteDialog::EmptyBin { drive, used, typed: String::new() }
    }

    pub fn show(&mut self, ctx: &egui::Context, bin: Option<BinInfo>) -> Answer {
        let frame = egui::Frame::popup(&ctx.global_style()).corner_radius(12).inner_margin(24);
        let shown = egui::Modal::new(egui::Id::unique("delete")).frame(frame).show(ctx, |ui| {
            ui.set_width(580.0);
            match self {
                DeleteDialog::Review { items, weight, typed, lost, mode, asking_again } => {
                    review(ui, items, weight, typed, lost, mode, asking_again)
                }
                DeleteDialog::Running(job) => running(ui, job),
                DeleteDialog::Done { items, outcomes, mode } => done(ui, items, outcomes, *mode),
                DeleteDialog::EmptyBin { drive, used, typed } => empty_bin(ui, drive, *used, typed, bin),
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

fn review(
    ui: &mut Ui,
    list: &[Item],
    weight: &Weight,
    typed: &mut String,
    lost: &[String],
    mode: &mut Mode,
    asking_again: &mut bool,
) -> Answer {
    let total: u64 = list.iter().map(|i| i.size).sum();
    let count = items(list.len());
    let files = match weight.files {
        1 => "1 file".to_string(),
        n => format!("{} files", format::count(n)),
    };
    let big = weight.level == Level::Big;
    let word = limits::word(total);
    let mut answer = Answer::None;

    if let Some(why) = weight.stop {
        ui.label(bold(format!("Can't delete {count}, {}", size(total))).size(19.0));
        ui.weak(format!("{files} in total"));
        item_list(ui, list, 260.0);
        warn(ui, why);
        buttons(ui, |ui| {
            if ui.button("Cancel").clicked() {
                answer = Answer::Close;
            }
        });
        return answer;
    }

    if *asking_again {
        body(ui, |ui| {
            ui.label(bold(format!("Delete {count} forever?")).size(19.0));
            let warning = format!("This can't be undone, and nothing goes to the {BIN_NAME}.");
            ui.label(format!("{} will be erased. {warning}", size(total)));
            ui.weak(format!("{files} in total"));
            item_list(ui, list, if big { 90.0 } else { 220.0 });
            if big {
                big_delete(ui, weight);
            }
        });
        if big {
            type_the_size(ui, &word, typed);
        }
        buttons(ui, |ui| {
            let ready = !big || typed.trim() == word;
            if single_click(&ui.add_enabled(ready, destructive("Delete forever"))) {
                answer = approve(weight, list, *mode, typed);
            }
            if ui.button("Go back").clicked() {
                *asking_again = false;
                typed.clear();
            }
        });
        return answer;
    }

    // The size is typed where the last button is.
    let type_here = big && *mode == Mode::RecycleBin;
    body(ui, |ui| {
        ui.label(bold(format!("Delete {count}, {}?", size(total))).size(19.0));
        ui.weak(format!("{files} in total"));
        item_list(ui, list, if type_here { 90.0 } else { 300.0 });
        if !lost.is_empty() {
            let names = lost.iter().take(3).map(apart).collect::<Vec<_>>().join(", ");
            let more = if lost.len() > 3 { format!(" and {} more", lost.len() - 3) } else { String::new() };
            warn(ui, format!("You marked every copy of: {names}{more}. No copy will be left."));
        }
        ui.add_space(4.0);
        let bin = format!("You can restore them. The space is freed once you empty the {BIN_NAME}.");
        choice(ui, mode, Mode::RecycleBin, &format!("Move to the {BIN_NAME}"), &bin);
        match weight.no_permanent {
            Some(why) => {
                ui.weak(why);
            }
            None => choice(ui, mode, Mode::Permanent, "Delete permanently", "Frees the space now. Can't be undone."),
        }
        if type_here {
            big_delete(ui, weight);
        }
    });
    if type_here {
        type_the_size(ui, &word, typed);
    }
    buttons(ui, |ui| {
        match mode {
            Mode::RecycleBin => {
                let ready = !big || typed.trim() == word;
                if single_click(&ui.add_enabled(ready, primary(&format!("Move to {BIN_NAME}")))) {
                    answer = approve(weight, list, *mode, typed);
                }
            }
            Mode::Permanent => {
                if ui.add(destructive("Delete permanently…")).clicked() {
                    *asking_again = true;
                    // Typed again on the next screen, not carried over.
                    typed.clear();
                }
            }
        }
        if ui.button("Cancel").clicked() {
            answer = Answer::Close;
        }
    });
    answer
}

/// The part of a dialog that scrolls if the window is small, so that what
/// comes after it stays on screen.
fn body(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let most = ui.ctx().content_rect().height() - 180.0;
    egui::ScrollArea::vertical().id_salt("body").max_height(most).auto_shrink([false, true]).show(ui, add);
}

/// What is shown before a big deletion: what is really in there.
fn big_delete(ui: &mut Ui, weight: &Weight) {
    warn(ui, "This is a big deletion. Check what is in it.");
    for (path, bytes) in &weight.inside {
        let right = egui::Layout::right_to_left(egui::Align::Center);
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 16.0), right, |ui| {
            ui.weak(RichText::new(size(*bytes)).small());
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let path = on_screen(ui, RichText::new(path.display().to_string()).small());
                ui.add(egui::Label::new(path).truncate());
            });
        });
    }
    if weight.newest > 0 {
        ui.weak(RichText::new(format!("Latest change in it: {}", date(weight.newest))).small());
    }
}

fn type_the_size(ui: &mut Ui, word: &str, typed: &mut String) {
    ui.horizontal(|ui| {
        let label = ui.label(format!("To confirm, type the size in GB: {word}"));
        ui.add(egui::TextEdit::singleline(typed).desired_width(80.0)).labelled_by(label.id);
    });
}

/// A click that isn't the second half of a double click, which may have been
/// aimed at what was there before.
fn single_click(r: &egui::Response) -> bool {
    r.clicked() && !r.double_clicked() && !r.triple_clicked()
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
fn approve(weight: &Weight, list: &[Item], mode: Mode, typed: &str) -> Answer {
    let listed = list.iter().map(|i| Listed { path: i.path.clone(), size: i.size }).collect();
    let approval = Approval::given_by_user(weight.scanned.clone(), listed, mode, typed.to_string());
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
                        let path = on_screen(ui, i.path.display().to_string());
                        ui.add(egui::Label::new(path).truncate());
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
        Mode::RecycleBin => format!("Moving to the {BIN_NAME}…"),
        Mode::Permanent => "Deleting…".into(),
    };
    ui.label(bold(title).size(19.0));
    ui.horizontal(|ui| {
        ui.spinner();
        if let Some(files) = job.progress.checking() {
            ui.label(format!("First checking what is there now: {} files", format::count(files)));
            return;
        }
        ui.label(format!("{} of {} done", job.outcomes.len(), items(job.items.len())));
        if job.mode == Mode::Permanent {
            let (files, freed) = (job.progress.files.load(Relaxed), job.progress.freed.load(Relaxed));
            ui.label(format!("{} files, {}", format::count(files), size(freed)));
        }
    });
    let current = on_screen(ui, RichText::new(job.progress.current().display().to_string()).weak());
    ui.add(egui::Label::new(current).truncate());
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
        Mode::RecycleBin => format!("Moved {} to the {BIN_NAME}, {}", items(gone), size(moved)),
        Mode::Permanent => format!("Deleted {}, {}", items(gone), size(moved)),
    };
    ui.label(bold(title).size(19.0));
    if mode == Mode::RecycleBin && gone > 0 {
        ui.label(format!("The space is freed once you empty the {BIN_NAME}."));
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
                let path = on_screen(ui, f.path.display().to_string());
                ui.label(path);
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

fn empty_bin(ui: &mut Ui, drive: &Path, used: Option<u64>, typed: &mut String, bin: Option<BinInfo>) -> Answer {
    let shown = bin.unwrap_or_default();
    // Never refused for being too big, or a full bin could not be emptied.
    let level = used.map(|used| LIMITS.level(shown.bytes, shown.items, false, used));
    let big = level.is_some_and(|l| l != Level::Normal);
    let word = limits::word(shown.bytes);
    let title = on_screen(ui, bold(format!("Empty the {BIN_NAME} of {}?", drive.display())).size(19.0));
    ui.label(title);
    ui.label(format!(
        "{}, {}, will be erased, including things other programs put there. This can't be undone.",
        items(shown.items as usize),
        size(shown.bytes)
    ));
    let stop = platform::deleting_blocked()
        .or(level.is_none().then_some("Can't tell how full the drive is, so it can't be emptied."));
    if let Some(why) = stop {
        warn(ui, why);
    } else if big {
        type_the_size(ui, &word, typed);
    }
    let mut answer = Answer::None;
    buttons(ui, |ui| {
        let ready = stop.is_none() && (!big || typed.trim() == word);
        if single_click(&ui.add_enabled(ready, destructive(&format!("Empty {BIN_NAME}")))) {
            let approval = BinApproval::bin_given_by_user(drive.to_path_buf(), shown.bytes, typed.clone());
            answer = Answer::EmptyBin(approval);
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

    const GB: u64 = 1 << 30;

    fn move_label() -> String {
        format!("Move to {BIN_NAME}")
    }

    fn empty_label() -> String {
        format!("Empty {BIN_NAME}")
    }

    fn harness<'a>(path: PathBuf) -> Harness<'a, State> {
        with(path, 5, Level::Normal, None)
    }

    /// The review of one item of `bytes`.
    fn with<'a>(path: PathBuf, bytes: u64, level: Level, stop: Option<&'static str>) -> Harness<'a, State> {
        let scanned = path.parent().unwrap_or(Path::new("")).to_path_buf();
        let inside = vec![(path.join("inside"), bytes)];
        let item = Item { node: NodeId(1), path, size: bytes, note: Some("a note".into()) };
        let dialog = DeleteDialog::Review {
            items: vec![item],
            weight: Weight { scanned, files: 3, level, inside, newest: 1_800_000_000, stop, no_permanent: None },
            typed: String::new(),
            lost: Vec::new(),
            mode: Mode::RecycleBin,
            asking_again: false,
        };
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
        click(&mut h, &move_label());
        let [Answer::Delete { items, mode, .. }] = &h.state().answers[..] else { panic!() };
        assert_eq!(*mode, Mode::RecycleBin);
        assert_eq!(items[0].path, PathBuf::from("some file"));
    }

    #[test]
    fn where_only_the_bin_works_nothing_else_is_offered() {
        let mut h = harness("x".into());
        let DeleteDialog::Review { weight, .. } = &mut h.state_mut().dialog else { panic!() };
        weight.no_permanent = Some("Not here.");
        h.run_steps(5);
        assert!(h.query_by_label_contains("Delete permanently").is_none());
        assert!(h.query_by_label("Not here.").is_some());
        click(&mut h, &move_label());
        assert!(matches!(h.state().answers[..], [Answer::Delete { mode: Mode::RecycleBin, .. }]));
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
            h.state_mut().dialog =
                DeleteDialog::EmptyBin { drive: "C:/".into(), used: Some(GB), typed: String::new() };
            // The window takes a few frames to settle on its new size.
            h.run_steps(5);
            h
        };
        let mut h = make();
        click(&mut h, "Cancel");
        assert!(matches!(h.state().answers[..], [Answer::Close]));
        let mut h = make();
        assert!(h.state().answers.is_empty());
        h.get_by_role_and_label(egui::accesskit::Role::Button, &empty_label()).click();
        h.run();
        // Only the approval is checked here. It is never carried out.
        assert!(matches!(h.state().answers[..], [Answer::EmptyBin(_)]));
    }

    fn type_in(h: &mut Harness<'_, State>, text: &str) {
        h.get_by_role(egui::accesskit::Role::TextInput).focus();
        h.run();
        h.get_by_role(egui::accesskit::Role::TextInput).type_text(text);
        h.run();
    }

    /// Nothing may come of clicking the button, or of keys pressed around it.
    fn cannot_get_past(h: &mut Harness<'_, State>, button: &str) {
        click(h, button);
        click(h, button);
        for key in [egui::Key::Enter, egui::Key::Space] {
            h.key_press(key);
            h.run();
        }
        assert!(h.state().answers.is_empty());
    }

    #[test]
    fn a_big_list_needs_its_size_typed_before_recycling() {
        let mut h = with("a/big".into(), 60 * GB, Level::Big, None);
        cannot_get_past(&mut h, &move_label());
        type_in(&mut h, "6");
        cannot_get_past(&mut h, &move_label());
        type_in(&mut h, "0");
        click(&mut h, &move_label());
        assert!(matches!(h.state().answers[..], [Answer::Delete { mode: Mode::RecycleBin, .. }]));
    }

    #[test]
    fn a_big_permanent_deletion_needs_the_size_typed_on_the_last_screen() {
        let mut h = with("a/big".into(), 60 * GB, Level::Big, None);
        // Typed on the first screen, it must not count on the last one.
        type_in(&mut h, "60");
        click(&mut h, "Delete permanently. Frees");
        click(&mut h, "Delete permanently…");
        cannot_get_past(&mut h, "Delete forever");
        type_in(&mut h, "60");
        click(&mut h, "Delete forever");
        assert!(matches!(h.state().answers[..], [Answer::Delete { mode: Mode::Permanent, .. }]));
    }

    #[test]
    fn a_list_that_is_too_big_has_no_delete_button() {
        let mut h = with("a/huge".into(), 600 * GB, Level::TooBig, Some("Too much."));
        h.run();
        for button in [&move_label(), "Delete permanently…", "Delete forever"] {
            assert!(h.query_by_label(button).is_none(), "{button}");
        }
        click(&mut h, "Cancel");
        assert!(matches!(h.state().answers[..], [Answer::Close]));
    }

    #[test]
    fn emptying_a_full_bin_needs_its_size_typed() {
        let mut h = Harness::new_ui_state(
            |ui, s: &mut State| {
                let ctx = ui.ctx().clone();
                crate::theme::install(&ctx);
                match s.dialog.show(&ctx, Some(BinInfo { bytes: 60 * GB, items: 2 })) {
                    Answer::None => {}
                    a => s.answers.push(a),
                }
            },
            State {
                dialog: DeleteDialog::EmptyBin { drive: "C:/".into(), used: Some(100 * GB), typed: String::new() },
                answers: Vec::new(),
            },
        );
        h.run();
        let button = |h: &mut Harness<'_, State>| {
            h.get_by_role_and_label(egui::accesskit::Role::Button, &empty_label()).click();
            h.run();
        };
        button(&mut h);
        assert!(h.state().answers.is_empty());
        type_in(&mut h, "60");
        button(&mut h);
        assert!(matches!(h.state().answers[..], [Answer::EmptyBin(_)]));
    }

    /// The smallest window the app allows, with everything a dialog can hold.
    #[test]
    fn the_buttons_of_the_fullest_dialog_are_on_screen() {
        let item = |i: u32| Item {
            node: NodeId(i),
            path: format!("folder/item {i}").into(),
            size: 10 * GB,
            note: Some("a note".into()),
        };
        let bin = move_label();
        for (level, mode, asking_again, button) in [
            (Level::Big, Mode::RecycleBin, false, bin.as_str()),
            (Level::Big, Mode::Permanent, false, "Delete permanently…"),
            (Level::Big, Mode::Permanent, true, "Delete forever"),
            (Level::Normal, Mode::RecycleBin, false, bin.as_str()),
        ] {
            let inside = (0..5).map(|i| (format!("folder/inside {i}").into(), GB)).collect();
            let dialog = DeleteDialog::Review {
                items: (0..30).map(item).collect(),
                weight: Weight { scanned: "".into(), files: 9, level, inside, newest: 1, stop: None, no_permanent: None },
                typed: String::new(),
                lost: vec!["a file".into()],
                mode,
                asking_again,
            };
            let mut h = Harness::builder().with_size([920.0, 560.0]).build_ui_state(
                |ui, s: &mut State| {
                    let ctx = ui.ctx().clone();
                    crate::theme::install(&ctx);
                    s.dialog.show(&ctx, None);
                },
                State { dialog, answers: Vec::new() },
            );
            h.run();
            let on_screen = |rect: egui::Rect| rect.min.y >= 0.0 && rect.max.y <= 560.0;
            let rect = h.get_by_label(button).rect();
            assert!(on_screen(rect), "{button} is at {rect:?}");
            if let Some(size_box) = h.query_by_role(egui::accesskit::Role::TextInput) {
                assert!(on_screen(size_box.rect()), "the size box is at {:?}", size_box.rect());
            }
        }
    }

    #[test]
    fn a_double_click_cannot_delete_permanently() {
        let cases = [(560.0, 1), (560.0, 30), (800.0, 1), (800.0, 30)];
        for (step, (height, count)) in [0.05, 0.25].into_iter().flat_map(|step| cases.map(|c| (step, c))) {
            let item = |i: u32| Item { node: NodeId(i), path: format!("item {i}").into(), size: 1, note: None };
            let dialog = DeleteDialog::Review {
                items: (0..count).map(item).collect(),
                weight: Weight {
                    scanned: "".into(),
                    files: 9,
                    level: Level::Normal,
                    inside: Vec::new(),
                    newest: 0,
                    stop: None,
                    no_permanent: None,
                },
                typed: String::new(),
                lost: Vec::new(),
                mode: Mode::Permanent,
                asking_again: false,
            };
            // Events a twentieth of a second apart, so this really is a double
            // click. Also tried slowly.
            let mut h = Harness::builder().with_size([920.0, height]).with_step_dt(step).build_ui_state(
                |ui, s: &mut State| {
                    let ctx = ui.ctx().clone();
                    crate::theme::install(&ctx);
                    match s.dialog.show(&ctx, None) {
                        Answer::None => {}
                        a => s.answers.push(a),
                    }
                },
                State { dialog, answers: Vec::new() },
            );
            h.run_steps(5);
            let pos = h.get_by_label("Delete permanently…").rect().center();
            for _ in 0..2 {
                h.event(egui::Event::PointerMoved(pos));
                for pressed in [true, false] {
                    let button = egui::PointerButton::Primary;
                    h.event(egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() });
                }
                h.run_steps(3);
            }
            assert!(matches!(h.state().dialog, DeleteDialog::Review { asking_again: true, .. }), "the first click counts");
            let deleted = h.state().answers.iter().any(|a| matches!(a, Answer::Delete { .. }));
            assert!(!deleted, "{count} items in a window {height} high, {step} s apart");
        }
    }

    #[test]
    fn the_second_half_of_a_double_click_deletes_nothing() {
        struct Opening {
            state: State,
            open: bool,
        }
        let item = Item { node: NodeId(1), path: "x".into(), size: 1, note: None };
        let dialog = DeleteDialog::Review {
            items: vec![item],
            weight: Weight { scanned: "".into(), files: 1, level: Level::Normal, inside: Vec::new(), newest: 0, stop: None, no_permanent: None },
            typed: String::new(),
            lost: Vec::new(),
            mode: Mode::RecycleBin,
            asking_again: false,
        };
        let mut h = Harness::builder().with_size([920.0, 560.0]).with_step_dt(0.05).build_ui_state(
            |ui, s: &mut Opening| {
                let ctx = ui.ctx().clone();
                crate::theme::install(&ctx);
                // Like "Review and delete…": the first click opens the dialog.
                let clicked = ui.input(|i| i.pointer.any_released());
                if s.open {
                    match s.state.dialog.show(&ctx, None) {
                        Answer::None => {}
                        a => s.state.answers.push(a),
                    }
                }
                s.open |= clicked;
            },
            Opening { state: State { dialog, answers: Vec::new() }, open: true },
        );
        h.run_steps(5);
        let pos = h.get_by_label(&move_label()).rect().center();
        h.state_mut().open = false;
        h.run_steps(5);
        let click = |h: &mut Harness<'_, Opening>| {
            h.event(egui::Event::PointerMoved(pos));
            for pressed in [true, false] {
                let button = egui::PointerButton::Primary;
                h.event(egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() });
            }
            h.step();
        };
        click(&mut h);
        click(&mut h);
        assert!(h.state().open);
        assert!(h.state().state.answers.is_empty());
        // A click of its own does it.
        h.run_steps(5);
        click(&mut h);
        assert_eq!(h.state().state.answers.len(), 1);
    }
}
