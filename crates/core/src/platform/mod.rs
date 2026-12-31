//! The only place that knows which operating system this is. Both
//! implementations expose the same functions.

use std::path::{Path, PathBuf};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::windows::*;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use self::linux::*;

/// How strongly a location is guarded against deletion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guard {
    /// This exact item (and so anything containing it).
    Item,
    /// The item and everything inside it.
    Tree,
    /// Things inside may be deleted even within a guarded tree, but not the
    /// folder itself.
    ContentsAllowed,
    /// May be deleted even within a guarded tree.
    Allowed,
}

#[derive(Clone, Debug)]
pub struct Protected {
    pub path: PathBuf,
    pub guard: Guard,
    pub why: &'static str,
}

impl Protected {
    pub fn new(path: impl Into<PathBuf>, guard: Guard, why: &'static str) -> Self {
        Protected { path: path.into(), guard, why }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BinInfo {
    pub bytes: u64,
    pub items: u64,
}

/// Why the main folders can't be deleted.
const MAIN_FOLDER: &str = "This is one of your main folders. Delete things inside it instead.";

/// Why something with a drive or shared folder on it can't be deleted.
pub(crate) const MOUNTED: &str = "A drive or shared folder is connected here or inside it.";

/// Rounds a file size up to whole clusters.
#[cfg(any(windows, test))]
pub(crate) fn round_up(size: u64, cluster: u64) -> u64 {
    if cluster <= 1 { size } else { size.div_ceil(cluster) * cluster }
}

/// The app's own data folder, where snapshots go.
pub fn app_data_dir() -> Option<PathBuf> {
    user_data_root().map(|d| d.join("rusty-cleanup"))
}

/// The one true absolute path of an item: no `..`, short names or links on
/// the way to it. If the item is itself a link, names the link.
pub fn resolve(path: &Path) -> std::io::Result<PathBuf> {
    if !std::fs::symlink_metadata(path)?.is_symlink()
        && let Ok(full) = std::fs::canonicalize(path)
    {
        return Ok(simplified(&full));
    }
    resolve_parent(path)
}

/// [`resolve`] without needing to open the item itself, which fails for files
/// another program holds exclusively.
fn resolve_parent(path: &Path) -> std::io::Result<PathBuf> {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => Ok(simplified(&std::fs::canonicalize(parent)?).join(name)),
        _ => Ok(simplified(&std::fs::canonicalize(path)?)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clusters() {
        assert_eq!(round_up(0, 4096), 0);
        assert_eq!(round_up(1, 4096), 4096);
        assert_eq!(round_up(4096, 4096), 4096);
        assert_eq!(round_up(77, 0), 77);
    }

    #[test]
    fn resolves_dots() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let direct = resolve_parent(&dir.path().join("x")).unwrap();
        let roundabout = resolve_parent(&dir.path().join("sub").join("..").join("x")).unwrap();
        assert_eq!(direct, roundabout);
        assert!(!direct.to_string_lossy().starts_with(r"\\?\"));
    }
}
