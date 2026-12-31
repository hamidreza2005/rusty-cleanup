use crate::platform;
use crate::tree::{Entry, Tree, flags};
use rayon::prelude::*;
use std::fs::{self, DirEntry, Metadata};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// Shared between a running scan and whoever is watching it.
#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub bytes: AtomicU64,
    pub unreadable: AtomicU64,
    current: Mutex<PathBuf>,
    cancelled: AtomicBool,
}

impl Progress {
    pub fn cancel(&self) {
        self.cancelled.store(true, Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Relaxed)
    }
    /// A folder being read about now.
    pub fn current(&self) -> PathBuf {
        self.current.lock().map(|p| p.clone()).unwrap_or_default()
    }
}

#[derive(thiserror::Error, Debug)]
pub enum ScanError {
    #[error("The scan was stopped.")]
    Cancelled,
    #[error("Can't read {path}: {source}")]
    Unreadable { path: PathBuf, source: std::io::Error },
}

/// Walks everything under `root`. Links and other drives connected inside it
/// are listed but never entered, and folders that can't be opened are flagged
/// rather than skipped silently.
pub fn scan(root: &Path, progress: &Progress) -> Result<Tree, ScanError> {
    // One spelling per place: on Windows this also turns `C:/x` into `C:\x`,
    // which the calls for long paths insist on.
    let root = std::path::absolute(root).map_err(|source| ScanError::Unreadable { path: root.to_path_buf(), source })?;
    let entry = scan_entry(&root, progress)?;
    Ok(Tree::new(root, entry))
}

/// Like [`scan`], for refreshing one folder of an existing tree.
pub fn scan_entry(root: &Path, progress: &Progress) -> Result<Entry, ScanError> {
    // Fail loudly if the starting folder itself can't be read.
    fs::read_dir(root).map_err(|source| ScanError::Unreadable { path: root.to_path_buf(), source })?;
    let mount = fs::canonicalize(root).and_then(|real| platform::mount_of(&real)).ok();
    let walker = Walker { progress, cluster: platform::cluster_size(root), mount };
    let name = root.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
    let md = fs::metadata(root).ok();
    let entry = pool().install(|| walker.dir(root, &name, md.as_ref()));
    if progress.is_cancelled() { Err(ScanError::Cancelled) } else { Ok(entry) }
}

/// What is at a path right now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Measured {
    pub bytes: u64,
    pub files: u64,
    pub is_file: bool,
}

/// Like a scan, but only for the totals. Fails if any part can't be read,
/// because the totals would be too low. A link counts as nothing.
pub fn measure(path: &Path, progress: &Progress) -> Result<Measured, ScanError> {
    let unreadable = |source| ScanError::Unreadable { path: path.to_path_buf(), source };
    let md = fs::symlink_metadata(path).map_err(unreadable)?;
    if md.is_symlink() {
        return Ok(Measured::default());
    }
    if !md.is_dir() {
        let bytes = platform::allocated_size(|| path.to_path_buf(), &md, platform::cluster_size(path));
        return Ok(Measured { bytes, files: 1, is_file: true });
    }
    let before = progress.unreadable.load(Relaxed);
    let entry = scan_entry(path, progress)?;
    if progress.unreadable.load(Relaxed) != before {
        return Err(unreadable(std::io::ErrorKind::PermissionDenied.into()));
    }
    Ok(Measured { bytes: entry.alloc, files: entry.files.into(), is_file: false })
}

/// Folder nesting turns into call depth, so the threads get roomy stacks.
fn pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .stack_size(32 << 20)
            .thread_name(|i| format!("scan-{i}"))
            .build()
            .expect("can't start scan threads")
    })
}

struct Walker<'a> {
    progress: &'a Progress,
    cluster: u64,
    /// The mount the scan started on.
    mount: Option<u64>,
}

impl Walker<'_> {
    fn dir(&self, path: &Path, name: &str, md: Option<&Metadata>) -> Entry {
        if self.progress.is_cancelled() {
            return Entry::dir(name, Vec::new());
        }
        if let Ok(mut current) = self.progress.current.try_lock() {
            current.clear();
            current.push(path);
        }

        let mut unreadable = false;
        let mut children = Vec::new();
        let mut subdirs = Vec::new();
        match fs::read_dir(path) {
            Ok(listing) => {
                for item in listing {
                    let Ok(item) = item else {
                        unreadable = true;
                        break;
                    };
                    match self.item(&item) {
                        Found::Dir(name, md) => subdirs.push((item.path(), name, md)),
                        Found::Leaf(entry) => children.push(entry),
                    }
                }
            }
            Err(_) => unreadable = true,
        }
        self.progress.files.fetch_add(children.len() as u64, Relaxed);
        self.progress.bytes.fetch_add(children.iter().map(|c| c.alloc).sum(), Relaxed);
        if unreadable {
            self.progress.unreadable.fetch_add(1, Relaxed);
        }

        children.par_extend(subdirs.into_par_iter().map(|(path, (name, lossy), md)| {
            let mut e = self.dir(&path, &name, md.as_ref());
            e.flags |= lossy;
            e
        }));
        let mut entry = Entry::dir(name, children);
        if unreadable {
            entry.flags |= flags::UNREADABLE;
        }
        if let Some(md) = md {
            entry.modified = entry.modified.max(unix_secs(md.modified()));
            entry.created = unix_secs(md.created());
        }
        entry
    }

    fn item(&self, item: &DirEntry) -> Found {
        let raw = item.file_name();
        let (name, lossy) = match raw.to_str() {
            Some(s) => (s.to_owned(), 0),
            None => (raw.to_string_lossy().into_owned(), flags::LOSSY),
        };
        // On Windows both of these come with the listing, without touching the file.
        let kind = item.file_type().ok();
        let md = item.metadata().ok();
        let is_dir = kind.is_some_and(|k| k.is_dir());
        let elsewhere = || self.mount.is_some_and(|here| platform::mount_of(&item.path()).is_ok_and(|m| m != here));
        let is_mount = is_dir && elsewhere();
        if is_dir && !is_mount {
            return Found::Dir((name, lossy), md);
        }
        let is_link = kind.is_some_and(|k| k.is_symlink());
        let mut e = Entry { name: name.into(), flags: lossy, ..Default::default() };
        if is_link {
            e.flags |= flags::LINK;
        } else if is_mount {
            e.flags |= flags::MOUNT;
        } else {
            e.files = 1;
        }
        if let Some(md) = &md {
            e.modified = unix_secs(md.modified());
            e.created = unix_secs(md.created());
            if !is_link && !is_mount {
                e.logical = md.len();
                e.alloc = platform::allocated_size(|| item.path(), md, self.cluster);
                if platform::is_cloud_placeholder(md) {
                    e.flags |= flags::CLOUD;
                }
            }
        }
        Found::Leaf(e)
    }
}

