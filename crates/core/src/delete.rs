//! Deleting. Two things stand in front of it:
//!
//! 1. An [`Approval`], the only way to start. It is made in exactly one place,
//!    the button in the app's confirmation dialog. `tests/no_silent_deletes.rs`
//!    fails if that changes.
//! 2. The guard in [`check`], which refuses system locations even then.
//!
//! Everything that goes is written to the [`Log`]. A log that can't be written
//! doesn't stop the deletion: the disk may be full, which is why people use
//! this app. The outcome says so instead.

use crate::history::{Entry, How, Log, Status};
use crate::platform::{self, Guard, Protected};
use crate::tree::path_within;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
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
    items: Vec<Listed>,
    mode: Mode,
}

impl Approval {
    /// Call this only from the handler of the user's click on the final
    /// confirmation button, with the items that were on screen.
    pub fn given_by_user(items: Vec<Listed>, mode: Mode) -> Self {
        Approval { items, mode }
    }
}

/// Proof that the user chose to empty the Recycle Bin of this drive.
pub struct BinApproval {
    drive: PathBuf,
}

impl BinApproval {
    /// Same rule as [`Approval::given_by_user`].
    pub fn bin_given_by_user(drive: PathBuf) -> Self {
        BinApproval { drive }
    }
}

/// Deletes the approved items one after another, handing over each result.
pub fn run(approval: Approval, log: &Log, progress: &DeleteProgress, mut done: impl FnMut(Outcome)) {
    for item in &approval.items {
        if progress.is_cancelled() {
            break;
        }
        let how = How::from(approval.mode);
        let announced = log.add(&Entry::started(how, &item.path, item.size));
        let freed_before = progress.freed.load(Relaxed);
        let mut outcome = delete(&item.path, approval.mode, progress);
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

/// Permanently deletes what is in the approved drive's Recycle Bin.
pub fn empty_bin(approval: BinApproval, log: &Log) -> BinOutcome {
    let size = platform::recycle_bin_info(&approval.drive).unwrap_or_default().bytes;
    let entry = |status, size| Entry { status, ..Entry::started(How::EmptiedBin, &approval.drive, size) };
    let announced = log.add(&entry(Status::Started, size));
    let error = platform::empty_recycle_bin(&approval.drive).err();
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
}

impl DeleteProgress {
    pub fn cancel(&self) {
        self.cancelled.store(true, Relaxed);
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
    fn fail(&mut self, path: &Path, reason: String) {
        self.failure_count += 1;
        if self.failures.len() < KEEP_FAILURES {
            self.failures.push(Failure { path: path.to_path_buf(), reason });
        }
    }
}

/// Deletes one item. Problems end up in the outcome; one locked file doesn't
/// stop the rest of its folder from going.
fn delete(path: &Path, mode: Mode, progress: &DeleteProgress) -> Outcome {
    let mut outcome = Outcome {
        path: path.to_path_buf(),
        gone: false,
        failures: Vec::new(),
        failure_count: 0,
        not_logged: None,
    };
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
            if let Err(e) = trash::delete(&resolved) {
                outcome.fail(path, trash_reason(&e));
            }
        }
        Mode::Permanent => {
            let cluster = platform::cluster_size(&resolved);
            remove(&resolved, cluster, progress, &mut outcome);
        }
    }
    outcome.gone = matches!(fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound);
    outcome
}

/// Returns whether `path` is completely gone.
fn remove(path: &Path, cluster: u64, progress: &DeleteProgress, outcome: &mut Outcome) -> bool {
    if progress.is_cancelled() {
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
    let result = if md.is_symlink() {
        platform::remove_link(path, &md)
    } else if md.is_dir() {
        progress.set_current(path);
        let mut emptied = true;
        match fs::read_dir(path) {
            Ok(items) => {
                for item in items {
                    match item {
                        Ok(item) => emptied &= remove(&item.path(), cluster, progress, outcome),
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
        let size = platform::allocated_size(|| path.to_path_buf(), &md, cluster);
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

fn trash_reason(e: &trash::Error) -> String {
    let trash::Error::Os { description, .. } = e else { return e.to_string() };
    let has = |s: &str| description.contains(s);
    if has("too large for the Recycle Bin") {
        "Too large for the Recycle Bin, so it was left alone. You can delete it permanently instead.".into()
    } else if has("too deep for the Recycle Bin") || has("path is too long") {
        "Its path is too long for the Recycle Bin, so it was left alone. You can delete it permanently instead.".into()
    } else if has("Recycle Bin is not available") || has("Recycle Bin could not be found") {
        "This drive has no Recycle Bin, so it was left alone. You can delete it permanently instead.".into()
    } else if has("in use by another process") {
        "In use by another program.".into()
    } else if has("access denied") || has("requires elevation") {
        "Access denied. It may be in use, or need administrator rights.".into()
    } else {
        description.trim_start_matches("windows error: ").into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{create_dir_all, write};

    fn permanently(path: &Path) -> Outcome {
        delete(path, Mode::Permanent, &DeleteProgress::default())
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
        let out = delete(&victim, Mode::Permanent, &progress);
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
        let listed = |f: &PathBuf| Listed { path: f.clone(), size: 1 };
        let log = Log::new(Some(&dir.path().join("data")));
        let mut seen = Vec::new();
        let approval = Approval::given_by_user(vec![listed(&files[0]), listed(&files[2])], Mode::Permanent);
        run(approval, &log, &DeleteProgress::default(), |o| {
            assert!(o.not_logged.is_none());
            seen.push((o.path, o.gone));
        });
        assert_eq!(seen, [(files[0].clone(), true), (files[2].clone(), true)]);
        assert!(files[1].exists());

        let stopped = DeleteProgress::default();
        stopped.cancel();
        run(Approval::given_by_user(vec![listed(&files[1])], Mode::Permanent), &log, &stopped, |_| panic!("not stopped"));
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
        let listed = names.map(|n| Listed { path: dir.path().join(n), size: 20_000 }).to_vec();
        run(Approval::given_by_user(listed, Mode::Permanent), &log, &DeleteProgress::default(), |_| {});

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
        let approval = Approval::given_by_user(vec![Listed { path: file, size: 1 }], Mode::Permanent);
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
        let out = delete(&victim, Mode::RecycleBin, &DeleteProgress::default());
        assert!(out.gone && out.failures.is_empty(), "{out:?}");
        let ours: Vec<_> =
            trash::os_limited::list().unwrap().into_iter().filter(|i| i.name.to_string_lossy() == name).collect();
        assert_eq!(ours.len(), 1);
        trash::os_limited::restore_all(ours).unwrap();
        assert_eq!(fs::read(victim.join("f")).unwrap(), b"precious");
    }
}
