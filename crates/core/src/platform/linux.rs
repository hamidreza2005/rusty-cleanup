//! Linux: mounted drives, protected places and the Trash. The rules and
//! desktop integration come with the Linux release.

use super::{BinInfo, Guard, MAIN_FOLDER, MOUNTED, Protected};
use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, Metadata};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

pub const OS: &str = "linux";

pub const BIN_NAME: &str = "Trash";

/// Why nothing may be deleted at all, if so.
pub fn deleting_blocked() -> Option<&'static str> {
    if is_elevated() {
        Some("Deleting is off while the app runs as root.")
    } else if !home_dir().is_some_and(|home| home.is_absolute()) {
        Some("Your home folder can't be found, so nothing can be deleted.")
    } else {
        None
    }
}

/// Why nothing may be deleted for good, if so. Only the Trash is switched on so
/// far. Tests try both.
pub fn permanent_blocked() -> Option<&'static str> {
    if cfg!(any(test, feature = "test-deletes")) { None } else { Some("Deleting permanently isn't available on Linux yet.") }
}

/// Where drives and shared folders are connected, `/` among them.
pub fn mount_points() -> io::Result<Vec<PathBuf>> {
    let table = fs::read("/proc/self/mountinfo")?;
    parse_mounts(&table).ok_or_else(|| io::ErrorKind::InvalidData.into())
}

/// The fifth field of each line, with `\040` and the like decoded. `None` if
/// any line is not understood, because a missed mount could be deleted into.
fn parse_mounts(table: &[u8]) -> Option<Vec<PathBuf>> {
    let decode = |field: &[u8]| {
        let mut out = Vec::with_capacity(field.len());
        let mut rest = field;
        while let [first, after @ ..] = rest {
            let octal = |d: &u8| (b'0'..=b'7').contains(d);
            match after {
                [a, b, c, after @ ..] if *first == b'\\' && [a, b, c].into_iter().all(octal) => {
                    out.push((a - b'0') << 6 | (b - b'0') << 3 | (c - b'0'));
                    rest = after;
                }
                _ => {
                    out.push(*first);
                    rest = after;
                }
            }
        }
        PathBuf::from(OsString::from_vec(out))
    };
    let lines = table.split(|&b| b == b'\n').filter(|line| !line.is_empty());
    let found: Option<Vec<PathBuf>> = lines
        .map(|line| line.split(|&b| b == b' ').nth(4).filter(|f| f.starts_with(b"/")).map(decode))
        .collect();
    found.filter(|found| !found.is_empty())
}

