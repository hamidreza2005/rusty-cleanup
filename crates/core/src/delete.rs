//! Deleting. Three things stand in front of it:
//!
//! 1. An [`Approval`], the only way to start. It is made in exactly one place,
//!    the button in the app's confirmation dialog. `tests/no_silent_deletes.rs`
//!    fails if that changes.
//! 2. The guard in [`check`], which refuses system locations and main folders
//!    even then.
//! 3. A fresh look at everything on the list, before the first item goes: it
//!    must not have grown, and together it must be within the [`limits`]. If
//!    that can't be checked, nothing is deleted.
//!
//! Everything that goes is written to the [`Log`]. A log that can't be written
//! doesn't stop the deletion: the disk may be full, which is why people use
//! this app. The outcome says so instead.

use crate::format::size;
use crate::history::{Entry, How, Log, Status};
use crate::limits::{self, LIMITS, Level, Limits};
use crate::platform::{self, BinInfo, Guard, Protected};
use crate::scan::{self, Measured};
use crate::tree::path_within;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Recoverable. Items that don't fit are left alone, never destroyed.
    RecycleBin,
    Permanent,
}

/// An item on the delete list, with the size the user was shown.
#[derive(Clone, Debug)]
pub struct Listed {
    pub path: PathBuf,
    pub size: u64,
}

/// Proof that the user was shown these exact items and chose to delete them.
/// Used up by [`run`], so one "yes" can never delete twice.
pub struct Approval {
    scanned: PathBuf,
    items: Vec<Listed>,
    mode: Mode,
    typed: String,
}

impl Approval {
    /// Call this only from the handler of the user's click on the final
    /// confirmation button, with the items that were on screen. `scanned` is
    /// the folder whose scan they were picked from, and `typed` what the user
    /// typed if the list was big enough to ask.
    pub fn given_by_user(scanned: PathBuf, items: Vec<Listed>, mode: Mode, typed: String) -> Self {
        Approval { scanned, items, mode, typed }
    }
}

/// Proof that the user chose to empty the Recycle Bin of this drive.
pub struct BinApproval {
    drive: PathBuf,
    shown: u64,
    typed: String,
}

impl BinApproval {
    /// Same rule as [`Approval::given_by_user`]. `shown` is the size of the
    /// bin the user was told.
    pub fn bin_given_by_user(drive: PathBuf, shown: u64, typed: String) -> Self {
        BinApproval { drive, shown, typed }
    }
}

/// Deletes the approved items one after another, handing over each result.
pub fn run(approval: Approval, log: &Log, progress: &DeleteProgress, done: impl FnMut(Outcome)) {
    let used = platform::used_space(&approval.scanned);
    run_within(approval, &LIMITS, used, log, progress, done)
}

/// [`run`] with the limits and the fill of the drive given, so tests can try
/// them on small files.
fn run_within(
    approval: Approval,
    limits: &Limits,
    used: Option<u64>,
    log: &Log,
    progress: &DeleteProgress,
    mut done: impl FnMut(Outcome),
) {
    let cleared = clear(&approval, limits, used, progress);
    for (item, cleared) in approval.items.iter().zip(cleared) {
        if progress.is_cancelled() {
            break;
        }
        let how = How::from(approval.mode);
        let announced = log.add(&Entry::started(how, &item.path, item.size));
        let freed_before = progress.freed.load(Relaxed);
        // Looked at again: a drive may have been connected since the check.
        let mut outcome = match cleared.and_then(|()| in_scan(&approval.scanned, &item.path)) {
            Ok(()) => delete(&item.path, approval.mode, item.size.saturating_add(limits.growth), progress),
            Err(why) => Outcome::refused(&item.path, why),
        };
        let freed = progress.freed.load(Relaxed) - freed_before;
        let (status, size) = match approval.mode {
            _ if outcome.gone => (Status::Deleted, if how == How::Permanent { freed } else { item.size }),
            Mode::Permanent if freed > 0 => (Status::Partly, freed),
            _ => (Status::Failed, 0),
        };
        let result = log.add(&Entry {
            status,
            problems: outcome.failure_count,
            reason: outcome.failures.first().map(|f| f.reason.clone()),
            ..Entry::started(how, &item.path, size)
        });
        outcome.not_logged = announced.and(result).err().map(|e| e.to_string());
        done(outcome);
    }
}

/// What came of emptying the bin.
#[derive(Debug, Default)]
pub struct BinOutcome {
    pub error: Option<String>,
    /// Why this isn't in the log, if it isn't.
    pub not_logged: Option<String>,
}

/// Everything that is checked before the first item is touched. One answer
/// per item.
fn clear(approval: &Approval, limits: &Limits, used: Option<u64>, progress: &DeleteProgress) -> Vec<Result<(), String>> {
    let none = |why: &str| vec![Err(why.to_string()); approval.items.len()];
    if let Some(why) = platform::deleting_blocked() {
        return none(why);
    }
    if approval.mode == Mode::Permanent
        && let Some(why) = platform::permanent_blocked()
    {
        return none(why);
    }
    let Some(used) = used else {
        return none("Can't tell how full the drive is, so nothing was deleted.");
    };
    progress.checking.store(true, Relaxed);
    let looked: Vec<_> = approval.items.iter().map(|i| inspect(&approval.scanned, i, limits, progress)).collect();
    progress.checking.store(false, Relaxed);

    // The limits count for the list as a whole, or many small items would slip
    // past them.
    let passed = || looked.iter().flatten();
    let bytes = passed().map(|m| m.bytes).fold(0, u64::saturating_add);
    let files = passed().map(|m| m.files).fold(0, u64::saturating_add);
    let single_file = approval.items.len() == 1 && passed().all(|m| m.is_file);
    let shown = approval.items.iter().map(|i| i.size).fold(0, u64::saturating_add);
    let refusal = match limits.level(bytes, files, single_file, used) {
        Level::TooBig => Some("Together this is more than half of what is on the drive. Delete it in smaller parts."),
        Level::Big if approval.typed.trim() != limits::word(shown) => {
            Some("This is a big deletion, so its size has to be typed. Review it again.")
        }
        _ => None,
    };
    looked.into_iter().map(|m| m.and_then(|_| refusal.map_or(Ok(()), |why| Err(why.to_string())))).collect()
}

