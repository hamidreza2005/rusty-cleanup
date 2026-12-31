//! Takes the pictures for the README. The drive in them is invented, so they
//! never show anyone's real files.

#[cfg(test)]
mod tests {
    use crate::app::*;
    use egui_kittest::Harness;
    use rusty_cleanup_core::history::{How, Status};

    const MB: u64 = 1 << 20;
    const GB: u64 = 1 << 30;
    const DAY: u32 = 86_400;
    const HOME: &str = r"C:\Users\alex";

    fn file(name: &str, size: u64, days: u32) -> Entry {
        let at = scan::now() - days * DAY;
        Entry { modified: at, created: at, ..Entry::file(name, size) }
    }

    fn dir(name: &str, children: Vec<Entry>) -> Entry {
        let modified = children.iter().map(|c| c.modified).max().unwrap_or(0);
        Entry { modified, ..Entry::dir(name, children) }
    }

    /// A folder of `n` files, a few big ones and many small ones.
    fn many(name: &str, n: u32, total: u64, days: u32, ext: &str) -> Entry {
        let weight = |i: u32| 1.0 / f64::from(i + 3);
        let all: f64 = (0..n).map(weight).sum();
        let one = |i| file(&format!("{:03}.{ext}", i + 1), (total as f64 * weight(i) / all) as u64, days + i % 40);
        dir(name, (0..n).map(one).collect())
    }