/// Which mount `path` is on. Unlike the device number, this also tells a
/// folder mounted a second time apart. A link is not followed.
pub fn mount_of(path: &Path) -> io::Result<u64> {
    let path = CString::new(path.as_os_str().as_bytes())?;
    let mut stat = std::mem::MaybeUninit::<libc::statx>::zeroed();
    let flags = libc::AT_SYMLINK_NOFOLLOW | libc::AT_NO_AUTOMOUNT;
    // SAFETY: null-terminated string and room for the whole struct.
    if unsafe { libc::statx(libc::AT_FDCWD, path.as_ptr(), flags, libc::STATX_MNT_ID, stat.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: zeroed, then filled by statx.
    let stat = unsafe { stat.assume_init() };
    if stat.stx_mask & libc::STATX_MNT_ID == 0 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok(stat.stx_mnt_id)
}

/// The mount and device a folder is on. A rename only works within both.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Disk {
    mount: u64,
    device: u64,
}

impl Disk {
    fn of(path: &Path) -> io::Result<Disk> {
        Ok(Disk { mount: mount_of(path)?, device: fs::symlink_metadata(path)?.dev() })
    }
}

const NO_TRASH: &str = "This drive has no usable Trash, so it was left alone.";

/// Moves `path` to the Trash by renaming it, and in no other way. A rename
/// can't cross to another disk, so nothing is ever copied and no original is
/// ever removed: all of it moves, or all of it stays.
pub(crate) fn move_to_trash(path: &Path) -> Result<(), String> {
    let data = user_data_root().ok_or(NO_TRASH)?;
    // SAFETY: always succeeds.
    trash_into(path, &data.join("Trash"), unsafe { libc::getuid() })
}

/// [`move_to_trash`] with the home Trash given, so tests can use their own.
fn trash_into(path: &Path, home_trash: &Path, uid: u32) -> Result<(), String> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else { return Err(NO_TRASH.into()) };
    let here = Disk::of(parent).map_err(|e| trash_error(&e))?;
    if mount_of(path).map_err(|e| trash_error(&e))? != here.mount {
        return Err(MOUNTED.into());
    }

    // The home Trash for the disk it is on, otherwise one on the item's disk.
    let nearest = home_trash.ancestors().find_map(|p| fs::canonicalize(p).ok());
    let (folder, noted) = if nearest.is_some_and(|p| Disk::of(&p).is_ok_and(|disk| disk == here)) {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(home_trash).map_err(|_| NO_TRASH)?;
        (fs::canonicalize(home_trash).map_err(|_| NO_TRASH)?, path)
    } else {
        let top = mount_points()
            .map_err(|_| NO_TRASH)?
            .into_iter()
            .filter(|m| parent.starts_with(m))
            .max_by_key(|m| m.as_os_str().len())
            .ok_or(NO_TRASH)?;
        (volume_trash(&top, uid), path.strip_prefix(&top).map_err(|_| NO_TRASH)?)
    };
    let (files, info) = (folder.join("files"), folder.join("info"));
    for dir in [&folder, &files, &info] {
        if let Err(e) = fs::DirBuilder::new().mode(0o700).create(dir)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(NO_TRASH.into());
        }
        // Not a link to somewhere else, not another disk, and nobody else's.
        let ours = fs::symlink_metadata(dir).is_ok_and(|md| md.is_dir() && md.uid() == uid);
        if !ours || !Disk::of(dir).is_ok_and(|disk| disk == here) {
            return Err(NO_TRASH.into());
        }
    }

    let note = format!("[Trash Info]\nPath={}\nDeletionDate={}\n", encode(noted.as_os_str()), local_now());
    for n in 1..1000 {
        let mut kept = name.to_os_string();
        if n > 1 {
            kept.push(format!(".{n}"));
        }
        let mut receipt = kept.clone();
        receipt.push(".trashinfo");
        let receipt = info.join(receipt);
        // Creating the note claims the name.
        let mut file = match std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&receipt) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(trash_error(&e)),
        };
        let target = files.join(&kept);
        let forget = || {
            let _ = fs::remove_file(&receipt);
        };
        // Something without a note may sit there. A rename would replace it.
        let moved = match fs::symlink_metadata(&target) {
            Ok(_) => {
                forget();
                continue;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                file.write_all(note.as_bytes()).and_then(|()| fs::rename(path, &target))
            }
            Err(e) => Err(e),
        };
        return moved.map_err(|e| {
            forget();
            trash_error(&e)
        });
    }
    Err(NO_TRASH.into())
}

/// The Trash on a drive other than the home one: the user's part of a shared
/// `.Trash` if an administrator set one up properly, else their own.
fn volume_trash(top: &Path, uid: u32) -> PathBuf {
    let shared = top.join(".Trash");
    // The sticky bit keeps users from removing each other's things.
    let sticky = fs::symlink_metadata(&shared).is_ok_and(|md| md.is_dir() && md.mode() & 0o1000 != 0);
    if sticky { shared.join(uid.to_string()) } else { top.join(format!(".Trash-{uid}")) }
}

/// A path as the Trash notes spell it.
fn encode(path: &OsStr) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_.~/".contains(&b);
    path.as_bytes().iter().map(|&b| if plain(b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The local date and time as the Trash notes spell them.
fn local_now() -> String {
    // SAFETY: room for the whole struct, which zeroes are valid for.
    let t = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm = std::mem::MaybeUninit::<libc::tm>::zeroed();
        libc::localtime_r(&now, tm.as_mut_ptr());
        tm.assume_init()
    };
    let (year, month) = (t.tm_year + 1900, t.tm_mon + 1);
    format!("{year:04}-{month:02}-{:02}T{:02}:{:02}:{:02}", t.tm_mday, t.tm_hour, t.tm_min, t.tm_sec)
}

fn trash_error(e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(libc::EXDEV) => NO_TRASH.into(),
        Some(libc::EACCES | libc::EPERM | libc::EROFS) => "Access denied, so it was left alone.".into(),
        Some(libc::EBUSY) => "It is in use, or a drive is connected to it, so it was left alone.".into(),
        Some(libc::ENOSPC | libc::EDQUOT) => "The drive is too full to use the Trash, so it was left alone.".into(),
        Some(libc::ENAMETOOLONG) => "Its name is too long for the Trash, so it was left alone.".into(),
        Some(libc::ENOENT) => "It no longer exists.".into(),
        _ => e.to_string(),
    }
}

