# Rusty Cleanup

See what fills your drives, and delete what you don't need. A native desktop app in Rust. Windows for now. It also runs on Linux, but deleting is switched off there until it is safe.

**It never deletes anything on its own.** Scanning, suggestions, growth and the duplicate finder only read. To delete, you mark items, open the review list and confirm there.

## What it does

- **Folders**: a tree sorted by size next to a map of the drive. Click a block to find it in the tree, double-click to zoom in.
- **Largest files**: filter by size and type.
- **Suggestions**: recognises caches, installers, virtual machines, models and more, and sorts them into *Safe to clear*, *Your call* and *Leave alone*, with a note on each.
- **Growth**: every scan is saved, so you can see what grew since an earlier one.
- **Duplicates**: finds files with identical contents.
- **Deleting**: goes to the Recycle Bin unless you choose otherwise. System locations are refused. Items too big for the Recycle Bin are left alone, not destroyed.
- **History**: everything you deleted with the app: when, how big, whether it went to the Recycle Bin or for good, and what failed.

## Protection against large accidents

- Whole drives, system folders, your profile and your main folders (Documents, Pictures, Downloads and so on) are refused. Things inside your main folders can still be deleted.
- A big deletion (50 GB, a tenth of what is on the drive and at least 5 GB, or 100,000 files) needs its size typed.
- More than half of what is on the drive in one go (and at least 20 GB) is refused, unless it is a single file.
- Everything is measured again just before deleting. What grew by more than 1 GB, or can't be read, is left alone.

## Get it

Downloads are on the [releases page](https://github.com/hamidreza2005/rusty-cleanup/releases): an `.exe` for Windows, an AppImage and a `.deb` for Linux (view only for now).

## Build it

```powershell
cargo run --release -p rusty-cleanup
```

The program ends up in `target\release\rusty-cleanup.exe` and needs nothing else.

On Linux, build the AppImage and the `.deb` (only Docker is needed). They end up in `dist/`:

```sh
docker compose run --rm packages
```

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

On Linux, without installing Rust:

```sh
docker compose run --rm dev    # tests
docker compose run --rm dev cargo clippy --locked --workspace --all-targets
# Check that the Windows code still compiles:
docker compose run --rm dev cargo clippy --locked --workspace --all-targets --target x86_64-pc-windows-gnu
```

The container can't write to the project or to anything else of yours, so tests that delete can't harm it.

- `crates/core` has all the logic and no UI. Anything specific to one operating system is in `src/platform`.
- `crates/app` is the window, built with egui. Colours, fonts and buttons are in `src/theme.rs`.
- What Suggestions knows is in `crates/core/src/rules.toml`.
- `crates/core/tests/no_silent_deletes.rs` fails if new code gains a way to delete or change files. Read it before touching anything that deletes.
- The size limits are in `crates/core/src/limits.rs`.
- Linux support is planned in `docs/superpowers/specs/2026-12-29-linux-support-design.md`.

## Release a new version

1. Raise `version` in `Cargo.toml`, run `cargo check` so `Cargo.lock` follows, and check `packaging/release-notes.md`.
2. Commit and push, then push a tag with the same number:

   ```sh
   git tag -a v0.2.1 -m "Rusty Cleanup 0.2.1"
   git push origin v0.2.1
   ```

3. GitHub tests on both systems, builds the three files and makes a **draft** release. Try the files, then publish the draft.

To try the builds without a release, use *Run workflow* on the Release page under Actions.