    /// The invented drive, now or as it was two weeks earlier.
    fn drive(now: bool) -> Tree {
        let since = |then: u64, later: u64| if now { later } else { then };
        let mut videos = vec![
            file("Iceland trip.mp4", 11 * GB + 300 * MB, 210),
            file("Wedding, full recording.mkv", 9 * GB + 100 * MB, 400),
            file("Drone footage.mov", 6 * GB + 700 * MB, 95),
            file("Birthday.mp4", 2 * GB + 400 * MB, 60),
            many("Clips", 60, 7 * GB, 30, "mp4"),
        ];
        if now {
            videos.push(file("Screen recording.mp4", 8 * GB + 200 * MB, 3));
        } else {
            videos.push(file("Old screen recording.mp4", 14 * GB, 160));
        }
        let mut models = vec![file("assistant-small.gguf", 16 * GB, 90)];
        if now {
            models.push(file("assistant-large.gguf", 21 * GB, 6));
        }
        let local = dir("Local", vec![
            dir("Docker", vec![dir("wsl", vec![dir("disk", vec![file("docker_data.vhdx", since(24, 38) * GB, 1)])])]),
            dir("NVIDIA", vec![many("DXCache", 90, 9 * GB, 2, "nvph")]),
            many("D3DSCache", 40, 3 * GB, 4, "dxcache"),
            dir("pip", vec![many("cache", 120, 4 * GB + 600 * MB, 12, "whl")]),
            dir("uv", vec![many("cache", 80, 2 * GB + 900 * MB, 8, "whl")]),
            many("npm-cache", 300, GB + 700 * MB, 15, "tgz"),
            dir("Google", vec![dir("Chrome", vec![dir("User Data", vec![dir("Default", vec![
                many("Cache", 200, GB + 900 * MB, 0, "bin"),
                many("History", 12, 160 * MB, 0, "db"),
            ])])])]),
            many("Temp", 150, 2 * GB + 200 * MB, 5, "tmp"),
            many("CrashDumps", 9, 900 * MB, 20, "dmp"),
            many("Programs", 700, 14 * GB, 25, "dll"),
        ]);
        let mut pictures = vec![many("Iceland", 900, 19 * GB, 200, "jpg"), many("Family", 700, 12 * GB, 40, "jpg")];
        if now {
            pictures.push(many("Winter", 210, 3 * GB, 4, "jpg"));
        }
        let old_game = if now { Vec::new() } else { vec![many("target", 500, 11 * GB, 60, "rlib")] };
        let projects = dir("projects", vec![
            dir("old-game", old_game),
            dir("weather-app", vec![
                many("node_modules", 900, 2 * GB + 300 * MB, 40, "js"),
                file("package.json", 4096, 40),
                many("src", 60, 40 * MB, 6, "ts"),
            ]),
            dir("synth", vec![
                many("target", 400, 7 * GB + 800 * MB, 9, "rlib"),
                file("Cargo.toml", 4096, 9),
                many("src", 40, 3 * MB, 9, "rs"),
            ]),
            dir("photo-sorter", vec![
                dir(".venv", vec![file("pyvenv.cfg", 4096, 70), many("Lib", 500, 5 * GB + 100 * MB, 70, "pyd")]),
                many("data", 300, 3 * GB, 70, "jpg"),
            ]),
        ]);
        let alex = dir("alex", vec![
            dir("AppData", vec![local, many("Roaming", 600, 11 * GB, 1, "db")]),
            dir("Videos", videos),
            dir("Documents", vec![
                dir("Virtual Machines", vec![
                    file("Windows 10 test.vmdk", 31 * GB, 130),
                    file("Ubuntu.vmdk", 18 * GB, 75),
                ]),
                many("Papers", 240, 3 * GB, 11, "pdf"),
                many("Backups", 14, 9 * GB, 50, "bak"),
            ]),
            dir(".ollama", vec![dir("models", models)]),
            projects,
            dir("Downloads", vec![
                file("ubuntu-desktop-amd64.iso", 6 * GB, 120),
                file("old-laptop.zip", 5 * GB + 300 * MB, 340),
                file("Iceland trip (1).mp4", 11 * GB + 300 * MB, 190),
                many("fonts", 80, 300 * MB, 150, "ttf"),
                file("invoice.pdf", 2 * MB, 2),
            ]),
            dir("Pictures", pictures),
            many("Music", 420, 8 * GB, 200, "flac"),
        ]);
        let windows = dir("Windows", vec![
            many("WinSxS", 900, 12 * GB, 18, "dll"),
            dir("System32", vec![many("DriverStore", 200, 5 * GB, 30, "sys"), many("drivers", 300, 8 * GB, 30, "sys")]),
            many("Installer", 60, 4 * GB, 60, "msi"),
            many("Fonts", 250, 700 * MB, 300, "ttf"),
        ]);
        let games = ["Space Trucker", "Hexagon Quest", "Kart Legends"];
        let games = games.iter().zip([46, 29, 17]).map(|(n, gb)| many(n, 160, gb * GB, 45, "pak")).collect();
        Tree::new(r"C:\".into(), dir("", vec![
            dir("Users", vec![alex]),
            dir("Program Files", vec![dir("Games", games), many("Common Files", 300, 6 * GB, 90, "dll")]),
            windows,
            many("ProgramData", 300, 9 * GB, 14, "dat"),
            file("hiberfil.sys", 13 * GB, 0),
            file("pagefile.sys", 8 * GB, 0),
        ]))
    }

    fn scanned() -> Scanned {
        let tree = drive(true);
        let used = tree.node(Tree::ROOT).alloc + 5 * GB;
        let mut old = Snapshot::take(&drive(false), None, false);
        old.header.taken_at -= 14 * DAY;
        let rows = snapshot::growth(&old, &tree, GROWTH_MIN);
        let mut s = Scanned {
            drive: Some(Drive { free: 953 * GB - used, ..disk(r"C:\", "System", 953, 0) }),
            took: Duration::from_millis(7_400),
            findings: Vec::new(),
            badges: HashMap::new(),
            unreadable: Vec::new(),
            earlier: vec![Saved { path: "earlier".into(), header: old.header.clone() }],
            growth: Some((old.header, rows)),
            growth_error: None,
            version: 0,
            tree,
        };
        s.refresh_findings();
        s
    }

    fn disk(mount: &str, label: &str, total: u64, free: u64) -> Drive {
        let (mount, label) = (mount.into(), label.into());
        Drive { mount, label, file_system: "NTFS".into(), total: total * GB, free: free * GB, removable: false }
    }

    fn deleted() -> Vec<Deletion> {
        let entry = |hours: u32, how, status, path: &str, size, reason: Option<&str>| Deletion {
            at: scan::now() - hours * 3600,
            how,
            status,
            path: path.replace('~', HOME),
            size,
            problems: usize::from(reason.is_some()),
            reason: reason.map(Into::into),
        };
        use {How::*, Status::*};
        vec![
            entry(2, RecycleBin, Deleted, r"~\Videos\Old screen recording.mp4", 14 * GB, None),
            entry(2, RecycleBin, Deleted, r"~\Downloads\setup-files.zip", 3 * GB, None),
            entry(51, EmptiedBin, Deleted, r"C:\", 22 * GB, None),
            entry(52, Permanent, Partly, r"~\AppData\Local\NVIDIA\DXCache", 6 * GB, Some("In use by another program.")),
            entry(52, Permanent, Deleted, r"~\projects\old-game\target", 11 * GB, None),
            entry(290, RecycleBin, Deleted, r"~\Documents\Virtual Machines\Debian.vmdk", 22 * GB, None),
        ]
    }

    /// `cargo test -p rusty-cleanup readme_pictures -- --ignored`
    #[test]
    #[cfg(windows)]
    #[ignore = "writes to docs/screenshots"]
    fn readme_pictures() {
        // The suggestions look below these folders.
        // SAFETY: this test is run by itself, before it starts any threads.
        unsafe {
            std::env::set_var("USERPROFILE", HOME);
            std::env::set_var("LOCALAPPDATA", format!(r"{HOME}\AppData\Local"));
            std::env::set_var("APPDATA", format!(r"{HOME}\AppData\Roaming"));
        }
        assert!(!Path::new(HOME).exists(), "the pictures must not be about a real person");
        for (theme, end) in [(egui::Theme::Dark, ""), (egui::Theme::Light, "-light")] {
            let data = tempfile::tempdir().unwrap();
            let data_dir = data.path().to_path_buf();
            let mut h = Harness::builder()
                .with_size([1240.0, 780.0])
                .with_pixels_per_point(1.5)
                .with_theme(theme)
                .wgpu()
                .build_eframe(move |cc| App::new(cc, Some(data_dir), None));
            while h.state().bin_job.is_some() {
                std::thread::sleep(Duration::from_millis(5));
                h.step();
            }
            let data = scanned();
            let find = |p: &str| data.tree.find(&Path::new(HOME).join(p)).unwrap();
            let copies = vec![find(r"Downloads\Iceland trip (1).mp4"), find(r"Videos\Iceland trip.mp4")];
            let size = data.tree.node(copies[0]).alloc;
            let marked = [r"Downloads\old-laptop.zip", r"Downloads\ubuntu-desktop-amd64.iso", r"projects\synth\target"];
            let marked = marked.map(find);
            let selected = find("Videos");

            let app = h.state_mut();
            app.drives = vec![data.drive.clone().unwrap(), disk(r"D:\", "Media", 1863, 742)];
            app.bin = Some(BinInfo { bytes: 17 * GB, items: 2 });
            app.elevated = false;
            app.history = deleted();
            app.folders.select(&data.tree, selected);
            app.dupes.groups = Some(vec![DupeGroup { files: copies, size, wasted: size }]);
            app.data = Some(Box::new(data));

            let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/screenshots");
            let picture = |h: &mut Harness<'_, App>, name: &str| {
                h.run_steps(8);
                h.render().unwrap().save(out.join(format!("{name}{end}.png"))).unwrap();
            };
            // The first picture follows the reader's theme.
            picture(&mut h, "folders");
            if theme == egui::Theme::Light {
                continue;
            }
            let pages = [
                (Tab::Suggestions, "suggestions"),
                (Tab::Growth, "growth"),
                (Tab::Dupes, "duplicates"),
            ];
            for (tab, name) in pages {
                h.state_mut().tab = tab;
                picture(&mut h, name);
            }
            // The dialog is only looked at. Its files don't exist anyway.
            let app = h.state_mut();
            app.tab = Tab::Folders;
            let tree = &app.data.as_ref().unwrap().tree;
            for node in marked {
                app.marks.add(tree, node);
            }
            let ctx = h.ctx.clone();
            h.state_mut().handle(Action::Review, &ctx);
            picture(&mut h, "review");
        }
    }
}