/// A fresh look at one item.
fn inspect(scanned: &Path, item: &Listed, limits: &Limits, progress: &DeleteProgress) -> Result<Measured, String> {
    let resolved = check(&item.path)?;
    in_scan(scanned, &item.path)?;
    let now = scan::measure(&resolved, &progress.measure)
        .map_err(|_| "Some of it can't be read, so its size can't be checked. It was left alone.".to_string())?;
    if now.bytes > item.size.saturating_add(limits.growth) {
        return Err(format!(
            "It grew from {} to {} since you reviewed it, so it was left alone.",
            size(item.size),
            size(now.bytes)
        ));
    }
    Ok(now)
}

/// The item must still be where the scan found it: inside the scanned folder,
/// with no folder on the way swapped for a link to somewhere else.
fn in_scan(scanned: &Path, path: &Path) -> Result<(), String> {
    if path_within(scanned, path) {
        return Err("This is what you scanned. Delete things inside it instead.".into());
    }
    if !path_within(path, scanned) || path.components().any(|c| c == Component::ParentDir) {
        return Err("It is not part of the scan.".into());
    }
    // Scans never follow links, so there were none below the scanned folder.
    for folder in path.ancestors().skip(1).take_while(|folder| !path_within(scanned, folder)) {
        if !fs::symlink_metadata(folder).is_ok_and(|md| !md.is_symlink()) {
            return Err("A folder on the way to it has changed since the scan, so it was left alone.".into());
        }
    }
    // Scans stay on one drive, so anything on another one was not reviewed.
    let same_drive = fs::canonicalize(scanned)
        .and_then(|folder| platform::mount_of(&folder))
        .and_then(|drive| Ok(platform::mount_of(path)? == drive))
        .map_err(|e| reason(&e))?;
    if !same_drive {
        return Err("It is not on the same drive as what you scanned, so it was left alone.".into());
    }
    Ok(())
}

/// Whether the bin may be emptied.
fn clear_bin(approval: &BinApproval, limits: &Limits, bin: Option<BinInfo>, used: Option<u64>) -> Result<(), String> {
    if let Some(why) = platform::deleting_blocked().or_else(platform::permanent_blocked) {
        return Err(why.into());
    }
    let (Some(bin), Some(used)) = (bin, used) else {
        return Err("Can't tell how much is in it, so nothing was erased.".into());
    };
    if bin.bytes > approval.shown.saturating_add(limits.growth) {
        return Err("More was put in it since you looked, so nothing was erased.".into());
    }
    // However full it is, a bin must stay possible to empty, so typing is the
    // most that is asked.
    if limits.level(bin.bytes, bin.items, false, used) != Level::Normal && approval.typed.trim() != limits::word(approval.shown)
    {
        return Err("There is a lot in it, so its size has to be typed.".into());
    }
    Ok(())
}

/// Permanently deletes what is in the approved drive's Recycle Bin.
pub fn empty_bin(approval: BinApproval, log: &Log) -> BinOutcome {
    let bin = platform::recycle_bin_info(&approval.drive);
    let used = platform::used_space(&approval.drive);
    let size = bin.unwrap_or_default().bytes;
    let entry = |status, size| Entry { status, ..Entry::started(How::EmptiedBin, &approval.drive, size) };
    let announced = log.add(&entry(Status::Started, size));
    let error = clear_bin(&approval, &LIMITS, bin, used)
        .and_then(|()| platform::empty_recycle_bin(&approval.drive))
        .err();
    let result = log.add(&match &error {
        None => entry(Status::Deleted, size),
        Some(e) => Entry { problems: 1, reason: Some(e.clone()), ..entry(Status::Failed, 0) },
    });
    BinOutcome { error, not_logged: announced.and(result).err().map(|e| e.to_string()) }
}

/// Why the app won't delete `path`, or its resolved form if it may.
pub fn check(path: &Path) -> Result<PathBuf, String> {
    let resolved = platform::resolve(path).map_err(|e| reason(&e))?;
    let mut list = platform::protected_paths(&resolved);
    const OWN: &str = "Rusty Cleanup is using this.";
    list.extend(std::env::current_exe().ok().map(|p| Protected::new(p, Guard::Tree, OWN)));
    list.extend(platform::app_data_dir().map(|p| Protected::new(p, Guard::Tree, OWN)));
    let mounts = platform::mount_points()
        .map_err(|_| "The list of connected drives can't be read, so nothing is deleted.".to_string())?;
    list.extend(mounts.into_iter().map(|p| Protected::new(p, Guard::Item, platform::MOUNTED)));
    match refusal(&resolved, &list) {
        Some(why) => Err(why.to_string()),
        None => Ok(resolved),
    }
}