/// An XDG folder. An empty or relative setting is ignored.
fn xdg(variable: &str, default: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| home_dir().map(|home| home.join(default)))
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
    let config = xdg("XDG_CONFIG_HOME", ".config").unwrap_or_else(|| home.join(".config"));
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
    xdg("XDG_DATA_HOME", ".local/share")
}

pub fn rule_vars() -> Vec<(&'static str, PathBuf)> {
    home_dir().map(|h| ("home", h)).into_iter().collect()
}

pub fn protected_paths(_path: &Path) -> Vec<Protected> {
    const SYSTEM: &str = "The system needs this to run.";
    const PROGRAMS: &str = "Programs keep their settings and data here. Delete things inside it instead.";
    const TRASH: &str = "This is the Trash. Empty it from your Files app.";
    let mut list = vec![Protected::new("/", Guard::Item, "This is the whole system.")];
    for p in [
        "/bin", "/boot", "/dev", "/etc", "/lib", "/lib32", "/lib64", "/libx32", "/nix", "/proc", "/run", "/sbin",
        "/snap", "/sys", "/usr", "/var/cache", "/var/lib", "/var/log", "/swapfile", "/swap.img",
    ] {
        list.push(Protected::new(p, Guard::Tree, SYSTEM));
    }
    for p in ["/home", "/var", "/opt", "/root", "/srv", "/mnt", "/media"] {
        list.push(Protected::new(p, Guard::Item, SYSTEM));
    }
    let home = home_dir();
    let others = fs::read_dir("/home").into_iter().flatten().flatten().map(|item| item.path());
    for other in others.filter(|p| Some(p) != home.as_ref() && p.is_dir()) {
        list.push(Protected::new(other, Guard::Item, "This is another user's home folder."));
    }
    if let Some(home) = home {
        list.extend(main_folders(&home).into_iter().map(|p| Protected::new(p, Guard::Item, MAIN_FOLDER)));
        for name in [".config", ".local", ".local/share", ".cache", ".var", ".var/app", "snap", ".ssh", ".gnupg"] {
            list.push(Protected::new(home.join(name), Guard::Item, PROGRAMS));
        }
        let moved = ["XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"];
        for folder in moved.into_iter().filter_map(std::env::var_os).map(PathBuf::from).filter(|p| p.is_absolute()) {
            list.push(Protected::new(folder, Guard::Item, PROGRAMS));
        }
        list.extend(user_data_root().map(|data| Protected::new(data.join("Trash"), Guard::Tree, TRASH)));
        list.push(Protected::new(home.join("go/pkg/mod"), Guard::Tree, "Go manages this: go clean -modcache"));
        list.push(Protected::new(home, Guard::Item, "This is your whole home folder."));
    }
    let mut list = follow_links(list);
    // Added afterwards: drive paths are already real, and looking them up
    // again would hang on a network share that stopped answering.
    // SAFETY: always succeeds.
    let uid = unsafe { libc::getuid() };
    for mount in mount_points().unwrap_or_default() {
        list.push(Protected::new(mount.join(".Trash"), Guard::Tree, TRASH));
        list.push(Protected::new(mount.join(format!(".Trash-{uid}")), Guard::Tree, TRASH));
    }
    list
}

/// Adds where a protected place really is. Documents, say, is often a link to
/// another drive, and what gets checked is the real path.
fn follow_links(mut list: Vec<Protected>) -> Vec<Protected> {
    let real: Vec<Protected> = list
        .iter()
        .filter_map(|p| {
            let path = fs::canonicalize(&p.path).ok().filter(|real| *real != p.path)?;
            Some(Protected::new(path, p.guard, p.why))
        })
        .collect();
    list.extend(real);
    list
}

