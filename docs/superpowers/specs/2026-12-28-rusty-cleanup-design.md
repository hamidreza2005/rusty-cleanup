# Rusty Cleanup — drive space manager in Rust (phase 1: Windows)

## Context

In the "Large files on C drive" session we freed ~75 GB by hand with throwaway PowerShell scans. That work showed what a real tool needs:

- Lists of the biggest files and folders, and a way to delete them safely.
- Folder totals went wrong when protected folders couldn't be read, so unreadable folders must be reported, not silently skipped.
- Every item fell into one of three groups: **safe to clear** (pip cache, NVIDIA shader cache), **your call** (VMs, movies, ISOs, models), **leave alone** (`pagefile.sys`, WinSxS, DriverStore).
- "What used 47 GB since last time?" took a manual trace. Saved scans make it one click.
- Possible duplicates showed up (two identical Camtasia recordings).
- Some deletes fail partway because files are in use; the app must report what's left.

`C:\Users\hrhas\projects\rusty-cleanup` is empty and not a git repo. Rust 1.100.1 (MSVC) is installed. The only drive is C: (NTFS, 748 GB).

**Decisions made with you:** native desktop window in pure Rust (egui); deletes go to the Recycle Bin by default with a separate permanent option; phase 1 includes treemap, cleanup suggestions, "what grew since last scan", and duplicate finder on top of the core. Phase 1 is Windows only, but the code is laid out so Linux is an added module, not a rewrite.

**My calls (not yet discussed, change any of them):**
- Scan by walking folders in parallel (no admin needed, works on any filesystem, portable to Linux). Reading the NTFS master file table directly is much faster but needs admin and is NTFS-only; the scanner sits behind one interface so that can be added later.
- Sizes shown are **space on disk** (what deleting gives back), with logical size kept alongside.
- `git init` the folder and commit at the end of each milestone.

## Hard rule: nothing is deleted without the user's permission

The app never deletes, moves or changes a user's file on its own. Scanning, suggestions, growth and the duplicate finder only read, and never mark anything by themselves. Deleting needs an `Approval`, which is created in exactly one place: the click on the final button of the confirmation dialog, for the items listed there. Emptying the Recycle Bin has its own confirmation. `crates/core/tests/no_silent_deletes.rs` fails the build's tests if any other code gains a way to delete. The only files the app writes or cleans up itself are its own, in `%LOCALAPPDATA%\rusty-cleanup`.

## Architecture

Cargo workspace, two crates. All logic lives in `core` with no UI dependency, so it is unit-testable and must always compile for Linux.

```
rusty-cleanup/
  Cargo.toml                    workspace
  crates/core/                  rusty-cleanup-core (lib)
    src/tree.rs                 arena tree: Vec<Node>, NodeId(u32), names in one string arena
    src/scan.rs                 parallel walk (rayon), progress counters, cancel flag
    src/drives.rs               drive list (sysinfo)
    src/delete.rs               delete queue, protected-path guard, Recycle Bin / permanent
    src/treemap.rs              squarified layout, pure geometry
    src/rules.rs + rules.toml   cleanup suggestions (embedded TOML, `os` field per rule)
    src/snapshot.rs             save/load scans, diff two scans
    src/dupes.rs                duplicate finder
    src/platform/{mod,windows,unix}.rs   everything OS-specific
  crates/app/                   rusty-cleanup (bin, eframe/egui)
    src/main.rs, app.rs
    src/views/{drives,folders,treemap,largest,suggestions,growth,dupes,delete_dialog}.rs
  docs/superpowers/specs/2026-12-28-rusty-cleanup-design.md
```

**Crates** (add with `cargo add`, take current versions, adapt to their APIs): `eframe`, `egui_extras` (virtualized table), `rayon`, `sysinfo`, `trash`, `opener` (reveal in Explorer), `rfd` (folder picker), `directories` (app data dir), `serde`, `toml`, `postcard` + `lz4_flex` (snapshots, pure Rust), `blake3`, `same-file`, `thiserror`, `windows` (Windows only), `tempfile` (tests).