/// [`check`] for a path that need not exist.
#[cfg(test)]
pub(crate) fn allowed_by_rules(path: &Path) -> bool {
    refusal(path, &platform::protected_paths(path)).is_none()
}

fn refusal(path: &Path, list: &[Protected]) -> Option<&'static str> {
    // Deleting the item would take something protected with it. The most
    // specific match gives the most useful explanation.
    let contains = |p: &&Protected| p.guard != Guard::Allowed && path_within(&p.path, path);
    if let Some(p) = list.iter().filter(contains).min_by_key(|p| p.path.components().count()) {
        return Some(p.why);
    }
    let exempt = list.iter().any(|p| {
        matches!(p.guard, Guard::ContentsAllowed | Guard::Allowed) && path_within(path, &p.path)
    });
    if exempt {
        return None;
    }
    list.iter().find(|p| p.guard == Guard::Tree && path_within(path, &p.path)).map(|p| p.why)
}

#[derive(Default)]
pub struct DeleteProgress {
    pub files: AtomicU64,
    pub freed: AtomicU64,
    current: Mutex<PathBuf>,
    cancelled: AtomicBool,
    checking: AtomicBool,
    measure: scan::Progress,
}

impl DeleteProgress {
    pub fn cancel(&self) {
        self.cancelled.store(true, Relaxed);
        self.measure.cancel();
    }
    /// While everything is being looked at again before deleting: the number
    /// of files looked at.
    pub fn checking(&self) -> Option<u64> {
        self.checking.load(Relaxed).then(|| self.measure.files.load(Relaxed))
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Relaxed)
    }
    pub fn current(&self) -> PathBuf {
        self.current.lock().map(|p| p.clone()).unwrap_or_default()
    }
    fn set_current(&self, path: &Path) {
        if let Ok(mut c) = self.current.lock() {
            c.clear();
            c.push(path);
        }
    }
}

#[derive(Clone, Debug)]
pub struct Failure {
    pub path: PathBuf,
    pub reason: String,
}

/// What happened to one requested item.
#[derive(Clone, Debug)]
pub struct Outcome {
    pub path: PathBuf,
    /// The item no longer exists where it was.
    pub gone: bool,
    /// The first few things that couldn't be deleted.
    pub failures: Vec<Failure>,
    pub failure_count: usize,
    /// Why this isn't in the log, if it isn't.
    pub not_logged: Option<String>,
}

const KEEP_FAILURES: usize = 50;

impl Outcome {
    fn new(path: &Path) -> Self {
        Outcome { path: path.to_path_buf(), gone: false, failures: Vec::new(), failure_count: 0, not_logged: None }
    }

    /// An item that was not touched at all.
    fn refused(path: &Path, why: String) -> Self {
        let mut outcome = Outcome::new(path);
        outcome.fail(path, why);
        outcome
    }

    fn fail(&mut self, path: &Path, reason: String) {
        self.failure_count += 1;
        if self.failures.len() < KEEP_FAILURES {
            self.failures.push(Failure { path: path.to_path_buf(), reason });
        }
    }
}

/// Deletes one item. Problems end up in the outcome; one locked file doesn't
/// stop the rest of its folder from going.
fn delete(path: &Path, mode: Mode, most: u64, progress: &DeleteProgress) -> Outcome {
    let mut outcome = Outcome::new(path);
    progress.set_current(path);
    // Checked again here, right before acting, whatever the UI did earlier.
    let resolved = match check(path) {
        Ok(p) => p,
        Err(why) => {
            outcome.fail(path, why);
            return outcome;
        }
    };
    match mode {
        Mode::RecycleBin => {
            if let Err(why) = platform::move_to_trash(&resolved) {
                outcome.fail(path, why);
            }
        }
        Mode::Permanent => match resolved.parent().map(platform::mount_of) {
            Some(Ok(mount)) => {
                let mut walk = Walk {
                    cluster: platform::cluster_size(&resolved),
                    mount,
                    stop_at: progress.freed.load(Relaxed).saturating_add(most),
                    stopped: false,
                };
                remove(&resolved, &mut walk, progress, &mut outcome);
            }
            _ => outcome.fail(path, "The drive it is on can't be checked, so it was left alone.".into()),
        },
    }
    outcome.gone = matches!(fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound);
    outcome
}

/// One permanent deletion under way.
struct Walk {
    cluster: u64,
    /// The mount it is on. Nothing on any other is touched.
    mount: u64,
    /// Freeing more than this means far more is there than was confirmed.
    stop_at: u64,
    stopped: bool,
}

