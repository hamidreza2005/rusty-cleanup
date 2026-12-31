//! What a released Linux build allows. It has to be built without the
//! `test-deletes` feature, so only `docker compose run --rm safety` runs it.
#![cfg(target_os = "linux")]

use rusty_cleanup_core::delete::{self, Approval, Listed, Mode};
use rusty_cleanup_core::history::Log;
use std::fs;

#[test]
#[ignore = "needs the made-up disks"]
fn normal_build_moves_to_trash_but_never_deletes_for_good() {
    let dir = tempfile::tempdir_in("/fake").unwrap();
    let file = dir.path().join("f");
    fs::write(&file, b"precious").unwrap();
    let delete = |mode| {
        let listed = vec![Listed { path: file.clone(), size: 4096 }];
        let approval = Approval::given_by_user(dir.path().to_path_buf(), listed, mode, String::new());
        let mut said = Vec::new();
        delete::run(approval, &Log::new(Some(dir.path())), &Default::default(), |o| {
            said.extend(o.failures.into_iter().map(|f| f.reason));
        });
        said
    };

    let refused = delete(Mode::Permanent);
    assert!(refused[0].contains("isn't available"), "{refused:?}");
    assert_eq!(fs::read(&file).unwrap(), b"precious");

    assert_eq!(delete(Mode::RecycleBin), Vec::<String>::new());
    assert!(!file.exists());
    let trash = std::env::var("HOME").unwrap() + "/.local/share/Trash/files/f";
    assert_eq!(fs::read(trash).unwrap(), b"precious");
}