**Cross-platform seam** — `platform/mod.rs` exposes plain functions; `windows.rs` implements them now, `unix.rs` holds compiling stubs/simple versions:
- `allocated_size(path, &Metadata) -> u64` — Windows: `GetCompressedFileSizeW` only for files flagged compressed/sparse/cloud, else logical size (avoids an extra call per file). Unix: `blocks() * 512`.
- `is_cloud_placeholder(&Metadata)` — OneDrive online-only files; never read their contents.
- `protected_paths()`, `is_elevated()`, `relaunch_elevated()`.
- Drive list, Recycle Bin, reveal-in-file-manager and file identity already come from cross-platform crates.

**Scanner rules:** never follow junctions/symlinks (shown as zero-size links); folders that can't be read are flagged and counted; an "unaccounted" row shows drive-used minus scanned total so missing space is visible. Hard-linked files (mostly in `C:\Windows`) are counted once per link in phase 1; noted in the UI as a known overstatement.

**Threading:** scan, delete, hashing run on worker threads; the UI reads atomic progress counters and receives results over a channel, with `ctx.request_repaint()` from the worker.

## What you'll see

```
┌ Rusty Cleanup ──────────────────────────────────────────────────────┐
│ [C: NTFS ████████░ 623/748 GB]   [Scan] [Stop] [Scan folder…] [Admin]│
├ Folders │ Largest files │ Suggestions │ Growth │ Duplicates ─────────┤
│ ▼ Users        462 GB ██████ │ ┌────────┬─────┬──────┐              │
│   ▼ hrhas      455 GB ██████ │ │        │ App │ Vid  │              │
│     ▶ AppData  164 GB ██     │ │  Docs  │ Data├──────┤   treemap    │
│     ▶ Documents 139 GB ██    │ │        │     │ proj │              │
│ ▶ Windows       51 GB █      │ └────────┴─────┴──────┘              │
│ ⚠ 12 folders couldn't be read · 8.2 GB unaccounted                  │
├──────────────────────────────────────────────────────────────────────┤
│ Marked: 3 items · 22.5 GB                        [Review & delete]  │
└──────────────────────────────────────────────────────────────────────┘
```

## Phase 1 milestones

Each ends with a working app and a commit. Core code is written test-first.

**M0 — Scaffold.** `git init`, workspace, both crates, empty window opens. Save this design to `docs/superpowers/specs/`. Add a check that `core` compiles for Linux (`rustup target add x86_64-unknown-linux-gnu`, `cargo check -p rusty-cleanup-core --target x86_64-unknown-linux-gnu`).

**M1 — Scan and browse.**
- Drive cards with used/free bars; scan a whole drive or a chosen folder; live progress (files, bytes, current path); cancel.
- Folders tab: expandable tree sorted by size, columns for size, share-of-parent bar, file count, modified date. Virtualized rows so huge folders stay smooth.
- Largest files tab: top N files, filter by minimum size and extension.
- Right-click: open in Explorer, copy path.
- Unreadable-folder list and "unaccounted" row; "Restart as administrator" button when not elevated.

**M2 — Mark and delete.**
- Mark items from any tab (checkbox / `Del`); bottom bar shows count and total. A marked folder absorbs its marked children.
- Review dialog lists everything, total size, and the choice: **Recycle Bin** (default) or **Delete permanently** (second explicit confirmation).
- Refuses protected paths: drive root, `C:\Windows`, `Program Files`, `pagefile.sys`, `hiberfil.sys`, `swapfile.sys`, `System Volume Information`, the user profile root, the app's own folder.
- Per-item result afterwards: freed, or failed with the reason (in use, access denied). Tree sizes update without a rescan.
- Reminder that Recycle Bin deletes free space only once the bin is emptied, with an "Empty Recycle Bin" button showing its size.
- Verify during build what Windows does with items too large for the Recycle Bin; the app must never turn a recycle into a silent permanent delete.

**M3 — Treemap.** Squarified layout beside the tree; hover shows path and size; click selects (synced with the tree); double-click zooms in, breadcrumb zooms out; coloured by top-level folder. Rectangles under ~3 px are merged so drawing stays fast.