/// Returns whether `path` is completely gone.
fn remove(path: &Path, walk: &mut Walk, progress: &DeleteProgress, outcome: &mut Outcome) -> bool {
    if progress.is_cancelled() || walk.stopped {
        return false;
    }
    // Looked up fresh on every level: a link must be removed, never entered.
    let md = match fs::symlink_metadata(path) {
        Ok(md) => md,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return true,
        Err(e) => {
            outcome.fail(path, reason(&e));
            return false;
        }
    };
    // Looked up fresh too: a drive connected after the checks stays whole.
    match platform::mount_of(path) {
        Ok(mount) if mount == walk.mount => {}
        Ok(_) => {
            outcome.fail(path, platform::MOUNTED.into());
            return false;
        }
        Err(e) => {
            outcome.fail(path, reason(&e));
            return false;
        }
    }
    let result = if md.is_symlink() {
        platform::remove_link(path, &md)
    } else if md.is_dir() {
        progress.set_current(path);
        let mut emptied = true;
        match fs::read_dir(path) {
            Ok(items) => {
                for item in items {
                    match item {
                        Ok(item) => emptied &= remove(&item.path(), walk, progress, outcome),
                        Err(e) => {
                            outcome.fail(path, reason(&e));
                            emptied = false;
                            break;
                        }
                    }
                }
            }
            Err(e) => {
                outcome.fail(path, reason(&e));
                return false;
            }
        }
        if !emptied {
            // What's still inside has already been reported.
            return false;
        }
        retry_writable(path, |p| fs::remove_dir(p))
    } else {
        let size = platform::allocated_size(|| path.to_path_buf(), &md, walk.cluster);
        if progress.freed.load(Relaxed).saturating_add(size) > walk.stop_at {
            walk.stopped = true;
            outcome.fail(path, "There is much more here than you confirmed, so deleting stopped.".into());
            return false;
        }
        let r = retry_writable(path, |p| fs::remove_file(p));
        if r.is_ok() {
            progress.files.fetch_add(1, Relaxed);
            progress.freed.fetch_add(size, Relaxed);
        }
        r
    };
    match result {
        Ok(()) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => true,
        Err(e) => {
            outcome.fail(path, reason(&e));
            false
        }
    }
}

/// Read-only files refuse deletion until that mark is taken off. If the file
/// turns out to be undeletable anyway, it gets its mark back.
fn retry_writable(path: &Path, action: impl Fn(&Path) -> io::Result<()>) -> io::Result<()> {
    let first = action(path);
    let denied = matches!(&first, Err(e) if e.kind() == io::ErrorKind::PermissionDenied);
    if !denied || !fs::symlink_metadata(path)?.permissions().readonly() {
        return first;
    }
    platform::set_read_only(path, false)?;
    let second = action(path);
    if second.is_err() {
        let _ = platform::set_read_only(path, true);
    }
    second
}

