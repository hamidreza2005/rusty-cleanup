# Rusty Cleanup

See what fills your drives, and delete what you don't need. A native desktop app in Rust. Windows for now; the core already compiles for Linux.

**It never deletes anything on its own.** Scanning, suggestions, growth and the duplicate finder only read. To delete, you mark items, open the review list and confirm there.

## What it does

- **Folders**: a tree sorted by size next to a map of the drive. Click a block to find it in the tree, double-click to zoom in.
- **Largest files**: filter by size and type.
- **Suggestions**: recognises caches, installers, virtual machines, models and more, and sorts them into *Safe to clear*, *Your call* and *Leave alone*, with a note on each.
- **Growth**: every scan is saved, so you can see what grew since an earlier one.
- **Duplicates**: finds files with identical contents.
- **Deleting**: goes to the Recycle Bin unless you choose otherwise. System locations are refused. Items too big for the Recycle Bin are left alone, not destroyed.
- **History**: everything you deleted with the app: when, how big, whether it went to the Recycle Bin or for good, and what failed.

## Run it

```powershell
cargo run --release -p rusty-cleanup
```

The program ends up in `target\release\rusty-cleanup.exe` and needs nothing else.

Keys on the Folders page: arrows move and open folders, Space or Delete ticks an item for the delete list.

## Good to know

- Sizes are space used on disk, which is what you get back by deleting.
- Files with several names (mostly in `C:\Windows`) are counted once per name.
- Scan history and settings are in `%LOCALAPPDATA%\rusty-cleanup`. The last 20 scans of each place are kept.
- The history is `deletions.jsonl` in that same folder, one line per record. The app only ever adds to it. If it can't be written, for example because the disk is full, the deletion still goes ahead and the app tells you.

## Development

```powershell
cargo test --workspace
```

- `crates/core` has all the logic and no UI. Anything specific to one operating system is in `src/platform`.
- `crates/app` is the window, built with egui. Colours, fonts and buttons are in `src/theme.rs`.
- What Suggestions knows is in `crates/core/src/rules.toml`.
- `crates/core/tests/no_silent_deletes.rs` fails if new code gains a way to delete or change files. Read it before touching anything that deletes.
- `cargo check -p rusty-cleanup-core --target x86_64-unknown-linux-gnu` keeps the Linux door open.
