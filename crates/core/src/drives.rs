use std::path::PathBuf;
use sysinfo::Disks;

#[derive(Clone, Debug)]
pub struct Drive {
    pub mount: PathBuf,
    pub label: String,
    pub file_system: String,
    pub total: u64,
    pub free: u64,
    pub removable: bool,
}

impl Drive {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }
}

pub fn list() -> Vec<Drive> {
    let Ok(disks) = Disks::new_with_refreshed_list() else { return Vec::new() };
    let mut drives: Vec<Drive> = disks
        .iter()
        .filter(|d| d.total_space() > 0)
        .map(|d| Drive {
            mount: d.mount_point().to_path_buf(),
            label: d.name().to_string_lossy().into_owned(),
            file_system: d.file_system().to_string_lossy().into_owned(),
            total: d.total_space(),
            free: d.available_space(),
            removable: d.is_removable(),
        })
        .collect();
    drives.sort_by(|a, b| a.mount.cmp(&b.mount));
    drives.dedup_by(|a, b| a.mount == b.mount);
    drives
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_a_drive() {
        let drives = super::list();
        assert!(drives.iter().any(|d| d.total > 0 && d.free <= d.total), "{drives:?}");
    }
}