fn reason(e: &io::Error) -> String {
    match (e.raw_os_error(), e.kind()) {
        (Some(32 | 33), _) if cfg!(windows) => "In use by another program.".into(),
        (_, io::ErrorKind::PermissionDenied) => {
            "Access denied. It may be in use, or need administrator rights.".into()
        }
        (_, io::ErrorKind::NotFound) => "It no longer exists.".into(),
        (_, io::ErrorKind::DirectoryNotEmpty) => "Something was added to it while it was being deleted.".into(),
        _ => e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{create_dir_all, write};

    #[cfg(windows)]
    fn permanently(path: &Path) -> Outcome {
        delete(path, Mode::Permanent, u64::MAX, &DeleteProgress::default())
    }

    /// An approval as the dialog would make it, for items inside `scanned`.
    fn approve(scanned: &Path, items: &[(&Path, u64)], typed: &str) -> Approval {
        let listed = items.iter().map(|&(path, size)| Listed { path: path.to_path_buf(), size }).collect();
        Approval::given_by_user(scanned.to_path_buf(), listed, Mode::Permanent, typed.into())
    }

    const MB: u64 = 1 << 20;

    /// The real rules, scaled down to sizes a test can make.
    const SMALL: Limits =
        Limits { big_bytes: 4 * MB, big_files: 5, share_floor: 2 * MB, refuse_floor: 3 * MB, growth: MB };

    /// Runs with [`SMALL`] limits and returns why things were refused.
    fn run_small(approval: Approval, used: Option<u64>) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        let mut refused = Vec::new();
        run_within(approval, &SMALL, used, &Log::new(Some(dir.path())), &DeleteProgress::default(), |o| {
            refused.extend(o.failures.into_iter().map(|f| f.reason));
        });
        refused
    }

    #[test]
    fn a_big_list_needs_its_size_typed() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        // Six files are over the limit on files, together and not alone.
        let files: Vec<PathBuf> = (0..6).map(|i| r.join(format!("f{i}"))).collect();
        files.iter().for_each(|f| write(f, vec![1; 1000]).unwrap());
        let items: Vec<(&Path, u64)> = files.iter().map(|f| (f.as_path(), 4096)).collect();

        for typed in ["", "2", "delete"] {
            let refused = run_small(approve(r, &items, typed), Some(1000 * MB));
            assert_eq!(refused.len(), 6, "typed {typed:?}");
            assert!(refused[0].contains("typed"), "{}", refused[0]);
            assert!(files.iter().all(|f| f.exists()));
        }
        assert_eq!(run_small(approve(r, &items, " 1 "), Some(1000 * MB)), Vec::<String>::new());
        assert!(files.iter().all(|f| !f.exists()));
    }

    #[test]
    fn half_the_drive_is_refused_even_when_typed() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        create_dir_all(&folder).unwrap();
        write(folder.join("big"), vec![1; 5 * MB as usize]).unwrap();
        let used = Some(8 * MB);

        let refused = run_small(approve(dir.path(), &[(&folder, 5 * MB)], "1"), used);
        assert!(refused[0].contains("half"), "{refused:?}");
        assert!(folder.join("big").exists());

        // The one file on its own is something the user sees by name.
        let file = folder.join("big");
        assert!(run_small(approve(dir.path(), &[(&file, 5 * MB)], "1"), used).is_empty());
        assert!(!file.exists());
    }

    #[test]
    fn nothing_goes_if_the_drive_cannot_be_measured() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f");
        write(&file, b"x").unwrap();
        let refused = run_small(approve(dir.path(), &[(&file, 4096)], ""), None);
        assert!(refused[0].contains("how full"), "{refused:?}");
        assert!(file.exists());
    }

    #[test]
    fn what_grew_since_the_review_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        create_dir_all(&folder).unwrap();
        write(folder.join("new"), vec![1; 2 * MB as usize]).unwrap();
        let small = dir.path().join("small");
        write(&small, b"x").unwrap();

        // Reviewed when the folder was still nearly empty.
        let approval = approve(dir.path(), &[(&folder, 4096), (&small, 4096)], "");
        let refused = run_small(approval, Some(1000 * MB));
        assert_eq!(refused.len(), 1);
        assert!(refused[0].starts_with("It grew from 4.0 KB to 2.0 MB"), "{}", refused[0]);
        assert!(folder.join("new").exists() && !small.exists());
    }

    #[test]
    fn deleting_stops_if_there_is_more_than_was_confirmed() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        create_dir_all(&folder).unwrap();
        for i in 0..10 {
            write(folder.join(i.to_string()), vec![1; MB as usize]).unwrap();
        }
        let progress = DeleteProgress::default();
        let out = delete(&folder, Mode::Permanent, 3 * MB, &progress);
        assert_eq!((out.gone, out.failure_count), (false, 1), "{out:?}");
        assert_eq!(progress.files.load(Relaxed), 3);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 7);
    }

    #[test]
    fn only_things_still_inside_the_scan_can_go() {
        let dir = tempfile::tempdir().unwrap();
        let scanned = dir.path().join("scanned");
        create_dir_all(scanned.join("a")).unwrap();
        let outside = dir.path().join("outside");
        write(&outside, b"x").unwrap();
        write(scanned.join("a/f"), b"x").unwrap();

        for path in [&scanned, &dir.path().to_path_buf(), &outside, &scanned.join("a/../../outside")] {
            assert!(!run_small(approve(&scanned, &[(path, 4096)], ""), Some(1000 * MB)).is_empty(), "{path:?}");
        }
        assert!(outside.exists() && scanned.join("a/f").exists());
    }

    #[test]
    #[cfg(unix)]
    fn a_folder_swapped_for_a_link_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let (scanned, precious) = (dir.path().join("scanned"), dir.path().join("precious"));
        create_dir_all(&scanned).unwrap();
        create_dir_all(&precious).unwrap();
        write(precious.join("f"), b"x").unwrap();
        std::os::unix::fs::symlink(&precious, scanned.join("a")).unwrap();

        let refused = run_small(approve(&scanned, &[(&scanned.join("a/f"), 4096)], ""), Some(1000 * MB));
        assert!(refused[0].contains("changed since the scan"), "{refused:?}");
        assert!(precious.join("f").exists());
    }

    /// Root can read anything, so this needs to run as a normal user.
    #[test]
    #[cfg(unix)]
    fn what_cannot_be_measured_is_left_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        create_dir_all(folder.join("locked")).unwrap();
        write(folder.join("f"), b"x").unwrap();
        fs::set_permissions(folder.join("locked"), fs::Permissions::from_mode(0o000)).unwrap();

        let refused = run_small(approve(dir.path(), &[(&folder, 4096)], ""), Some(1000 * MB));
        fs::set_permissions(folder.join("locked"), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(refused[0].contains("can't be read"), "{refused:?}");
        assert!(folder.join("f").exists());
    }

    #[test]
    fn a_full_bin_needs_typing_and_an_unknown_one_stays() {
        let bin = |bytes, items| Some(BinInfo { bytes, items });
        let approval = |shown, typed: &str| BinApproval::bin_given_by_user("x".into(), shown, typed.into());
        let clear = |a: &BinApproval, info, used| clear_bin(a, &SMALL, info, used);
        let used = Some(1000 * MB);

        assert!(clear(&approval(MB, ""), bin(MB, 1), used).is_ok());
        assert!(clear(&approval(MB, ""), None, used).is_err());
        assert!(clear(&approval(MB, ""), bin(MB, 1), None).is_err());
        assert!(clear(&approval(6 * MB, ""), bin(6 * MB, 1), used).is_err());
        assert!(clear(&approval(6 * MB, "1"), bin(6 * MB, 1), used).is_ok());
        // Most of the drive is fine once typed, or the bin could never go.
        assert!(clear(&approval(900 * MB, "1"), bin(900 * MB, 1), used).is_ok());
        // Filled up further after the user looked.
        assert!(clear(&approval(MB, "1"), bin(3 * MB, 1), used).is_err());
    }

    #[test]
    fn main_folders_are_refused_but_not_what_is_in_them() {
        let home = platform::home_dir().unwrap();
        for name in ["Desktop", "Documents", "Downloads", "Music", "Pictures", "Videos"] {
            let folder = home.join(name);
            assert!(!allowed_by_rules(&folder), "{name}");
            assert!(allowed_by_rules(&folder.join("something")), "{name}");
        }
    }

    #[test]
    fn guard_levels() {
        let p = |s: &str| crate::tree::tests::root().join(s);
        let list = [
            Protected::new(p("win"), Guard::Tree, "tree"),
            Protected::new(p("win/temp"), Guard::ContentsAllowed, "temp"),
            Protected::new(p("win/dump"), Guard::Allowed, "dump"),
            Protected::new(p("users/me"), Guard::Item, "me"),
        ];
        let r = |s: &str| refusal(&p(s), &list);
        assert_eq!(r("win"), Some("tree"));
        assert_eq!(r("win/system32/x.dll"), Some("tree"));
        assert_eq!(r("win/temp"), Some("temp"));
        assert_eq!(r("win/temp/junk"), None);
        assert_eq!(r("win/dump"), None);
        assert_eq!(r("window"), None);
        assert!(r("").is_some());
        assert_eq!(r("users"), Some("me"));
        assert_eq!(r("users/me"), Some("me"));
        assert_eq!(r("users/me/movie.mkv"), None);
    }

    #[test]
    #[cfg(windows)]
    fn refuses_real_system_paths() {
        let home = platform::home_dir().unwrap();
        let mut paths = vec![home.clone(), home.join("AppData"), home.join(r"AppData\Local")];
        for p in [
            r"C:\",
            r"C:\Windows",
            r"c:\WINDOWS\System32",
            r"C:\Windows\Temp",
            r"C:\Windows\Temp\..\System32",
            r"C:\Program Files",
            r"C:\Program Files\Common Files",
            r"C:\PROGRA~1",
            r"C:\Users",
            r"C:\ProgramData",
            r"C:\pagefile.sys",
            r"\\?\C:\Windows\System32",
        ] {
            paths.push(p.into());
        }
        for p in paths {
            if p.exists() {
                assert!(check(&p).is_err(), "{} was not refused", p.display());
            }
        }
        assert!(check(&std::env::current_exe().unwrap()).is_err());
    }

    #[test]
    #[cfg(windows)]
    fn refuses_system_paths_reached_through_a_junction() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("innocent");
        assert!(junction(&link, Path::new(r"C:\Windows")));
        assert!(check(&link.join("System32")).is_err());
        // Removing the junction itself is fine, and harmless.
        assert!(check(&link).is_ok());
        assert!(permanently(&link).gone);
        assert!(Path::new(r"C:\Windows\System32").exists());
    }

    #[cfg(windows)]
    fn junction(link: &Path, target: &Path) -> bool {
        let out = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(target).output();
        out.unwrap().status.success()
    }

    #[test]
    fn deletes_a_folder_permanently() {
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim");
        create_dir_all(victim.join("a/b")).unwrap();
        write(victim.join("a/b/f"), vec![0; 5000]).unwrap();
        let read_only = victim.join("a/locked.txt");
        write(&read_only, b"x").unwrap();
        let mut perms = fs::metadata(&read_only).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&read_only, perms).unwrap();
        write(dir.path().join("keep"), b"k").unwrap();

        let progress = DeleteProgress::default();
        let out = delete(&victim, Mode::Permanent, u64::MAX, &progress);
        assert!(out.gone && out.failures.is_empty(), "{out:?}");
        assert_eq!(progress.files.load(Relaxed), 2);
        assert!(progress.freed.load(Relaxed) >= 5001);
        assert!(dir.path().join("keep").exists());
    }

    #[test]
    #[cfg(windows)]
    fn never_deletes_through_a_junction() {
        let dir = tempfile::tempdir().unwrap();
        let (precious, victim) = (dir.path().join("precious"), dir.path().join("victim"));
        create_dir_all(&precious).unwrap();
        create_dir_all(&victim).unwrap();
        write(precious.join("photo"), b"!").unwrap();
        assert!(junction(&victim.join("link"), &precious));
        assert!(permanently(&victim).gone);
        assert!(precious.join("photo").exists());
    }

    #[test]
    #[cfg(windows)]
    fn a_file_in_use_is_reported_and_the_rest_still_goes() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim");
        create_dir_all(&victim).unwrap();
        for f in ["1", "busy", "2"] {
            write(victim.join(f), b"x").unwrap();
        }
        let busy = victim.join("busy");
        let handle = fs::OpenOptions::new().read(true).share_mode(0).open(&busy).unwrap();
        let out = permanently(&victim);
        assert!(!out.gone);
        assert_eq!(out.failure_count, 1);
        assert_eq!(out.failures[0].path, platform::resolve(&victim).unwrap().join("busy"));
        assert_eq!(out.failures[0].reason, "In use by another program.");
        assert!(!victim.join("1").exists() && !victim.join("2").exists());
        drop(handle);
        assert!(permanently(&victim).gone);
    }

    #[test]
    fn runs_exactly_what_was_approved() {
        let dir = tempfile::tempdir().unwrap();
        let files: Vec<PathBuf> = ["a", "b", "c"].iter().map(|n| dir.path().join(n)).collect();
        files.iter().for_each(|f| write(f, b"x").unwrap());
        let log = Log::new(Some(&dir.path().join("data")));
        let mut seen = Vec::new();
        let approval = approve(dir.path(), &[(&files[0], 1), (&files[2], 1)], "");
        run(approval, &log, &DeleteProgress::default(), |o| {
            assert!(o.not_logged.is_none());
            seen.push((o.path, o.gone));
        });
        assert_eq!(seen, [(files[0].clone(), true), (files[2].clone(), true)]);
        assert!(files[1].exists());

        let stopped = DeleteProgress::default();
        stopped.cancel();
        run(approve(dir.path(), &[(&files[1], 1)], ""), &log, &stopped, |_| panic!("not stopped"));
        assert!(files[1].exists());
    }

    #[test]
    #[cfg(windows)]
    fn every_result_is_logged() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let log = Log::new(Some(&dir.path().join("data")));
        let folder = dir.path().join("folder");
        create_dir_all(&folder).unwrap();
        for f in [dir.path().join("whole"), folder.join("free"), folder.join("busy"), dir.path().join("stuck")] {
            write(f, vec![1; 10_000]).unwrap();
        }
        let hold = |p: &Path| fs::OpenOptions::new().read(true).share_mode(0).open(p).unwrap();
        let _handles = [hold(&folder.join("busy")), hold(&dir.path().join("stuck"))];
        let names = ["whole", "folder", "stuck"];
        let paths = names.map(|n| dir.path().join(n));
        let listed: Vec<(&Path, u64)> = paths.iter().map(|p| (p.as_path(), 20_000)).collect();
        run(approve(dir.path(), &listed, ""), &log, &DeleteProgress::default(), |_| {});

        let mut entries = log.read().unwrap();
        entries.reverse();
        let seen: Vec<_> = entries.iter().map(|e| (e.status, e.size >= 10_000, e.problems)).collect();
        assert_eq!(seen, [(Status::Deleted, true, 0), (Status::Partly, true, 1), (Status::Failed, false, 1)]);
        for (e, name) in entries.iter().zip(names) {
            assert_eq!(Path::new(&e.path), dir.path().join(name));
            assert_eq!(e.how, How::Permanent);
        }
        assert_eq!(entries[2].reason.as_deref(), Some("In use by another program."));
    }

    #[test]
    fn a_log_that_cannot_be_written_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f");
        write(&file, b"x").unwrap();
        let approval = approve(dir.path(), &[(&file, 1)], "");
        let mut said = None;
        run(approval, &Log::new(None), &DeleteProgress::default(), |o| said = o.not_logged);
        assert!(said.is_some());
    }

    /// Really uses the Recycle Bin, then takes its own item out of it again.
    #[test]
    #[cfg(windows)]
    fn recycled_items_can_be_restored() {
        let dir = tempfile::tempdir().unwrap();
        let name = format!("rusty-cleanup-test-{}", std::process::id());
        let victim = dir.path().join(&name);
        create_dir_all(&victim).unwrap();
        write(victim.join("f"), b"precious").unwrap();
        let out = delete(&victim, Mode::RecycleBin, u64::MAX, &DeleteProgress::default());
        assert!(out.gone && out.failures.is_empty(), "{out:?}");
        let ours: Vec<_> =
            trash::os_limited::list().unwrap().into_iter().filter(|i| i.name.to_string_lossy() == name).collect();
        assert_eq!(ours.len(), 1);
        trash::os_limited::restore_all(ours).unwrap();
        assert_eq!(fs::read(victim.join("f")).unwrap(), b"precious");
    }

    /// Cases that need real mounts. They only run on the made-up disks of
    /// `docker compose run --rm safety`, which sets those up.
    #[cfg(target_os = "linux")]
    mod disks {
        use super::*;
        use std::os::unix::fs::{MetadataExt, symlink};

        /// A folder of ours with a file in it.
        fn folder(path: &str) -> PathBuf {
            create_dir_all(path).unwrap();
            write(Path::new(path).join("f"), b"precious").unwrap();
            path.into()
        }

        fn intact(folder: impl AsRef<Path>) -> bool {
            fs::read(folder.as_ref().join("f")).is_ok_and(|b| b == b"precious")
        }

        /// What `run` said about deleting `item` from a scan of `scanned`.
        fn refusals(scanned: &Path, item: &Path, mode: Mode) -> Vec<String> {
            let listed = vec![Listed { path: item.to_path_buf(), size: 1 << 20 }];
            let approval = Approval::given_by_user(scanned.to_path_buf(), listed, mode, String::new());
            let dir = tempfile::tempdir().unwrap();
            let mut said = Vec::new();
            run(approval, &Log::new(Some(dir.path())), &DeleteProgress::default(), |o| {
                said.extend(o.failures.into_iter().map(|f| f.reason));
            });
            said
        }

        /// A disk inside a folder, and a folder of the same disk mounted a
        /// second time inside one.
        const HOLDERS: [(&str, &str); 2] = [("/fake/victim", "nas"), ("/fake2/pool/victim", "bound")];

        #[test]
        #[ignore = "needs the made-up disks"]
        fn disks_a_folder_with_a_disk_inside_is_refused() {
            let dev = |p: &str| fs::metadata(p).unwrap().dev();
            assert_eq!(dev("/fake2/pool/victim"), dev("/fake2/pool/victim/bound"), "not the same disk");
            for (victim, inside) in HOLDERS {
                let mounted = folder(&format!("{victim}/{inside}/kept"));
                let own = folder(&format!("{victim}/own"));
                let scanned = Path::new(victim).parent().unwrap();
                for mode in [Mode::Permanent, Mode::RecycleBin] {
                    for item in [Path::new(victim), &Path::new(victim).join(inside)] {
                        let said = refusals(scanned, item, mode);
                        assert!(said[0].contains("connected"), "{item:?} {mode:?}: {said:?}");
                        assert!(intact(&mounted) && intact(&own), "{item:?} {mode:?}");
                    }
                }
            }
        }

        /// Without the check before it, as if the disk was connected later.
        #[test]
        #[ignore = "needs the made-up disks"]
        fn disks_the_delete_walk_stops_at_a_disk() {
            for (victim, inside) in HOLDERS {
                let mounted = folder(&format!("{victim}/{inside}/walk"));
                let own = folder(&format!("{victim}/walk"));
                let victim = Path::new(victim);
                let mount = platform::mount_of(victim).unwrap();
                let mut walk = Walk { cluster: 4096, mount, stop_at: u64::MAX, stopped: false };
                let mut outcome = Outcome::new(victim);
                assert!(!remove(victim, &mut walk, &DeleteProgress::default(), &mut outcome));
                assert!(intact(&mounted), "{mounted:?} was destroyed");
                assert!(!own.exists(), "the rest should still go");
                assert_eq!(outcome.failure_count, 1, "{outcome:?}");
                assert!(outcome.failures[0].reason.contains("connected"), "{outcome:?}");
            }
        }

        #[test]
        #[ignore = "needs the made-up disks"]
        fn disks_nothing_on_another_disk_than_the_scanned_one_can_go() {
            let other = folder("/fake/victim/nas/other");
            for mode in [Mode::Permanent, Mode::RecycleBin] {
                let said = refusals(Path::new("/fake"), &other, mode);
                assert!(said[0].contains("same drive"), "{said:?}");
                assert!(intact(&other));
            }
            // Scanning that disk itself is fine.
            assert!(refusals(Path::new("/fake/victim/nas"), &other, Mode::Permanent).is_empty());
            assert!(!other.exists());
        }

        #[test]
        #[ignore = "needs the made-up disks"]
        fn disks_a_scan_does_not_go_into_other_disks() {
            for (victim, inside) in HOLDERS {
                folder(&format!("{victim}/{inside}/scanned"));
                let victim = Path::new(victim);
                let tree = scan::scan(victim, &Default::default()).unwrap();
                let mount = tree.node(tree.find(&victim.join(inside)).unwrap());
                assert!(mount.is_mount() && !mount.is_dir() && !mount.is_file());
                assert_eq!((mount.alloc, mount.files), (0, 0));
                assert!(tree.find(&victim.join(inside).join("scanned")).is_none());

                // A scan of the disk itself sees it all, also through a link.
                let link = tempfile::tempdir().unwrap().keep().join("link");
                symlink(victim.join(inside), &link).unwrap();
                for root in [victim.join(inside), link] {
                    let tree = scan::scan(&root, &Default::default()).unwrap();
                    assert!(tree.find(&root.join("scanned/f")).is_some(), "{root:?}");
                }
            }
        }

        /// The disk's top folder belongs to root. The `trash` crate copies to
        /// the home disk here and deletes the originals.
        #[test]
        #[ignore = "needs the made-up disks"]
        fn disks_without_a_usable_trash_nothing_is_copied_or_removed() {
            let victim = folder("/fake/data/mine/folder");
            let said = refusals(Path::new("/fake/data/mine"), &victim, Mode::RecycleBin);
            assert!(said[0].contains("no usable Trash"), "{said:?}");
            assert!(intact(&victim));
            let home = platform::home_dir().unwrap().join(".local/share/Trash/files/folder");
            assert!(!home.exists(), "it was copied to the home disk");
        }

        #[test]
        #[ignore = "needs the made-up disks"]
        fn disks_a_trash_that_leads_elsewhere_is_not_used() {
            let uid = fs::metadata("/fake/home").unwrap().uid();
            let trash = PathBuf::from(format!("/fake/linked/.Trash-{uid}"));
            let victim = folder("/fake/linked/folder");
            let elsewhere = folder("/fake/elsewhere");
            // The whole Trash, then only the folder the files go into.
            for link in [trash.clone(), trash.join("files")] {
                create_dir_all(link.parent().unwrap()).unwrap();
                symlink(&elsewhere, &link).unwrap();
                let said = refusals(Path::new("/fake/linked"), &victim, Mode::RecycleBin);
                assert!(said[0].contains("no usable Trash"), "{link:?}: {said:?}");
                assert!(intact(&victim) && intact(&elsewhere));
                assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 1);
                fs::remove_file(link).unwrap();
            }
        }

        /// Read back with the `trash` crate, which is what follows the same
        /// standard as the Files app.
        #[test]
        #[ignore = "needs the made-up disks"]
        fn disks_what_goes_to_the_trash_stays_on_its_disk_and_can_be_restored() {
            let uid = fs::metadata("/fake/home").unwrap().uid();
            let home_trash = platform::home_dir().unwrap().join(".local/share/Trash");
            let cases = [
                ("/fake/restore", home_trash),
                ("/fake/usb/restore", format!("/fake/usb/.Trash-{uid}").into()),
                ("/fake/shared/restore", format!("/fake/shared/.Trash/{uid}").into()),
            ];
            for (scanned, trash) in cases {
                let victim = folder(&format!("{scanned}/it is %here"));
                assert_eq!(refusals(Path::new(scanned), &victim, Mode::RecycleBin), Vec::<String>::new());
                assert!(!victim.exists() && intact(trash.join("files/it is %here")), "{trash:?}");

                let ours: Vec<_> = trash::os_limited::list()
                    .unwrap()
                    .into_iter()
                    .filter(|i| i.original_path() == victim)
                    .collect();
                assert_eq!(ours.len(), 1, "{trash:?}");
                trash::os_limited::restore_all(ours).unwrap();
                assert!(intact(&victim));
            }
        }

        /// Run as root by the safety script.
        #[test]
        #[ignore = "needs to run as root"]
        fn root_nothing_can_be_deleted() {
            assert!(platform::is_elevated(), "not running as root");
            let dir = tempfile::tempdir().unwrap();
            let victim = dir.path().join("folder");
            create_dir_all(&victim).unwrap();
            write(victim.join("f"), b"precious").unwrap();
            for mode in [Mode::Permanent, Mode::RecycleBin] {
                let said = refusals(dir.path(), &victim, mode);
                assert!(said[0].contains("root"), "{said:?}");
                assert!(intact(&victim));
            }
        }
    }
}
