//! Enough for the core to compile and its tests to run on Linux. The rules
//! and desktop integration come with the Linux release.

use super::{BinInfo, Guard, MAIN_FOLDER, Protected};
use std::fs::Metadata;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub const OS: &str = "linux";

/// Deleting stays off until mounted disks and the Trash are handled. Without
/// that, it can reach other disks.
pub fn deleting_blocked() -> Option<&'static str> {
    if cfg!(any(test, feature = "test-deletes")) { None } else { Some("Deleting is not available on Linux yet.") }
}

/// Bytes in use on the file system holding `path`.
pub fn used_space(path: &Path) -> Option<u64> {
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: null-terminated string and room for the whole struct.
    if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: statvfs succeeded, so it filled the struct.
    let s = unsafe { stat.assume_init() };
    Some(s.f_blocks.saturating_sub(s.f_bfree).saturating_mul(s.f_frsize))
}

/// Folders like Documents, which may have been moved or translated.
fn main_folders(home: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> =
        ["Desktop", "Documents", "Downloads", "Music", "Pictures", "Videos"].iter().map(|n| home.join(n)).collect();
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    if let Ok(text) = std::fs::read_to_string(config.join("user-dirs.dirs")) {
        found.extend(user_dirs(&text, home));
    }
    found
}

/// The folders named in `user-dirs.dirs`, lines like
/// `XDG_DOCUMENTS_DIR="$HOME/Documents"`.
fn user_dirs(text: &str, home: &Path) -> Vec<PathBuf> {
    let folder = |line: &str| {
        let (key, value) = line.trim().split_once('=')?;
        if !key.starts_with("XDG_") || !key.ends_with("_DIR") {
            return None;
        }
        let value = value.trim().strip_prefix('"')?.strip_suffix('"')?.replace('\\', "");
        match value.strip_prefix("$HOME") {
            Some(rest) => Some(home.join(rest.trim_start_matches('/'))),
            None => value.starts_with('/').then(|| PathBuf::from(value)),
        }
    };
    text.lines().filter_map(folder).collect()
}

pub fn allocated_size(_path: impl FnOnce() -> PathBuf, md: &Metadata, _cluster: u64) -> u64 {
    md.blocks() * 512
}

pub fn is_cloud_placeholder(_md: &Metadata) -> bool {
    false
}

pub fn cluster_size(_path: &Path) -> u64 {
    4096
}

pub fn drive_root(_path: &Path) -> Option<PathBuf> {
    Some(PathBuf::from("/"))
}

pub fn simplified(path: &Path) -> PathBuf {
    path.to_path_buf()
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

pub(super) fn user_data_root() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|h| h.join(".local/share")))
}

pub fn rule_vars() -> Vec<(&'static str, PathBuf)> {
    home_dir().map(|h| ("home", h)).into_iter().collect()
}

pub fn protected_paths(_path: &Path) -> Vec<Protected> {
    const SYSTEM: &str = "The system needs this to run.";
    let mut list = vec![Protected::new("/", Guard::Item, "This is the whole system.")];
    for p in ["/bin", "/boot", "/dev", "/etc", "/lib", "/lib64", "/proc", "/run", "/sbin", "/sys", "/usr"] {
        list.push(Protected::new(p, Guard::Tree, SYSTEM));
    }
    for p in ["/home", "/var", "/opt", "/root"] {
        list.push(Protected::new(p, Guard::Item, SYSTEM));
    }
    if let Some(home) = home_dir() {
        list.extend(main_folders(&home).into_iter().map(|p| Protected::new(p, Guard::Item, MAIN_FOLDER)));
        list.push(Protected::new(home, Guard::Item, "This is your whole home folder."));
    }
    list
}

pub fn is_elevated() -> bool {
    false
}

pub fn relaunch_elevated() -> Result<(), String> {
    Err("Not available on this system yet.".into())
}

pub fn recycle_bin_info(_drive: &Path) -> Option<BinInfo> {
    None
}

pub(crate) fn empty_recycle_bin(_drive: &Path) -> Result<(), String> {
    Err("Not available on this system yet.".into())
}

pub fn local_offset_secs() -> i32 {
    0
}

pub(crate) fn set_read_only(_path: &Path, _on: bool) -> std::io::Result<()> {
    Ok(())
}

pub(crate) fn remove_link(path: &Path, _md: &Metadata) -> std::io::Result<()> {
    std::fs::remove_file(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moved_and_translated_folders_are_found() {
        let text = "# comment\nXDG_DOCUMENTS_DIR=\"$HOME/Dokumente\"\nXDG_PICTURES_DIR=\"/mnt/big/My Photos\"\n\
                    XDG_DESKTOP_DIR=\"$HOME/\"\nOTHER=\"$HOME/x\"\nXDG_MUSIC_DIR=relative\n";
        let found = user_dirs(text, Path::new("/home/me"));
        assert_eq!(found, ["/home/me/Dokumente", "/mnt/big/My Photos", "/home/me/"].map(PathBuf::from));
    }

    #[test]
    fn knows_how_full_a_disk_is() {
        assert!(used_space(Path::new("/")).is_some_and(|used| used > 0));
        assert_eq!(used_space(Path::new("/no/such/place")), None);
    }
}