pub fn is_elevated() -> bool {
    // SAFETY: always succeeds.
    unsafe { libc::geteuid() == 0 }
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
    fn reads_the_mount_table() {
        let table = b"22 1 8:1 / / rw - ext4 /dev/sda1 rw\n\
                      40 22 0:5 / /mnt/My\\040Disk\\134x rw shared:7 - tmpfs none rw\n";
        assert_eq!(parse_mounts(table).unwrap(), ["/", "/mnt/My Disk\\x"].map(PathBuf::from));
        assert_eq!(parse_mounts(b""), None);
        assert_eq!(parse_mounts(b"22 1 8:1 / / rw\nnonsense\n"), None);
        assert!(mount_points().unwrap().contains(&PathBuf::from("/")));
    }

    fn uid() -> u32 {
        // SAFETY: always succeeds.
        unsafe { libc::getuid() }
    }

    #[test]
    fn trashing_keeps_everything_and_overwrites_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let r = fs::canonicalize(dir.path()).unwrap();
        let trash = r.join("data/Trash");
        let file = r.join("a b%.txt");
        for content in ["one", "two"] {
            fs::write(&file, content).unwrap();
            trash_into(&file, &trash, uid()).unwrap();
            assert!(!file.exists());
        }
        // Something left there without a note must survive too.
        fs::write(trash.join("files/a b%.txt.3"), "orphan").unwrap();
        fs::write(&file, "three").unwrap();
        trash_into(&file, &trash, uid()).unwrap();

        for (name, content) in [("", "one"), (".2", "two"), (".3", "orphan"), (".4", "three")] {
            assert_eq!(fs::read_to_string(trash.join(format!("files/a b%.txt{name}"))).unwrap(), content);
        }
        assert!(!trash.join("info/a b%.txt.3.trashinfo").exists());
        let note = fs::read_to_string(trash.join("info/a b%.txt.trashinfo")).unwrap();
        let path = format!("Path={}/a%20b%25.txt", r.display());
        assert_eq!(note.lines().take(2).collect::<Vec<_>>(), ["[Trash Info]", path.as_str()]);
        assert!(note.lines().nth(2).unwrap().starts_with("DeletionDate=2"));
    }

    /// Root may write anywhere, so this needs to run as a normal user.
    #[test]
    fn what_cannot_be_taken_out_of_its_folder_is_not_copied() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let r = fs::canonicalize(dir.path()).unwrap();
        let (locked, trash) = (r.join("locked"), r.join("Trash"));
        fs::create_dir_all(locked.join("folder")).unwrap();
        fs::write(locked.join("folder/f"), b"x").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();

        let refused = trash_into(&locked.join("folder"), &trash, uid());
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(refused.unwrap_err().starts_with("Access denied"));
        assert!(locked.join("folder/f").exists());
        for part in ["files", "info"] {
            assert_eq!(fs::read_dir(trash.join(part)).unwrap().count(), 0, "{part}");
        }
    }

    #[test]
    fn only_a_shared_trash_set_up_properly_is_used() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path();
        let own = top.join(".Trash-7");
        assert_eq!(volume_trash(top, 7), own);
        fs::create_dir(top.join(".Trash")).unwrap();
        assert_eq!(volume_trash(top, 7), own);
        fs::set_permissions(top.join(".Trash"), fs::Permissions::from_mode(0o1777)).unwrap();
        assert_eq!(volume_trash(top, 7), top.join(".Trash/7"));
    }

    #[test]
    fn a_protected_folder_behind_a_link_stays_protected() {
        let dir = tempfile::tempdir().unwrap();
        let r = fs::canonicalize(dir.path()).unwrap();
        fs::create_dir(r.join("real")).unwrap();
        std::os::unix::fs::symlink(r.join("real"), r.join("Documents")).unwrap();
        let list = follow_links(vec![Protected::new(r.join("Documents"), Guard::Item, MAIN_FOLDER)]);
        let paths: Vec<_> = list.iter().map(|p| p.path.clone()).collect();
        assert_eq!(paths, [r.join("Documents"), r.join("real")]);
    }

    #[test]
    fn guards_system_and_program_folders() {
        use crate::delete::allowed_by_rules;
        let home = home_dir().unwrap();
        let data = user_data_root().unwrap();
        let in_home = [".config", ".local", ".local/share", ".cache", ".var", ".var/app", "snap", ".ssh", ".gnupg"];
        let mut refused: Vec<PathBuf> = in_home.iter().map(|n| home.join(n)).collect();
        refused.extend([data.join("Trash"), data.join("Trash/files/x"), home.join("go/pkg/mod/x")]);
        for p in [
            "/", "/usr", "/etc/fstab", "/lib32", "/libx32", "/nix/store", "/snap/x", "/var/lib/docker",
            "/var/cache/apt", "/var/log/syslog", "/swapfile", "/swap.img", "/srv", "/mnt", "/media", "/home",
        ] {
            refused.push(p.into());
        }
        for p in refused {
            assert!(!allowed_by_rules(&p), "{} was not refused", p.display());
        }
        for p in [".cache/pip", ".config/app/log", ".local/share/app", "projects/target", "film.mkv"] {
            assert!(allowed_by_rules(&home.join(p)), "{p} was refused");
        }
    }

    #[test]
    fn knows_how_full_a_disk_is() {
        assert!(used_space(Path::new("/")).is_some_and(|used| used > 0));
        assert_eq!(used_space(Path::new("/no/such/place")), None);
    }
}
