use super::{BinInfo, Guard, MAIN_FOLDER, Protected, round_up};
use std::env::var_os;
use std::fs::Metadata;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, PathBuf, Prefix};
use windows::Win32::Foundation::{GetLastError, NO_ERROR};
use windows::Win32::Storage::FileSystem::{
    GetCompressedFileSizeW, GetDiskFreeSpaceExW, GetDiskFreeSpaceW, INVALID_FILE_SIZE,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Videos,
    IsUserAnAdmin, KF_FLAG_DONT_VERIFY, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHEmptyRecycleBinW,
    SHGetKnownFolderPath, SHQUERYRBINFO, SHQueryRecycleBinW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PCWSTR, w};

pub const OS: &str = "windows";

const ATTR_SPARSE: u32 = 0x200;
const ATTR_COMPRESSED: u32 = 0x800;
const ATTR_OFFLINE: u32 = 0x1000;
const ATTR_RECALL_ON_OPEN: u32 = 0x4_0000;
const ATTR_RECALL_ON_DATA: u32 = 0x40_0000;
const ATTR_CLOUD: u32 = ATTR_OFFLINE | ATTR_RECALL_ON_OPEN | ATTR_RECALL_ON_DATA;

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// `\\?\` form, which has no 260-character limit.
fn wide_verbatim(path: &Path) -> Vec<u16> {
    match path.components().next() {
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)) => {
            r"\\?\".encode_utf16().chain(path.as_os_str().encode_wide()).chain([0]).collect()
        }
        _ => wide(path),
    }
}

/// Bytes really used on disk. Only asks the file system when the attributes
/// say the answer differs from the plain size. `path` is a closure because
/// building it for every file would be wasted work.
pub fn allocated_size(path: impl FnOnce() -> PathBuf, md: &Metadata, cluster: u64) -> u64 {
    if md.file_attributes() & (ATTR_SPARSE | ATTR_COMPRESSED | ATTR_CLOUD) != 0 {
        let path = wide_verbatim(&path());
        let mut high = 0u32;
        // SAFETY: `path` is a null-terminated string that outlives the call.
        let low = unsafe { GetCompressedFileSizeW(PCWSTR(path.as_ptr()), Some(&mut high)) };
        if low != INVALID_FILE_SIZE || unsafe { GetLastError() } == NO_ERROR {
            return (u64::from(high) << 32) | u64::from(low);
        }
        if md.file_attributes() & ATTR_CLOUD != 0 {
            return 0;
        }
    }
    round_up(md.file_size(), cluster)
}

pub fn is_cloud_placeholder(md: &Metadata) -> bool {
    md.file_attributes() & ATTR_CLOUD != 0
}

pub fn cluster_size(path: &Path) -> u64 {
    let Some(root) = drive_root(path) else { return 4096 };
    let root = wide(&root);
    let (mut sectors, mut bytes) = (0u32, 0u32);
    // SAFETY: null-terminated string and valid out-pointers.
    let ok = unsafe { GetDiskFreeSpaceW(PCWSTR(root.as_ptr()), Some(&mut sectors), Some(&mut bytes), None, None) };
    if ok.is_ok() && sectors > 0 { u64::from(sectors) * u64::from(bytes) } else { 4096 }
}

/// `C:\` for anything on C:.
pub fn drive_root(path: &Path) -> Option<PathBuf> {
    match path.components().next()? {
        Component::Prefix(p) => {
            let mut root = PathBuf::from(p.as_os_str());
            root.push(r"\");
            Some(root)
        }
        _ => None,
    }
}

/// Drops the `\\?\` that `canonicalize` adds.
pub fn simplified(path: &Path) -> PathBuf {
    let Some(s) = path.to_str() else { return path.to_path_buf() };
    if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\").filter(|r| r.as_bytes().get(1) == Some(&b':')) {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

pub fn home_dir() -> Option<PathBuf> {
    var_os("USERPROFILE").map(PathBuf::from)
}

pub(super) fn user_data_root() -> Option<PathBuf> {
    var_os("LOCALAPPDATA").map(PathBuf::from)
}

/// Placeholders usable in `rules.toml`.
pub fn rule_vars() -> Vec<(&'static str, PathBuf)> {
    let env = |k: &str| var_os(k).map(PathBuf::from);
    let mut vars = Vec::new();
    let mut add = |name, value: Option<PathBuf>| vars.extend(value.map(|v| (name, v)));
    let home = home_dir();
    add("locallow", home.as_ref().map(|h| h.join(r"AppData\LocalLow")));
    add("home", home);
    add("local", env("LOCALAPPDATA"));
    add("roaming", env("APPDATA"));
    add("windir", env("SystemRoot"));
    add("programdata", env("ProgramData"));
    add("drive", env("SystemDrive").and_then(|d| drive_root(&d)));
    vars
}

pub const BIN_NAME: &str = "Recycle Bin";

pub fn permanent_blocked() -> Option<&'static str> {
    None
}

pub fn deleting_blocked() -> Option<&'static str> {
    None
}

