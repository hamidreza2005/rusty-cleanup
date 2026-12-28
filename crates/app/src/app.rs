//! State, background jobs, and the one place where things users ask for happen.

use crate::views::delete_dialog::{DeleteDialog, Item};
use crate::views::{self, dupes::DupesView, folders::FoldersView, growth::GrowthView, largest::LargestView};
use eframe::egui;
use rusty_cleanup_core::delete::{self, Approval, BinApproval, DeleteProgress, Mode, Outcome};
use rusty_cleanup_core::drives::{self, Drive};
use rusty_cleanup_core::dupes::{self, DupeGroup, DupeProgress};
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
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Tab {
    #[default]
    Folders,
    Largest,
    Suggestions,
    Growth,
    Dupes,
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
    folders: FoldersView,
    largest: LargestView,
    growth: GrowthView,
    dupes: DupesView,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let settings: Settings =
            cc.storage.and_then(|s| eframe::get_value(s, eframe::APP_KEY)).unwrap_or_default();
        let mut app = App {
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
        app.refresh_bin(&cc.egui_ctx);
        app
    }

    fn start_scan(&mut self, root: PathBuf, ctx: &egui::Context) {
        if self.scan.is_some() {
            return;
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
        let (ctx, elevated) = (ctx.clone(), self.elevated);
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
                remember(&mut s, elevated);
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
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            delete::run(approval, &progress, |outcome| {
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
        let (ctx, drive) = (ctx.clone(), self.bin_drive());
        std::thread::spawn(move || {
            let error = delete::empty_bin(approval).err();
            let _ = tx.send((platform::recycle_bin_info(&drive), error));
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
            if let Some(e) = error {
                self.notice = Some(format!("The Recycle Bin could not be emptied: {e}"));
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
            Action::ClearMarks => self.marks.clear(),
            Action::AskEmptyBin => self.dialog = Some(DeleteDialog::EmptyBin { drive: self.bin_drive() }),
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

    fn top_bar(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        views::drives::show(ui, &self.drives, self.scan.as_ref(), self.data.as_deref(), self.elevated, actions);
        if let Some(n) = &self.notice {
            ui.colored_label(views::warning(ui), format!("⚠ {n}"));
        }
    }

    fn bottom_bar(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            match &self.data {
                Some(d) if !self.marks.is_empty() => {
                    let total = views::size(self.marks.total(&d.tree));
                    ui.strong(format!("Marked: {} · {total}", views::items(self.marks.len())));
                    if ui.button("Review and delete…").clicked() {
                        actions.push(Action::Review);
                    }
                    if ui.button("Unmark all").clicked() {
                        actions.push(Action::ClearMarks);
                    }
                }
                _ => {
                    ui.weak("Nothing marked. Tick items to put them on the delete list.");
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let Some(bin) = self.bin.filter(|b| b.items > 0) else { return };
                if ui.add_enabled(self.bin_job.is_none(), egui::Button::new("Empty…")).clicked() {
                    actions.push(Action::AskEmptyBin);
                }
                ui.label(format!("Recycle Bin: {}", views::size(bin.bytes)))
                    .on_hover_text("Recycled items keep using space until the bin is emptied.");
            });
        });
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

        egui::Panel::top("top").show(ui, |ui| {
            ui.add_space(4.0);
            self.top_bar(ui, &mut actions);
            ui.add_space(4.0);
        });
        egui::Panel::bottom("bottom").show(ui, |ui| {
            ui.add_space(4.0);
            self.bottom_bar(ui, &mut actions);
            ui.add_space(4.0);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            let Some(data) = self.data.as_deref() else {
                ui.centered_and_justified(|ui| {
                    ui.label(if self.scan.is_some() {
                        "Scanning. This only reads folder listings and changes nothing."
                    } else {
                        "Pick a drive above, or scan a single folder.\nScanning changes nothing on your disk."
                    });
                });
                return;
            };
            ui.horizontal(|ui| {
                for (tab, name) in [
                    (Tab::Folders, "Folders"),
                    (Tab::Largest, "Largest files"),
                    (Tab::Suggestions, "Suggestions"),
                    (Tab::Growth, "Growth"),
                    (Tab::Dupes, "Duplicates"),
                ] {
                    ui.selectable_value(&mut self.tab, tab, name);
                }
            });
            ui.separator();
            let marks = &self.marks;
            match self.tab {
                Tab::Folders => {
                    let keys = self.dialog.is_none();
                    self.folders.show(ui, data, marks, keys, &mut actions);
                }
                Tab::Largest => self.largest.show(ui, data, marks, &mut actions),
                Tab::Suggestions => views::suggestions::show(ui, data, marks, &mut actions),
                Tab::Growth => self.growth.show(ui, data, marks, self.elevated, &mut actions),
                Tab::Dupes => self.dupes.show(ui, data, marks, self.dupe_job.as_ref(), &mut actions),
            }
        });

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

fn snapshots_dir() -> Option<PathBuf> {
    platform::app_data_dir().map(|d| d.join("snapshots"))
}

/// Saves this scan for later and compares it with the one before it.
fn remember(s: &mut Scanned, elevated: bool) {
    let Some(dir) = snapshots_dir() else { return };
    s.earlier = snapshot::list(&dir, s.tree.root_path());
    if let Some(last) = s.earlier.first().map(|e| e.path.clone()) {
        compare(s, &last);
    }
    let used = s.drive.as_ref().map(Drive::used);
    if let Err(e) = Snapshot::take(&s.tree, used, elevated).save(&dir) {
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