**M4 — Cleanup suggestions.** Rules in embedded `rules.toml`, matched against the scan, grouped into three lists sorted by size:
- *Safe to clear:* pip / uv / npm caches, cargo registry cache, Gradle cache, conda `pkgs`, NVIDIA shader caches and installer leftovers, `D3DSCache`, user and Windows temp, crash dumps, Windows Update download cache. One-click "mark contents".
- *Your call:* VM disks, ISOs, archives and videos over 1 GB, LM Studio / Ollama / Hugging Face models, Android system images, `node_modules`, Rust `target`, `.venv`, Phone Link cache, old items in Downloads. WSL and Docker disk images get a "compact, don't delete" note.
- *Leave alone:* `pagefile.sys`, `hiberfil.sys` (with the `powercfg /h off` note), WinSxS, Installer, DriverStore (with the Disk Cleanup / DISM note). These can't be marked.
- Matched items also get a coloured badge in the tree.

**M5 — What grew since last scan.** Each finished drive scan is saved to `%LOCALAPPDATA%\rusty-cleanup\snapshots` (folders only plus files over 50 MB, compressed; last 20 kept per drive). Growth tab: pick an earlier scan, see folders sorted by how much they grew, with new/gone flags, plus a list of large files created since that date.

**M6 — Duplicate finder.** Runs on demand over the scan: group by size → hash first and last 64 KB → full hash only for remaining candidates. Skips files under 1 MB (adjustable), cloud-only files, system folders, and hard links to the same file. Results are groups sorted by wasted space; helpers "mark all but newest / oldest"; nothing is ever pre-selected. Marks feed the same delete queue.

**M7 — Polish.** Remember window size and settings, app icon, keyboard shortcuts, release build (`cargo build --release`), README.

## Later phases (ideas, not in this plan)

- **Phase 2 — Linux:** fill in `platform/unix.rs` (stay on one filesystem, skip `/proc` and `/sys`), Linux rule set (apt/pacman cache, `~/.cache`, journal logs, old kernels, Docker), packaging.
- **Fast scan** by reading the NTFS master file table (admin), which also fixes hard-link double counting; near-instant rescans from the change journal.
- **WSL / Docker disk compaction** wizard (the `wsl --shutdown` + compact steps we did by hand).
- **Move instead of delete:** move a folder to another drive, optionally leaving a link behind.
- File-type breakdown, "big and untouched for a year" view, CSV/JSON export, scheduled scan with low-space notification, installed-programs sizes, user-editable rules file.

## Verification

- `cargo test --workspace` — tree totals, scanner on temp-folder fixtures (including a junction and an unreadable folder), treemap geometry (rectangles inside bounds, no overlap, areas proportional), rule matching, snapshot round-trip and diff, duplicate grouping, protected-path guard, permanent delete on a temp folder.
- `cargo check -p rusty-cleanup-core --target x86_64-unknown-linux-gnu` passes at every milestone.
- Run the app and scan `C:\Users\hrhas\projects`; compare the total with `Get-ChildItem -Recurse -Force | Measure-Object Length -Sum`.
- Full C: scan: record time and memory; sanity-check against the session's numbers (`AppData` ≈ 164 GB, `Documents` ≈ 139 GB, `Windows` ≈ 51 GB) and that the pip cache, `pagefile.sys` and the WSL disk land in the right suggestion lists.
- Delete test on a scratch folder only: Recycle Bin (confirm it appears in the bin and can be restored) and permanent; confirm a protected path is refused and a locked file is reported, not hidden.
- Two scans of a scratch folder with a file added between them show up in Growth; two copies of a file show up in Duplicates and a hard link does not.

## Added after phase 1: history and a new look (2026-12-29)

**History.** `core/src/history.rs` keeps `deletions.jsonl` in the app's folder, one JSON record per line, only ever added to. `delete::run` and `delete::empty_bin` write it themselves, so nothing can be deleted without passing the log: one line before an item is touched, one with the result. A first line without a second shows up as "Interrupted". A log that can't be written is reported but doesn't stop a deletion the user approved, because a full disk is a normal reason to use this app.

**Look.** Modern and minimal: a sidebar with drives, pages and the Recycle Bin; one titled page at a time; neutral colours with one accent; the system's own font. The bar with the delete list only appears once something is marked. The rules around deleting are unchanged.
