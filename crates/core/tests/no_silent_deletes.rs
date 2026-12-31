//! The app must never touch a user's files on its own. These tests check the
//! source code for new ways to do so, and check that looking changes nothing.

use rusty_cleanup_core::{dupes, rules, scan, snapshot, tree::Tree};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

fn sources() -> Vec<(String, String)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut found = Vec::new();
    let mut folders = vec![crates.join("core/src"), crates.join("app/src")];
    while let Some(folder) = folders.pop() {
        for item in fs::read_dir(folder).unwrap().map(|i| i.unwrap().path()) {
            if item.is_dir() {
                folders.push(item);
            } else if item.extension().is_some_and(|e| e == "rs") {
                let text = fs::read_to_string(&item).unwrap();
                let code: String = text
                    .split("#[cfg(test)]\nmod tests")
                    .next()
                    .unwrap()
                    .lines()
                    .filter(|l| !l.trim_start().starts_with("//"))
                    .map(|l| format!("{l}\n"))
                    .collect();
                let name = item.strip_prefix(crates).unwrap().to_string_lossy().replace('\\', "/");
                found.push((name, code));
            }
        }
    }
    assert!(found.len() > 10);
    found
}

/// Every call that can delete or change a file, and how often it may appear
/// where. Adding a line here should be a deliberate decision.
#[test]
fn only_approved_code_can_change_files() {
    const DELETE: &str = "core/src/delete.rs";
    const WINDOWS: &str = "core/src/platform/windows.rs";
    const LINUX: &str = "core/src/platform/linux.rs";
    const SNAPSHOT: &str = "core/src/snapshot.rs";
    const HISTORY: &str = "core/src/history.rs";
    const DIALOG: &str = "app/src/views/delete_dialog.rs";
    let allowed: &[(&str, &[(&str, usize)])] = &[
        // The snapshot one removes the app's own oldest saved scans.
        // The second one on Linux drops the note of a move to Trash that failed.
        ("remove_file", &[(DELETE, 1), (WINDOWS, 1), (LINUX, 2), (SNAPSHOT, 1)]),
        ("remove_dir", &[(DELETE, 1), (WINDOWS, 1)]),
        ("trash::delete", &[(WINDOWS, 1)]),
        // Moving to Trash: defined per system, called from one place.
        ("move_to_trash(", &[(DELETE, 1), (WINDOWS, 1), (LINUX, 1)]),
        ("trash::os_limited", &[]),
        ("SHEmptyRecycleBinW(", &[(WINDOWS, 1)]),
        ("DeleteFile", &[]),
        ("MoveFile", &[]),
        ("SHFileOperation", &[]),
        ("IFileOperation", &[]),
        ("fs::write", &[]),
        ("File::create", &[(SNAPSHOT, 1)]),
        // On Linux, this is the move to Trash.
        ("fs::rename", &[(LINUX, 1), (SNAPSHOT, 1)]),
        ("fs::copy", &[]),
        // The deletion log, which is only ever added to, and Trash notes, which
        // are only ever new.
        ("OpenOptions", &[(HISTORY, 2), (LINUX, 2)]),
        ("File::options", &[]),
        (".truncate(true", &[]),
        ("set_len", &[]),
        ("set_permissions", &[(WINDOWS, 1)]),
        ("Command::new", &[]),
        // Defined once, and called once: from the confirmation dialog.
        ("Approval::given_by_user(", &[(DIALOG, 1)]),
        ("BinApproval::bin_given_by_user(", &[(DIALOG, 1)]),
        ("delete::run(", &[("app/src/app.rs", 1)]),
        ("delete::empty_bin(", &[("app/src/app.rs", 1)]),
        ("empty_recycle_bin(", &[(DELETE, 1), (WINDOWS, 1), (LINUX, 1)]),
    ];
    let sources = sources();
    for (call, places) in allowed {
        let actual: BTreeMap<&str, usize> = sources
            .iter()
            .map(|(name, code)| (name.as_str(), code.matches(call).count()))
            .filter(|(_, n)| *n > 0)
            .collect();
        let expected: BTreeMap<&str, usize> = places.iter().copied().collect();
        assert_eq!(actual, expected, "unexpected use of `{call}`");
    }
}

/// Marking is what puts something on the delete list, so only code that
/// handles a user's click may do it.
#[test]
fn only_clicks_mark_items() {
    for (name, code) in sources() {
        if code.contains("marks.add(") {
            assert_eq!(name, "app/src/app.rs", "marks are added in one place only");
            assert_eq!(code.matches("marks.add(").count(), 1);
        }
    }
}

/// Path, contents and modification time of everything in a folder.
fn fingerprint(root: &Path) -> Vec<(PathBuf, Vec<u8>, std::time::SystemTime)> {
    let mut all = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for item in fs::read_dir(folder).unwrap().map(|i| i.unwrap().path()) {
            let modified = fs::metadata(&item).unwrap().modified().unwrap();
            if item.is_dir() {
                all.push((item.clone(), Vec::new(), modified));
                folders.push(item);
            } else {
                all.push((item.clone(), fs::read(&item).unwrap(), modified));
            }
        }
    }
    all.sort();
    all
}

#[test]
fn looking_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    for folder in ["project/node_modules/lib", "project/target", "cache"] {
        fs::create_dir_all(r.join(folder)).unwrap();
    }
    fs::write(r.join("project/package.json"), "{}").unwrap();
    fs::write(r.join("project/Cargo.toml"), "").unwrap();
    for copy in ["project/node_modules/lib/a.js", "project/target/a.exe", "cache/a", "cache/b"] {
        fs::write(r.join(copy), vec![5; 200_000]).unwrap();
    }
    let before = fingerprint(r);

    let tree = scan::scan(r, &Default::default()).unwrap();
    rules::evaluate(&tree, &rules::built_in(), scan::now());
    let groups = dupes::find(dupes::candidates(&tree, 1), &Default::default()).unwrap();
    assert_eq!(groups[0].files.len(), 4);
    let elsewhere = tempfile::tempdir().unwrap();
    let saved = snapshot::Snapshot::take(&tree, None, false).save(elsewhere.path()).unwrap();
    snapshot::growth(&snapshot::Snapshot::load(&saved).unwrap(), &tree, 1);
    tree.largest_files(10, |_, _| true);
    rusty_cleanup_core::treemap::layout(&tree, Tree::ROOT, rusty_cleanup_core::treemap::Rect::new(0.0, 0.0, 500.0, 500.0));

    assert_eq!(fingerprint(r), before);
}
