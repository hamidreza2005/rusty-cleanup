//! State, background jobs, and the one place where things users ask for happen.

use crate::theme;
use crate::views::delete_dialog::{DeleteDialog, Item};
use crate::views::sidebar::Sidebar;
use crate::views::{self, dupes::DupesView, folders::FoldersView, growth::GrowthView, largest::LargestView};
use eframe::egui;
use rusty_cleanup_core::delete::{self, Approval, BinApproval, DeleteProgress, Mode, Outcome};
use rusty_cleanup_core::drives::{self, Drive};
use rusty_cleanup_core::dupes::{self, DupeGroup, DupeProgress};
use rusty_cleanup_core::history::{Entry as Deletion, Log};
use rusty_cleanup_core::marks::Marks;
use rusty_cleanup_core::platform::{self, BinInfo};
use rusty_cleanup_core::rules::{self, Finding, Verdict};
use rusty_cleanup_core::scan::{self, Progress, ScanError};
use rusty_cleanup_core::snapshot::{self, Growth, Header, Saved, Snapshot};
use rusty_cleanup_core::tree::Entry;
use rusty_cleanup_core::{NodeId, Tree};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

/// Smallest change worth a row in the Growth tab.
const GROWTH_MIN: u64 = 20 << 20;

/// Something the user asked for by clicking or pressing a key. Views only
/// report these; [`App::handle`] carries them out.
pub enum Action {
    Select(NodeId),
    ShowInTree(NodeId),
    Zoom(NodeId),
    SetMark(NodeId, bool),
    MarkAll(Vec<NodeId>),
    ClearMarks,
    Review,
    Reveal(PathBuf),
    Copy(PathBuf),
    Rescan(NodeId),
    Scan(PathBuf),
    PickFolder,
    StopScan,
    Compare(PathBuf),
    FindDupes(u64),
    StopDupes,
    AskEmptyBin,
    RestartElevated,
    DismissNotice,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Tab {
    #[default]
    Folders,
    Largest,
    Suggestions,
    Growth,
    Dupes,
    History,
}

/// A finished scan and everything worked out from it.
pub struct Scanned {
    pub tree: Tree,
    /// Set if the scan covered a whole drive.
    pub drive: Option<Drive>,
    pub took: Duration,
    pub findings: Vec<Finding>,
    pub badges: HashMap<NodeId, usize>,
    pub unreadable: Vec<NodeId>,
    /// Earlier scans of the same place, newest first.
    pub earlier: Vec<Saved>,
    pub growth: Option<(Header, Vec<Growth>)>,
    pub growth_error: Option<String>,
    /// Goes up whenever the tree changes, so views know to refresh.
    pub version: u64,
}

impl Scanned {
    fn refresh_findings(&mut self) {
        self.findings = rules::evaluate(&self.tree, &rules::built_in(), scan::now());
        self.after_change();
    }

    fn after_change(&mut self) {
        let tree = &self.tree;
        for f in &mut self.findings {
            f.nodes.retain(|&n| !tree.node(n).is_removed());
            f.total = f.nodes.iter().map(|&n| tree.node(n).alloc).sum();
        }
        self.findings.retain(|f| !f.nodes.is_empty());
        self.badges =
            self.findings.iter().enumerate().flat_map(|(i, f)| f.nodes.iter().map(move |&n| (n, i))).collect();
        self.unreadable = tree.ids().filter(|&i| tree.node(i).is_unreadable()).collect();
        self.version += 1;
    }

    pub fn finding(&self, id: NodeId) -> Option<&Finding> {
        self.badges.get(&id).map(|&i| &self.findings[i])
    }
}

pub struct ScanJob {
    pub root: PathBuf,
    pub progress: Arc<Progress>,
    pub started: Instant,
    /// Used space on the drive, to show how far along the scan is.
    pub expected: Option<u64>,
    result: Receiver<Result<Box<Scanned>, ScanError>>,
}

struct RescanJob {
    node: NodeId,
    generation: u64,
    result: Receiver<Result<Entry, ScanError>>,
}

pub struct DupeJob {
    pub progress: Arc<DupeProgress>,
    generation: u64,
    result: Receiver<Option<Vec<DupeGroup>>>,
}

pub struct DeleteJob {
    pub progress: Arc<DeleteProgress>,
    pub items: Vec<Item>,
    pub outcomes: Vec<Outcome>,
    pub mode: Mode,
    /// Each result, with a fresh look at a folder that only partly went.
    results: Receiver<(Outcome, Option<Entry>)>,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    tab: Tab,
    treemap: bool,
    largest_min_mb: u64,
    dupes_min_mb: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { tab: Tab::Folders, treemap: true, largest_min_mb: 100, dupes_min_mb: 1 }
    }
}