/// Bytes in use on the drive or share holding the folder `path`.
pub fn used_space(path: &Path) -> Option<u64> {
    // Network paths need the trailing backslash that joining nothing adds.
    let path = wide_verbatim(&path.join(""));
    let (mut total, mut free) = (0u64, 0u64);
    // SAFETY: null-terminated string and valid out-pointers.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(path.as_ptr()), None, Some(&mut total), Some(&mut free)) }.ok()?;
    Some(total.saturating_sub(free))
}

/// Folders like Documents, which may have been moved, to another drive or
/// into OneDrive.
fn main_folders() -> Vec<PathBuf> {
    let mut found = Vec::new();
    for id in [
        &FOLDERID_Desktop,
        &FOLDERID_Documents,
        &FOLDERID_Downloads,
        &FOLDERID_Music,
        &FOLDERID_Pictures,
        &FOLDERID_Videos,
    ] {
        // SAFETY: a valid folder id. The returned string is read once and then
        // freed, as the documentation asks.
        unsafe {
            if let Ok(path) = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None) {
                found.push(PathBuf::from(std::ffi::OsString::from_wide(path.as_wide())));
                CoTaskMemFree(Some(path.0 as *const _));
            }
        }
    }
    // The usual places too, in case Windows couldn't say.
    if let Some(home) = home_dir() {
        found.extend(["Desktop", "Documents", "Downloads", "Music", "Pictures", "Videos"].map(|n| home.join(n)));
    }
    found.extend(["OneDrive", "OneDriveConsumer", "OneDriveCommercial"].iter().filter_map(var_os).map(PathBuf::from));
    found
}

const APPS: &str = "Installed programs. Uninstall them from Settings > Apps instead.";
const SYSTEM: &str = "Windows needs this to run.";

/// Locations the app refuses to delete, for the drive `path` is on.
pub fn protected_paths(path: &Path) -> Vec<Protected> {
    let mut list = Vec::new();
    let mut add = |p: PathBuf, guard, why| list.push(Protected::new(p, guard, why));

    let mut windows_dirs: Vec<PathBuf> = var_os("SystemRoot").map(PathBuf::from).into_iter().collect();
    if let Some(root) = drive_root(path) {
        windows_dirs.push(root.join("Windows"));
        for name in ["Program Files", "Program Files (x86)", "Program Files (Arm)"] {
            add(root.join(name), Guard::Tree, APPS);
        }
        for name in [
            "System Volume Information",
            "Recovery",
            "Boot",
            "EFI",
            "$WinREAgent",
            "bootmgr",
            "BOOTNXT",
            "pagefile.sys",
            "hiberfil.sys",
            "swapfile.sys",
            "DumpStack.log.tmp",
        ] {
            add(root.join(name), Guard::Tree, SYSTEM);
        }
        add(root.join("$Recycle.Bin"), Guard::Tree, "This is the Recycle Bin. Use Empty Recycle Bin instead.");
        add(root.join("ProgramData"), Guard::Item, "Data shared by all installed programs.");
        add(root.join(r"ProgramData\Microsoft"), Guard::Tree, SYSTEM);
        add(root.join("Users"), Guard::Item, "This holds every user's files.");
        add(root, Guard::Item, "This is a whole drive.");
    }
    for name in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
        if let Some(p) = var_os(name) {
            add(p.into(), Guard::Tree, APPS);
        }
    }
    for w in windows_dirs {
        for junk in ["Temp", r"SoftwareDistribution\Download", "Minidump", "LiveKernelReports"] {
            add(w.join(junk), Guard::ContentsAllowed, SYSTEM);
        }
        add(w.join("MEMORY.DMP"), Guard::Allowed, SYSTEM);
        add(w, Guard::Tree, SYSTEM);
    }
    if let Some(home) = home_dir() {
        if let Some(users) = home.parent() {
            // Another user's profile root is as off-limits as this one.
            if let Ok(rest) = path.strip_prefix(users)
                && let Some(Component::Normal(user)) = rest.components().next()
            {
                add(users.join(user), Guard::Item, "This is a user's whole profile.");
            }
        }
        for sub in [r"AppData\Local", r"AppData\Roaming", r"AppData\LocalLow", "AppData"] {
            add(home.join(sub), Guard::Item, "Settings and data for all your programs.");
        }
        for hive in ["NTUSER.DAT", r"AppData\Local\Microsoft\Windows\UsrClass.dat"] {
            add(home.join(hive), Guard::Tree, "Your Windows user settings.");
        }
        add(home, Guard::Item, "This is a user's whole profile.");
    }
    for folder in main_folders() {
        add(folder, Guard::Item, MAIN_FOLDER);
    }
    list
}

