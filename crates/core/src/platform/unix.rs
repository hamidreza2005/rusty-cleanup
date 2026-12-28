//! Enough for the core to compile and its tests to run on Linux. The rules
//! and desktop integration come with the Linux release.

use super::{BinInfo, Guard, Protected};
use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub const OS: &str = "linux";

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
    list.extend(home_dir().map(|h| Protected::new(h, Guard::Item, "This is your whole home folder.")));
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