pub struct App {
    snapshots: Option<PathBuf>,
    drives: Vec<Drive>,
    elevated: bool,
    tab: Tab,
    scan: Option<ScanJob>,
    rescan: Option<RescanJob>,
    dupe_job: Option<DupeJob>,
    data: Option<Box<Scanned>>,
    /// Which scan `data` is. Results of older jobs are dropped.
    generation: u64,
    marks: Marks,
    dialog: Option<DeleteDialog>,
    bin: Option<BinInfo>,
    bin_job: Option<Receiver<(Option<BinInfo>, Option<String>)>>,
    notice: Option<String>,
    log: Log,
    /// What the log says, newest first.
    history: Vec<Deletion>,
    folders: FoldersView,
    largest: LargestView,
    growth: GrowthView,
    dupes: DupesView,
}

impl App {
    /// `data_dir` is where scans are remembered. `folder` is scanned right away.
    pub fn new(cc: &eframe::CreationContext<'_>, data_dir: Option<PathBuf>, folder: Option<PathBuf>) -> Self {
        let settings: Settings =
            cc.storage.and_then(|s| eframe::get_value(s, eframe::APP_KEY)).unwrap_or_default();
        theme::install(&cc.egui_ctx);
        let mut app = App {
            log: Log::new(data_dir.as_deref()),
            history: Vec::new(),
            snapshots: data_dir.map(|d| d.join("snapshots")),
            drives: drives::list(),
            elevated: platform::is_elevated(),
            tab: settings.tab,
            scan: None,
            rescan: None,
            dupe_job: None,
            data: None,
            generation: 0,
            marks: Marks::default(),
            dialog: None,
            bin: None,
            bin_job: None,
            notice: None,
            folders: FoldersView::new(settings.treemap),
            largest: LargestView::new(settings.largest_min_mb),
            growth: GrowthView::default(),
            dupes: DupesView::new(settings.dupes_min_mb),
        };
        app.refresh_history();
        app.refresh_bin(&cc.egui_ctx);
        if let Some(folder) = folder {
            app.start_scan(folder, &cc.egui_ctx);
        }
        app
    }

    fn refresh_history(&mut self) {
        match self.log.read() {
            Ok(entries) => self.history = entries,
            Err(e) => self.notice = Some(format!("The history can't be read: {e}")),
        }
    }

    fn start_scan(&mut self, root: PathBuf, ctx: &egui::Context) {
        if self.scan.is_some() {
            return;
        }
        // The result isn't on the History page, so don't stay there.
        if self.tab == Tab::History {
            self.tab = Tab::Folders;
        }
        self.drives = drives::list();
        let drive = self.drives.iter().find(|d| d.mount == root).cloned();
        let progress = Arc::new(Progress::default());
        let (tx, result) = channel();
        let started = Instant::now();
        self.scan = Some(ScanJob {
            root: root.clone(),
            progress: progress.clone(),
            started,
            expected: drive.as_ref().map(Drive::used),
            result,
        });
        let (ctx, elevated, snapshots) = (ctx.clone(), self.elevated, self.snapshots.clone());
        std::thread::spawn(move || {
            let done = scan::scan(&root, &progress).map(|tree| {
                let mut s = Scanned {
                    tree,
                    drive,
                    took: started.elapsed(),
                    findings: Vec::new(),
                    badges: HashMap::new(),
                    unreadable: Vec::new(),
                    earlier: Vec::new(),
                    growth: None,
                    growth_error: None,
                    version: 0,
                };
                s.refresh_findings();
                if let Some(dir) = snapshots {
                    remember(&mut s, &dir, elevated);
                }
                Box::new(s)
            });
            let _ = tx.send(done);
            ctx.request_repaint();
        });
    }