/// A drive mounted in a folder looks like a link here, and links are never
/// entered. So there is nothing more to guard.
pub fn mount_points() -> std::io::Result<Vec<PathBuf>> {
    Ok(Vec::new())
}

pub fn mount_of(_path: &Path) -> std::io::Result<u64> {
    Ok(0)
}

pub(crate) fn move_to_trash(path: &Path) -> Result<(), String> {
    trash::delete(path).map_err(|e| trash_reason(&e))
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

pub fn is_elevated() -> bool {
    // SAFETY: takes no arguments and only reads the process token.
    unsafe { IsUserAnAdmin().as_bool() }
}

/// Starts this program again as administrator. The caller should exit on success.
pub fn relaunch_elevated() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = wide(&exe);
    // SAFETY: all strings are null-terminated and outlive the call.
    let result = unsafe {
        ShellExecuteW(None, w!("runas"), PCWSTR(exe.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL)
    };
    // Documented: values above 32 mean success.
    if result.0 as usize > 32 { Ok(()) } else { Err("Windows did not start it as administrator.".into()) }
}

pub fn recycle_bin_info(drive: &Path) -> Option<BinInfo> {
    let root = wide(&drive_root(drive)?);
    let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    // SAFETY: null-terminated string and a correctly sized struct.
    unsafe { SHQueryRecycleBinW(PCWSTR(root.as_ptr()), &mut info) }.ok()?;
    Some(BinInfo { bytes: info.i64Size.max(0) as u64, items: info.i64NumItems.max(0) as u64 })
}

/// Permanently deletes everything in the Recycle Bin of `drive`. Does not ask.
pub(crate) fn empty_recycle_bin(drive: &Path) -> Result<(), String> {
    if recycle_bin_info(drive).is_some_and(|i| i.items == 0) {
        return Ok(());
    }
    let root = wide(&drive_root(drive).ok_or("not a drive")?);
    // SAFETY: null-terminated string that outlives the call.
    unsafe {
        SHEmptyRecycleBinW(
            None,
            PCWSTR(root.as_ptr()),
            SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
        )
    }
    .map_err(|e| e.message())
}

/// Seconds to add to UTC for local time.
pub fn local_offset_secs() -> i32 {
    let mut tz = TIME_ZONE_INFORMATION::default();
    // SAFETY: valid out-pointer.
    let mode = unsafe { GetTimeZoneInformation(&mut tz) };
    let extra = match mode {
        1 => tz.StandardBias,
        2 => tz.DaylightBias,
        _ => 0,
    };
    -(tz.Bias + extra) * 60
}

pub(crate) fn set_read_only(path: &Path, on: bool) -> std::io::Result<()> {
    let mut perms = std::fs::symlink_metadata(path)?.permissions();
    perms.set_readonly(on);
    std::fs::set_permissions(path, perms)
}

/// Deletes a link itself, never what it points to.
pub(crate) fn remove_link(path: &Path, md: &Metadata) -> std::io::Result<()> {
    const ATTR_DIRECTORY: u32 = 0x10;
    if md.file_attributes() & ATTR_DIRECTORY != 0 {
        std::fs::remove_dir(path)
    } else {
        std::fs::remove_file(path)
    }
}