enum Found {
    Dir((String, u16), Option<Metadata>),
    Leaf(Entry),
}

fn unix_secs(t: std::io::Result<SystemTime>) -> u32 {
    t.ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs().try_into().unwrap_or(u32::MAX))
}

/// Now, in the same form as the times stored in a tree.
pub fn now() -> u32 {
    unix_secs(Ok(SystemTime::now()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{create_dir_all, write};

    #[test]
    fn scans_nested_folders() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        create_dir_all(r.join("a/b/c")).unwrap();
        create_dir_all(r.join("empty")).unwrap();
        write(r.join("a/b/c/big"), vec![1; 20_000]).unwrap();
        write(r.join("a/one"), b"1").unwrap();
        write(r.join("سلام.txt"), b"hello").unwrap();

        let p = Progress::default();
        let t = scan(r, &p).unwrap();
        let top = t.node(Tree::ROOT);
        assert_eq!((top.files, top.logical), (3, 20_006));
        assert!(top.alloc >= top.logical);
        assert_eq!(p.files.load(Relaxed), 3);
        assert!(t.find(&r.join("empty")).is_some());
        let big = t.find(&r.join("a/b/c/big")).unwrap();
        assert_eq!(t.node(big).logical, 20_000);
        assert_eq!(t.path(big), r.join("a").join("b").join("c").join("big"));
        assert!(t.node(big).modified.abs_diff(now()) < 60);
        assert!(t.find(&r.join("سلام.txt")).is_some());
    }

    #[test]
    fn missing_folder_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let r = scan(&dir.path().join("nope"), &Progress::default());
        assert!(matches!(r, Err(ScanError::Unreadable { .. })));
    }

    #[test]
    fn cancelling() {
        let dir = tempfile::tempdir().unwrap();
        let p = Progress::default();
        p.cancel();
        assert!(matches!(scan(dir.path(), &p), Err(ScanError::Cancelled)));
    }

    #[test]
    #[cfg(windows)]
    fn sparse_files_count_what_they_use() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sparse");
        let file = std::fs::File::create(&path).unwrap();
        let made = std::process::Command::new("fsutil").args(["sparse", "setflag"]).arg(&path).output().unwrap();
        assert!(made.status.success());
        file.set_len(200 << 20).unwrap();
        drop(file);
        let slashes = dir.path().to_string_lossy().replace('\\', "/");
        for root in [dir.path(), Path::new(&slashes)] {
            let t = scan(root, &Progress::default()).unwrap();
            let n = t.node(t.find(&path).unwrap());
            assert_eq!(n.logical, 200 << 20);
            assert!(n.alloc < 1 << 20, "{} counted for {}", n.alloc, root.display());
        }
    }

    #[test]
    #[cfg(windows)]
    fn junctions_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        create_dir_all(&real).unwrap();
        write(real.join("f"), vec![0; 9000]).unwrap();
        let link = dir.path().join("link");
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&real).output().unwrap();
        assert!(made.status.success());

        let t = scan(dir.path(), &Progress::default()).unwrap();
        assert_eq!(t.node(Tree::ROOT).files, 1);
        let l = t.node(t.find(&link).unwrap());
        assert!(l.is_link() && !l.is_dir());
        assert_eq!(l.alloc, 0);
    }

    #[test]
    #[cfg(windows)]
    fn folders_without_access_are_flagged() {
        let dir = tempfile::tempdir().unwrap();
        let secret = dir.path().join("secret");
        create_dir_all(&secret).unwrap();
        write(secret.join("f"), b"x").unwrap();
        let icacls = |args: &[&str]| {
            assert!(std::process::Command::new("icacls").arg(&secret).args(args).output().unwrap().status.success());
        };
        // *S-1-1-0 is "Everyone", whatever the display language.
        icacls(&["/deny", "*S-1-1-0:(RD)"]);
        let p = Progress::default();
        let t = scan(dir.path(), &p);
        icacls(&["/remove:d", "*S-1-1-0"]);
        let t = t.unwrap();
        assert!(t.node(t.find(&secret).unwrap()).is_unreadable());
        assert_eq!(p.unreadable.load(Relaxed), 1);
    }
}