    fn start_rescan(&mut self, node: NodeId, ctx: &egui::Context) {
        let Some(data) = &self.data else { return };
        let path = data.tree.path(node);
        let (tx, result) = channel();
        self.rescan = Some(RescanJob { node, generation: self.generation, result });
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(scan::scan_entry(&path, &Progress::default()));
            ctx.request_repaint();
        });
    }

    fn start_dupes(&mut self, min: u64, ctx: &egui::Context) {
        let Some(data) = &self.data else { return };
        let candidates = dupes::candidates(&data.tree, min);
        let progress = Arc::new(DupeProgress::default());
        let (tx, result) = channel();
        self.dupes.groups = None;
        self.dupe_job = Some(DupeJob { progress: progress.clone(), generation: self.generation, result });
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(dupes::find(candidates, &progress));
            ctx.request_repaint();
        });
    }

    /// Runs a deletion the user approved in the dialog.
    fn start_delete(&mut self, approval: Approval, items: Vec<Item>, mode: Mode, ctx: &egui::Context) {
        let progress = Arc::new(DeleteProgress::default());
        let (tx, results) = channel();
        self.dialog = Some(DeleteDialog::Running(DeleteJob {
            progress: progress.clone(),
            items,
            outcomes: Vec::new(),
            mode,
            results,
        }));
        let (ctx, log) = (ctx.clone(), self.log.clone());
        std::thread::spawn(move || {
            delete::run(approval, &log, &progress, |outcome| {
                let look_again = !outcome.gone && outcome.path.is_dir();
                let left = look_again.then(|| scan::scan_entry(&outcome.path, &Progress::default()).ok()).flatten();
                let _ = tx.send((outcome, left));
                ctx.request_repaint();
            });
            drop(tx);
            ctx.request_repaint();
        });
    }

    /// Empties the Recycle Bin after the user approved it in the dialog.
    fn start_empty_bin(&mut self, approval: BinApproval, ctx: &egui::Context) {
        let (tx, result) = channel();
        self.bin_job = Some(result);
        let (ctx, drive, log) = (ctx.clone(), self.bin_drive(), self.log.clone());
        std::thread::spawn(move || {
            let outcome = delete::empty_bin(approval, &log);
            let error = outcome.error.map(|e| format!("The {} could not be emptied: {e}", platform::BIN_NAME));
            let not_logged = outcome.not_logged.map(|e| format!("This couldn't be written to the history: {e}"));
            let _ = tx.send((platform::recycle_bin_info(&drive), error.or(not_logged)));
            ctx.request_repaint();
        });
    }

    fn refresh_bin(&mut self, ctx: &egui::Context) {
        let (tx, result) = channel();
        self.bin_job = Some(result);
        let (ctx, drive) = (ctx.clone(), self.bin_drive());
        std::thread::spawn(move || {
            let _ = tx.send((platform::recycle_bin_info(&drive), None));
            ctx.request_repaint();
        });
    }

    /// The drive whose Recycle Bin is shown: the scanned one, or the first.
    fn bin_drive(&self) -> PathBuf {
        self.data
            .as_ref()
            .and_then(|d| platform::drive_root(d.tree.root_path()))
            .or_else(|| self.drives.first().map(|d| d.mount.clone()))
            .unwrap_or_default()
    }

    /// Picks up whatever the background jobs have finished.
    fn poll(&mut self, ctx: &egui::Context) {
        // While a dialog lists items of the current scan, leave that scan alone.
        if self.dialog.is_none() {
            match self.scan.as_ref().map(|j| j.result.try_recv()) {
                Some(Ok(Ok(data))) => {
                    self.scan = None;
                    self.generation += 1;
                    self.marks.clear();
                    self.folders.reset();
                    self.dupes.groups = None;
                    self.growth.reset();
                    if let Some(j) = &self.dupe_job {
                        j.progress.cancel();
                    }
                    self.data = Some(data);
                    self.drives = drives::list();
                    self.refresh_bin(ctx);
                }
                Some(Ok(Err(e))) => {
                    self.scan = None;
                    if !matches!(e, ScanError::Cancelled) {
                        self.notice = Some(e.to_string());
                    }
                }
                Some(Err(TryRecvError::Disconnected)) => {
                    self.scan = None;
                    self.notice = Some("The scan stopped unexpectedly.".into());
                }
                Some(Err(TryRecvError::Empty)) | None => {}
            }
            if let Some(Ok(result)) = self.rescan.as_ref().map(|j| j.result.try_recv()) {
                let job = self.rescan.take().expect("just checked");
                match (result, &mut self.data) {
                    (Ok(entry), Some(data))
                        if job.generation == self.generation && !data.tree.node(job.node).is_removed() =>
                    {
                        data.tree.replace(job.node, entry);
                        self.marks.prune(&data.tree);
                        data.refresh_findings();
                    }
                    (Err(e), _) => self.notice = Some(e.to_string()),
                    _ => {}
                }
            }
        }
        if let Some(job) = &self.dupe_job {
            match job.result.try_recv() {
                Ok(found) => {
                    if job.generation == self.generation && let Some(groups) = found {
                        self.dupes.unreadable = job.progress.unreadable.load(std::sync::atomic::Ordering::Relaxed);
                        self.dupes.groups = Some(groups);
                    }
                    self.dupe_job = None;
                }
                Err(TryRecvError::Disconnected) => self.dupe_job = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(Ok((info, error))) = self.bin_job.as_ref().map(|j| j.try_recv()) {
            self.bin = info;
            self.bin_job = None;
            self.drives = drives::list();
            self.refresh_history();
            if error.is_some() {
                self.notice = error;
            }
        }
        self.poll_delete(ctx);

        let busy = self.scan.is_some()
            || self.rescan.is_some()
            || self.dupe_job.is_some()
            || matches!(self.dialog, Some(DeleteDialog::Running(_)));
        if busy {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn poll_delete(&mut self, ctx: &egui::Context) {
        let Some(DeleteDialog::Running(job)) = &mut self.dialog else { return };
        let Some(data) = &mut self.data else { return };
        let mut changed = false;
        let finished = loop {
            match job.results.try_recv() {
                Ok((outcome, left)) => {
                    let node = job.items[job.outcomes.len()].node;
                    if outcome.gone {
                        data.tree.remove(node);
                    } else if let Some(entry) = left {
                        data.tree.replace(node, entry);
                    }
                    job.outcomes.push(outcome);
                    changed = true;
                }
                Err(e) => break e == TryRecvError::Disconnected,
            }
        };
        if changed {
            self.marks.prune(&data.tree);
            data.after_change();
        }
        if finished {
            let Some(DeleteDialog::Running(job)) = self.dialog.take() else { return };
            self.dialog = Some(DeleteDialog::Done { items: job.items, outcomes: job.outcomes, mode: job.mode });
            self.refresh_history();
            self.refresh_bin(ctx);
        }
    }

    fn handle(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::Scan(root) => self.start_scan(root, ctx),
            Action::PickFolder => {
                if let Some(folder) = rfd::FileDialog::new().set_title("Folder to scan").pick_folder() {
                    self.start_scan(folder, ctx);
                }
            }
            Action::StopScan => {
                if let Some(j) = &self.scan {
                    j.progress.cancel();
                }
            }
            Action::StopDupes => {
                if let Some(j) = &self.dupe_job {
                    j.progress.cancel();
                }
            }
            Action::Reveal(path) => {
                if let Err(e) = opener::reveal(&path) {
                    self.notice = Some(format!("Can't show {}: {e}", path.display()));
                }
            }
            Action::Copy(path) => ctx.copy_text(path.display().to_string()),
            Action::DismissNotice => self.notice = None,
            Action::ClearMarks => self.marks.clear(),
            Action::AskEmptyBin => self.dialog = Some(DeleteDialog::empty_bin(self.bin_drive())),
            Action::RestartElevated => match platform::relaunch_elevated() {
                Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Err(e) => self.notice = Some(e),
            },
            Action::FindDupes(min) => self.start_dupes(min, ctx),
            Action::Rescan(node) => self.start_rescan(node, ctx),
            Action::SetMark(node, true) => self.mark(&[node]),
            Action::MarkAll(nodes) => self.mark(&nodes),
            Action::SetMark(node, false) => self.marks.remove(node),
            Action::Select(node) => {
                if let Some(d) = &self.data {
                    self.folders.select(&d.tree, node);
                }
            }
            Action::ShowInTree(node) => {
                if let Some(d) = &self.data {
                    self.folders.select(&d.tree, node);
                    self.tab = Tab::Folders;
                }
            }
            Action::Zoom(node) => self.folders.zoom(node),
            Action::Compare(path) => {
                if let Some(d) = &mut self.data {
                    compare(d, &path);
                }
            }
            Action::Review => {
                if let Some(d) = &self.data
                    && !self.marks.is_empty()
                {
                    self.dialog = Some(DeleteDialog::review(d, &self.marks, &self.dupes));
                }
            }
        }
    }

    /// Adds items the user picked to the delete list, except protected ones.
    fn mark(&mut self, nodes: &[NodeId]) {
        let Some(data) = &self.data else { return };
        let mut refused: Vec<String> = Vec::new();
        for &node in nodes {
            let name = data.tree.name(node);
            let why = if data.tree.node(node).is_removed() {
                continue;
            } else if node == Tree::ROOT {
                Some("This is what you scanned. Pick things inside it instead.".into())
            } else if data.tree.node(node).is_lossy() {
                Some("Its name has characters this app can't handle.".into())
            } else if data.finding(node).is_some_and(|f| f.rule.verdict == Verdict::Leave) {
                Some("Best left alone. The Suggestions tab says why.".into())
            } else {
                delete::check(&data.tree.path(node)).err()
            };
            match why {
                Some(why) => refused.push(format!("{name} can't be marked. {why}")),
                None => self.marks.add(&data.tree, node),
            }
        }
        self.notice = match refused.len() {
            0 => None,
            1 => refused.pop(),
            n => Some(format!("{} (and {} more)", refused[0], n - 1)),
        };
    }

    fn sidebar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let side = Sidebar {
            drives: &self.drives,
            scanning: self.scan.is_some(),
            elevated: self.elevated,
            bin: self.bin,
            bin_busy: self.bin_job.is_some(),
        };
        side.show(ui, &mut self.tab, actions);
    }

    /// What is on the delete list. Only there if something is.
    fn marked_bar(&self, ui: &mut egui::Ui, data: &Scanned, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            ui.label(theme::bold(format!("{} marked", views::items(self.marks.len()))));
            ui.weak(views::size(self.marks.total(&data.tree)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(theme::primary("Review and delete…")).clicked() {
                    actions.push(Action::Review);
                }
                if ui.add(theme::quiet("Unmark all")).clicked() {
                    actions.push(Action::ClearMarks);
                }
            });
        });
    }

    fn page(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        if let Some(n) = &self.notice {
            ui.horizontal(|ui| {
                views::warn(ui, n.as_str());
                if ui.add(theme::quiet("Dismiss")).clicked() {
                    actions.push(Action::DismissNotice);
                }
            });
        }
        if self.tab == Tab::History {
            title(ui, "History", |ui| {
                if let Some(file) = self.log.file().filter(|_| !self.history.is_empty())
                    && ui.button("Show log file").clicked()
                {
                    actions.push(Action::Reveal(file.to_path_buf()));
                }
            });
            ui.weak("Everything you deleted with this app. The list stays on this computer.");
            ui.add_space(10.0);
            views::history::show(ui, &self.history, actions);
            return;
        }
        let Some(data) = self.data.as_deref() else {
            match &self.scan {
                Some(job) => views::header::first_scan(ui, job, actions),
                None => views::header::start(ui, &self.drives, actions),
            }
            return;
        };
        if let Some(job) = &self.scan {
            views::header::next_scan(ui, job, actions);
            ui.add_space(8.0);
        }
        let name = match self.tab {
            Tab::Folders => "Folders",
            Tab::Largest => "Largest files",
            Tab::Suggestions => "Suggestions",
            Tab::Growth => "Growth",
            Tab::Dupes => "Duplicates",
            Tab::History => "History",
        };
        title(ui, name, |ui| {
            if self.tab == Tab::Folders {
                ui.toggle_value(&mut self.folders.treemap, "Map");
            }
        });
        views::header::summary(ui, data);
        ui.add_space(10.0);
        let marks = &self.marks;
        match self.tab {
            Tab::Folders => {
                let keys = self.dialog.is_none();
                self.folders.show(ui, data, marks, keys, actions);
            }
            Tab::Largest => self.largest.show(ui, data, marks, actions),
            Tab::Suggestions => views::suggestions::show(ui, data, marks, actions),
            Tab::Growth => self.growth.show(ui, data, marks, self.elevated, actions),
            Tab::Dupes => self.dupes.show(ui, data, marks, self.dupe_job.as_ref(), actions),
            Tab::History => {}
        }
    }

    fn dialog(&mut self, ctx: &egui::Context) {
        use crate::views::delete_dialog::Answer;
        let Some(dialog) = &mut self.dialog else { return };
        match dialog.show(ctx, self.bin) {
            Answer::None => {}
            Answer::Close => self.dialog = None,
            Answer::Delete { approval, items, mode } => self.start_delete(approval, items, mode, ctx),
            Answer::EmptyBin(approval) => {
                self.dialog = None;
                self.start_empty_bin(approval, ctx);
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        let mut actions = Vec::new();

        let p = theme::palette(ui);
        egui::Panel::left("side")
            .resizable(false)
            .exact_size(224.0)
            .show_separator_line(false)
            .frame(theme::padded(p.side, 8, 16))
            .show(ui, |ui| self.sidebar(ui, &mut actions));
        if let Some(data) = self.data.as_deref().filter(|_| !self.marks.is_empty()) {
            egui::Panel::bottom("marked")
                .show_separator_line(false)
                .frame(theme::padded(p.hover, 24, 12))
                .show(ui, |ui| self.marked_bar(ui, data, &mut actions));
        }
        egui::CentralPanel::default()
            .frame(theme::padded(p.page, 24, 18))
            .show(ui, |ui| self.page(ui, &mut actions));

        self.dialog(&ctx);
        for a in actions {
            // Nothing behind an open dialog may change what it is about.
            if self.dialog.is_none() {
                self.handle(a, &ctx);
            }
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let settings = Settings {
            tab: self.tab,
            treemap: self.folders.treemap,
            largest_min_mb: self.largest.min_mb,
            dupes_min_mb: self.dupes.min_mb,
        };
        eframe::set_value(storage, eframe::APP_KEY, &settings);
    }
}

/// A page's name, with its controls at the far end.
fn title(ui: &mut egui::Ui, name: &str, controls: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.label(theme::bold(name).size(21.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), controls);
    });
}

/// Saves this scan for later and compares it with the one before it.
fn remember(s: &mut Scanned, dir: &Path, elevated: bool) {
    s.earlier = snapshot::list(dir, s.tree.root_path());
    if let Some(last) = s.earlier.first().map(|e| e.path.clone()) {
        compare(s, &last);
    }
    let used = s.drive.as_ref().map(Drive::used);
    if let Err(e) = Snapshot::take(&s.tree, used, elevated).save(dir) {
        s.growth_error = Some(format!("This scan could not be saved for later comparison: {e}"));
    }
}

fn compare(s: &mut Scanned, with: &Path) {
    match Snapshot::load(with) {
        Ok(old) => {
            let rows = snapshot::growth(&old, &s.tree, GROWTH_MIN);
            s.growth = Some((old.header, rows));
            s.growth_error = None;
        }
        Err(e) => {
            s.growth = None;
            s.growth_error = Some(e.to_string());
        }
    }
}

mod pictures;

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use rusty_cleanup_core::history::{How, Status};
    use std::fs;

    /// The whole app, scanning a small made-up folder.
    struct Fixture {
        files: tempfile::TempDir,
        _data: tempfile::TempDir,
        h: Harness<'static, App>,
    }

    const FILES: [(&str, usize, u8); 7] = [
        ("photos/holiday.mp4", 3_000_000, 1),
        ("downloads/holiday copy.mp4", 3_000_000, 1),
        ("site/node_modules/lib/bundle.js", 1_200_000, 2),
        ("rustproj/target/debug/app.exe", 4_500_000, 3),
        ("keep/thesis.docx", 800_000, 4),
        ("site/package.json", 2, 5),
        ("rustproj/Cargo.toml", 2, 6),
    ];

    fn start(theme: egui::Theme) -> Fixture {
        let (files, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        for (name, size, fill) in FILES {
            let path = files.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, vec![fill; size]).unwrap();
        }
        let (folder, data_dir) = (files.path().to_path_buf(), data.path().to_path_buf());
        let mut builder = Harness::builder().with_size([1240.0, 800.0]).with_theme(theme);
        if std::env::var_os("RC_SHOTS").is_some() {
            builder = builder.wgpu();
        }
        let h = builder.build_eframe(move |cc| App::new(cc, Some(data_dir), Some(folder)));
        let mut f = Fixture { files, _data: data, h };
        f.wait(|a| a.scan.is_none() && a.data.is_some());
        f
    }

    impl Fixture {
        fn wait(&mut self, done: impl Fn(&App) -> bool) {
            let started = Instant::now();
            while !done(self.h.state()) {
                assert!(started.elapsed() < Duration::from_secs(20), "timed out");
                std::thread::sleep(Duration::from_millis(5));
                self.h.step();
            }
            self.h.run_steps(3);
        }

        fn click(&mut self, label: &str) {
            self.h.get_by_label(label).click();
            self.h.run_steps(3);
        }

        fn tab(&mut self, tab: Tab) {
            self.h.state_mut().tab = tab;
            self.h.run_steps(3);
        }

        fn id(&self, rel: &str) -> NodeId {
            self.h.state().data.as_ref().unwrap().tree.find(&self.files.path().join(rel)).unwrap()
        }

        fn mark(&mut self, rel: &str) {
            let id = self.id(rel);
            self.h.state_mut().mark(&[id]);
            self.h.run_steps(3);
        }

        /// Which of the made-up files still exist, unchanged.
        fn left(&self) -> Vec<&'static str> {
            let same = |(name, size, fill): &(&str, usize, u8)| {
                fs::read(self.files.path().join(name)).is_ok_and(|b| b.len() == *size && b.iter().all(|x| x == fill))
            };
            FILES.iter().filter(|f| same(f)).map(|f| f.0).collect()
        }

        /// Set `RC_SHOTS` to a folder to get pictures of the tests. Add
        /// `--test-threads=1`: some graphics drivers crash otherwise.
        fn picture(&mut self, name: &str) {
            if let Some(dir) = std::env::var_os("RC_SHOTS") {
                self.h.render().unwrap().save(Path::new(&dir).join(format!("{name}.png"))).unwrap();
            }
        }
    }

    #[test]
    fn using_every_tab_without_confirming_deletes_nothing() {
        let mut f = start(egui::Theme::Dark);
        let photos = f.id("photos/holiday.mp4");
        let ctx = f.h.ctx.clone();
        f.h.state_mut().handle(Action::Select(photos), &ctx);
        f.h.run_steps(5);
        f.picture("folders");
        for (tab, name) in [(Tab::Largest, "largest"), (Tab::Suggestions, "suggestions"), (Tab::Growth, "growth")] {
            f.h.state_mut().largest.min_mb = 0;
            f.tab(tab);
            f.picture(name);
        }
        f.tab(Tab::Dupes);
        f.click("Find duplicates");
        f.wait(|a| a.dupe_job.is_none());
        assert_eq!(f.h.state().dupes.groups.as_ref().unwrap().len(), 1);
        assert!(f.h.state().marks.is_empty(), "finding things must not mark them");
        f.click("Mark all but newest");
        assert_eq!(f.h.state().marks.len(), 1);
        f.picture("duplicates");

        f.click("Review and delete…");
        f.picture("review");
        assert_eq!(f.left().len(), FILES.len());
        f.click("Cancel");
        assert!(f.h.state().dialog.is_none());
        f.h.run_steps(20);
        assert_eq!(f.left().len(), FILES.len());
        f.tab(Tab::History);
        f.picture("history-empty");
        assert!(f.h.state().history.is_empty(), "nothing deleted, nothing logged");
    }

    #[test]
    fn a_confirmed_delete_removes_only_what_was_listed() {
        let mut f = start(egui::Theme::Light);
        f.picture("folders-light");
        f.mark("rustproj/target");
        f.mark("photos/holiday.mp4");
        f.click("Review and delete…");
        f.click("Delete permanently. Frees the space now. Can't be undone.");
        f.click("Delete permanently…");
        f.picture("really");
        assert_eq!(f.left().len(), FILES.len(), "nothing may go before the last click");
        f.click("Delete forever");
        f.wait(|a| matches!(a.dialog, Some(DeleteDialog::Done { .. })));
        f.picture("done");
        let gone = ["photos/holiday.mp4", "rustproj/target/debug/app.exe"];
        let expected: Vec<_> = FILES.iter().map(|x| x.0).filter(|n| !gone.contains(n)).collect();
        assert_eq!(f.left(), expected);
        f.click("Close");
        let app = f.h.state();
        assert!(app.marks.is_empty());
        let tree = &app.data.as_ref().unwrap().tree;
        assert_eq!(tree.node(Tree::ROOT).files, 5);

        // Both are in the history, also after a restart.
        f.click("History");
        f.picture("history");
        let saved = f.h.state().log.read().unwrap();
        assert_eq!(saved, f.h.state().history);
        let mut logged: Vec<_> = saved.iter().map(|e| (PathBuf::from(&e.path), e.how, e.status)).collect();
        logged.sort_by(|a, b| a.0.cmp(&b.0));
        let expected = ["photos/holiday.mp4", "rustproj/target"]
            .map(|n| (f.files.path().join(n), How::Permanent, Status::Deleted));
        assert_eq!(logged, expected);
    }

    #[test]
    fn the_first_page_waits_for_a_click() {
        let data = tempfile::tempdir().unwrap();
        let data_dir = data.path().to_path_buf();
        let mut builder = Harness::builder().with_size([1240.0, 800.0]).with_theme(egui::Theme::Dark);
        if std::env::var_os("RC_SHOTS").is_some() {
            builder = builder.wgpu();
        }
        let h = builder.build_eframe(move |cc| App::new(cc, Some(data_dir), None));
        let mut f = Fixture { files: tempfile::tempdir().unwrap(), _data: data, h };
        f.wait(|a| a.bin_job.is_none());
        f.h.run_steps(10);
        f.picture("start");
        assert!(f.h.state().scan.is_none() && f.h.state().data.is_none());
    }

    #[test]
    fn growth_shows_what_was_added_since_the_last_scan() {
        let mut f = start(egui::Theme::Dark);
        fs::write(f.files.path().join("keep/new video.mp4"), vec![9; 60 << 20]).unwrap();
        let (root, ctx) = (f.files.path().to_path_buf(), f.h.ctx.clone());
        f.h.state_mut().data = None;
        f.h.state_mut().handle(Action::Scan(root), &ctx);
        f.wait(|a| a.scan.is_none() && a.data.is_some());
        f.tab(Tab::Growth);
        f.picture("growth-after");
        let (_, rows) = f.h.state().data.as_ref().unwrap().growth.as_ref().unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].path.ends_with("new video.mp4"));
    }

    /// Opens the app on a real folder. It only looks. For example:
    /// `RC_ROOT=C:/ RC_SHOTS=target/shots cargo test --release -p rusty-cleanup real -- --ignored --nocapture`
    #[test]
    #[ignore = "needs RC_ROOT"]
    fn a_real_folder() {
        let root = PathBuf::from(std::env::var_os("RC_ROOT").expect("RC_ROOT"));
        let (files, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let data_dir = data.path().to_path_buf();
        let h = Harness::builder()
            .with_size([1240.0, 800.0])
            .wgpu()
            .allow_missing_glyphs()
            .build_eframe(move |cc| App::new(cc, Some(data_dir), Some(root)));
        let mut f = Fixture { files, _data: data, h };
        let started = Instant::now();
        let mut pictured = false;
        while f.h.state().data.is_none() {
            std::thread::sleep(Duration::from_millis(50));
            f.h.step();
            if !pictured && started.elapsed() > Duration::from_secs(1) {
                pictured = true;
                f.picture("real-scanning");
            }
        }
        println!("scan and analysis: {:?}", started.elapsed());
        f.h.run_steps(5);
        for (tab, name) in [
            (Tab::Folders, "folders"),
            (Tab::Largest, "largest"),
            (Tab::Suggestions, "suggestions"),
            (Tab::Growth, "growth"),
        ] {
            let t = Instant::now();
            f.h.state_mut().tab = tab;
            f.h.step();
            let first = t.elapsed();
            let t = Instant::now();
            f.h.run_steps(10);
            println!("{name}: first frame {first:?}, then {:?} each", t.elapsed() / 10);
            f.picture(&format!("real-{name}"));
        }
        assert!(f.h.state().marks.is_empty());
        assert!(f.h.state().dialog.is_none());
    }

    #[test]
    fn system_folders_and_the_scanned_folder_cannot_be_marked() {
        let mut f = start(egui::Theme::Dark);
        f.h.state_mut().mark(&[Tree::ROOT]);
        assert!(f.h.state().marks.is_empty());
        assert!(f.h.state().notice.is_some());
        let (drive, system) = if cfg!(windows) { (r"C:\", "Windows") } else { ("/", "usr") };
        let tree = Tree::new(drive.into(), Entry::dir("", vec![Entry::dir(system, vec![Entry::file("x", 1)])]));
        let system = tree.find(&Path::new(drive).join(system)).unwrap();
        f.h.state_mut().data.as_mut().unwrap().tree = tree;
        f.h.state_mut().mark(&[system]);
        assert!(f.h.state().marks.is_empty());
    }
}
