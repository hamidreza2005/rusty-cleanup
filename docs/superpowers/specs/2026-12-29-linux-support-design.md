# Rusty Cleanup — Linux support (phase 2)

Follows `2026-12-28-rusty-cleanup-design.md`. All rules there still hold, above all: **nothing is deleted without the user's permission.**

## Verdict

**Linux support is applicable, and it does not need a rewrite or a messy codebase.** The phase 1 layout works: almost all new code goes into `platform/` and `rules.toml`, plus a few small, clearly bounded changes in shared code.

**But today's Linux build is not safe to delete with.** It compiles and mostly works, which makes it easy to assume it's fine. Milestone L1 has to be done first.

**Top requirement: nobody wipes a disk, or removes a big part of one, by accident.** See "Safety against large accidents". It applies to Windows too, and it wins over convenience.

**Progress:** L0 and L1 are built and pass on Linux (`docker compose run --rm dev`, and `safety` for the cases with several disks). **Linux builds can move things to the Trash. Deleting permanently stays switched off** (`permanent_blocked` in `platform/linux.rs`), and the app can't show or empty the Trash yet (L3). The Windows code type-checks (`x86_64-pc-windows-gnu`), but **its tests have not been run on Windows**. L2 and later are not started. The check results below describe the code before this work.

### What was checked (2026-12-29, Rust 1.101 in a Debian trixie container)

| Check | Result |
|---|---|
| `core` tests | 43 of 43 pass |
| `app` build | Builds with no code changes |
| `app` tests | 9 pass, 1 ignored, 1 fails (it uses `C:\Windows`) |
| Compiler warnings | 1: `round_up` is unused on Linux |
| Window on a real desktop | **Not checked** |
| Clippy | **Not checked** (not in the image) |

### Three safety problems, all reproduced

Each was run in a throwaway container, with in-memory mounts playing the role of other disks.

| | Action | What happened | Cause |
|---|---|---|---|
| A | Delete permanently a folder that has another filesystem mounted inside | **The files on the other filesystem were destroyed.** The only error was "Device or resource busy" for the empty mount folder. | `delete.rs::remove` stops at symlinks only. On Windows, mount points look like links; on Linux they look like normal folders. |
| B | Move the same kind of folder to Trash | The mount moved into the Trash along with the folder. Emptying the Trash would then wipe it. | The guard knows nothing about mounts. |
| C | Move to Trash from a disk whose top folder the user can't write | The files were **copied to the home disk and the originals deleted.** | The `trash` crate falls back to the home Trash, and then to copy + `remove_dir_all`. |

Real setups that hit this: a NAS or `sshfs` share mounted somewhere under home, a bind mount, or a data disk at `/mnt/data` owned by root with user folders inside.

## Safety against large accidents (both systems)

The mount fixes are not enough by themselves. These gaps were in the code when this was written, **including the Windows version** (L1a closes them):

- `Documents`, `Pictures`, `Desktop` and the like are not protected. The whole folder can be marked and deleted through the usual dialog, with no extra warning.
- Deleting 1 GB and 500 GB ask for exactly the same confirmation.
- Nothing is measured again before deleting. A folder that grew after the scan goes entirely, while the dialog showed the old size.
- "Mark all" on **Old downloads** marks personal files in bulk, including those hidden behind "…and N smaller ones".

All checks below live in `core` (`delete.rs`), so a bug in the window can't skip them. **If a check can't be made** (mount table, drive size or folder can't be read), **nothing is deleted.**

### 1. Never allowed

- A drive or mount root, or anything that contains a mount point.
- System folders, and the folder that was scanned.
- A whole home folder.
- Your main folders themselves: `Documents`, `Pictures`, `Videos`, `Music`, `Desktop`, `Downloads`, and `OneDrive` on Windows. Things inside them can still be deleted. Find them through the system (known folders on Windows, `user-dirs.dirs` on Linux), because they may have been moved or translated.
- A path that now leads somewhere else than it did at scan time.
- Anything at all while the app runs as **root on Linux**. It can look, not delete.

### 2. Size limits, counted over the whole delete list

| Level | When | What happens |
|---|---|---|
| Normal | Below the limits | Same dialog as today |
| Big | 50 GB or more, or 10% or more of the drive's used space (and at least 5 GB), or 100,000 files or more | The dialog shows file count, the biggest things inside and the newest change date. The user must **type the size in GB** to enable the button. |
| Too big | More than half of the drive's used space (and at least 20 GB), unless it is one single file | **Refused.** Delete in smaller parts. |

- The limits are the same for Trash / Recycle Bin and permanent delete.
- Emptying the Trash or Recycle Bin at the "Big" level also needs typing.
- `Approval` records that the typing happened. `delete::run` works out the level again by itself and refuses a big list without it.

### 3. What you confirm is what goes

- Right before deleting, measure each item again. If it grew by more than 1 GB, skip it, say why, and ask for a new review.
- The size limits are checked against these fresh numbers, not the old ones from the scan.
- While deleting permanently, stop if the freed space goes more than 1 GB past the confirmed size.

### 4. Bulk marking

- "Old downloads" loses its "Mark all" button. It holds personal files, so each needs its own decision.
- The review list shows the total number of files, not only the number of marked items.

### 5. While building it

- Deletion tests run only in containers, with the source mounted read-only and no host folder or disk that they could delete.
- Test the limits with a made-up drive size, never by creating or deleting large real data.

### What this does not prevent

Someone who reads the warning and types the number can still delete up to half a disk, and can do it again. A program outside the app can still change files while a delete runs. The app itself has no way to format a disk or write to it directly.

## Scope

**In:** x86_64 desktop Linux, built and tried first on Ubuntu 26.04 with GNOME on Wayland. Everything phase 1 does: scan, browse, treemap, mark and delete, suggestions, growth, duplicates, history.

**Out:** running as root, running system commands, macOS, ARM, Flatpak/Snap packaging of the app itself.

## Decisions (approved 2026-12-29)

The size limits under "Safety against large accidents" were added afterwards. Their numbers are a first choice and can be changed.

1. **No "Restart as administrator" on Linux.** A graphical app run as root is fragile on Wayland and makes every mistake bigger. The button is hidden. System items are shown with the command the user can run.
2. **A scan stays on one filesystem.** Other mounts are listed, marked as such, and not entered. This also skips `/proc`, `/sys`, `/dev`, `/run` and Snap images with no special list.
3. **Trash only when it is a plain rename.** If it would mean copying, refuse and say why, just like "too large for the Recycle Bin" on Windows.
4. **Empty Trash is included**, so the sidebar works the same on both systems.
5. **Hard links are still counted once per name**, as in phase 1, with better notes (see Known limits).
6. **Build and test in Docker.** Rust is not installed on the Linux machine.

## Keeping the code clean

- No `cfg(target_os)` in the app crate. The UI asks `platform` for words and abilities: `BIN_NAME` ("Recycle Bin" / "Trash"), `FILE_MANAGER` ("Explorer" / "Files"), `CAN_ELEVATE`, system font paths.
- Every new `platform` function gets a Windows version. The only intended change on Windows is the extra safety.
- Rename `platform/unix.rs` to `linux.rs` and gate it with `cfg(target_os = "linux")`. Today it would also build on macOS and call itself Linux.
- `no_silent_deletes.rs` stays strict. The one new permission (emptying Trash, in `linux.rs`) is added to its list on purpose, in the same commit.

### Where the changes go

| File | Change |
|---|---|
| `platform/linux.rs` | Most of the work: mounts, guard list, Trash checks, Trash size and emptying, disk space, local time, rule variables |
| `platform/windows.rs` | Matching functions, the user's main folders, and the new word constants |
| `rules.toml` | Linux rules; no bulk marking for Old downloads |
| `scan.rs`, `tree.rs` | Don't enter mount points; new `MOUNT` flag |
| `delete.rs` | Size limits; measure again before deleting; stop at mount points; move to Trash through `platform` |
| `views/delete_dialog.rs` | Big-delete details and the typed confirmation |
| `rules.rs` | New app-data folder names to skip |
| `drives.rs` | Correct "used" space; hide system mounts |
| `app.rs`, `views/*`, `theme.rs` | Wording, hide the admin button, Linux fonts |

## Design

### Mount points (fixes A and B)

`platform::mount_points()` reads `/proc/self/mountinfo` (and decodes escapes such as `\040`). `platform::mount_of(path)` asks which mount a path is on (`statx`, `STATX_MNT_ID`, Linux 5.8 or newer). On Windows the first returns nothing and the second is always the same.

Use mounts, **not** device numbers. A bind mount from the same disk has the same device number, and would slip through.

Four layers:

1. **Guard.** `delete::check` adds every mount point as `Guard::Item`: not this item, and nothing that contains it, while things inside stay deletable. This covers both delete modes, at mark time and again right before acting.
2. **Same disk as the scan.** An item must be on the same mount as the scanned folder.
3. **Delete walk.** `remove()` checks every item against the mount it started on and stops there, reporting it. This protects against a mount that appears after the check.
4. **Scanner.** A folder on another mount becomes a zero-size row with the `MOUNT` flag, the same way links are shown.

### Trash without copying (fixes C)

The `trash` crate is not used to move things on Linux. It falls back to copy + delete after **any** "permission denied", which is too easy to guess wrong. `platform/linux.rs` has its own small writer that only ever calls `rename`, so nothing can be copied or removed:

- Same mount and device as the home Trash: use the home Trash.
- Otherwise: `.Trash/$uid` (only if `.Trash` is a real folder with the sticky bit) or `.Trash-$uid` at the top of that mount.
- The Trash folder, `files` and `info` must be real folders of the user's, on the same mount and device as the item. If not: *"This drive has no usable Trash, so it was left alone."*

The tests read the result back with the `trash` crate (a development dependency on Linux) and restore it.

### Trash size and Empty Trash

- Use `trash::os_limited::list` and `purge_all`, limited to the Trash folders on the chosen mount.
- `purge_all` uses `remove_dir_all`, which crosses mounts. Refuse to empty if any mount point is inside a Trash folder.
- Same confirmation dialog and history entry as Windows.

### Protected paths

Today only the main system folders, `/`, `/home`, `/var`, `/opt`, `/root` and the home folder itself are guarded. Add:

| Guard | Paths |
|---|---|
| Tree | `/lib32`, `/libx32`, `/nix`, `/snap`, `/var/lib`, `/var/cache`, `/var/log`, `/swapfile`, `/swap.img`, the Trash folders, `~/go/pkg/mod` |
| Item | `/srv`, `/mnt`, `/media`, other users' home folders, `~/.config`, `~/.local`, `~/.local/share`, `~/.cache`, `~/.var`, `~/.var/app`, `~/snap`, `~/.ssh`, `~/.gnupg` |

The home-folder entries matter most: a normal user can delete all of them today.

### Disk space and drives

- **Used space** is wrong by the blocks reserved for root. On this machine `/home` has 143 GB total, 22 GB available and 115 GB used, so "total minus available" says 121 GB. Take used space from `statvfs` `f_bfree`.
- **Drive list:** hide `/boot` and `/boot/efi`.
- **`drive_root`:** return the longest mount point that contains the path, not always `/`.
- **btrfs:** several mounts share one pool, so hide the "unaccounted" line there.
- **Notes under the totals** mention restore points and the Windows folder. Give Linux its own text.

### Other platform gaps

| Gap | Fix |
|---|---|
| Dates are shown in UTC | `localtime_r` (adds `libc`) |
| `XDG_DATA_HOME` that is empty or relative is accepted | Ignore it, as the spec for it says |
| Errors from Trash show raw library text | Linux messages in `delete.rs`; also "busy" means a mount |
| Only Segoe UI is looked for | Try the usual Ubuntu, Cantarell and Noto paths. Check on screen that Persian file names draw correctly |
| "Recycle Bin", "Explorer", "administrator", `C:\` wording | Use the `platform` constants |

## Linux suggestions

Rules without an `os` field already work on Linux: Cargo, Gradle, conda, AI models, old downloads, `node_modules`, `target`, `.venv`, VM disks, ISOs, archives, videos, model files.

New variables: `{home}`, `{cache}`, `{config}`, `{data}` (XDG folders) and `{downloads}` (from `user-dirs.dirs`, because the folder name is translated on some systems).

**Safe to clear:** pip, uv, npm, Yarn, pnpm metadata, Go build, golangci-lint, Composer and Playwright caches; thumbnails; Mesa and NVIDIA shader caches; Chrome, Chromium, Edge and Firefox caches, including their Snap and Flatpak locations.

**Your call:** pnpm store (note `pnpm store prune`), Android system images, Docker Desktop disk (compact, don't delete).

**Leave alone**, each with the command to run:

| Item | Note |
|---|---|
| Swap file | Managed by the system |
| apt / dnf / pacman package cache | `sudo apt clean` and friends |
| System journal | `sudo journalctl --vacuum-size=200M` |
| Old kernels | `sudo apt autoremove` |
| Snap and Flatpak system data | `flatpak uninstall --unused`; remove old Snap revisions |
| Docker data | `docker system prune` |
| Go module cache | `go clean -modcache` (its folders are read-only, so the app could not delete them anyway) |

Every "leave" path must be guarded and every other path must not be. The existing test for this becomes a Linux test too.

On this machine the first caches to show up would be uv (6.4 GB), Go build (5.4 GB) and npm (1.7 GB), plus a 5.1 GB pnpm folder.

## Milestones

Each ends with a working app and a commit, tests written first. Windows tests must pass on the Windows machine before merging; they can't be run from Linux.

**L0 — Ground work.** `Dockerfile` and `docker-compose.yml` for build, test and Clippy. Rename to `linux.rs`. Fix the failing test and the warning. Until L1 is done, the Linux app refuses to delete.

**L1 — Safety.**
- *L1a, both systems:* main-folder protection, size limits, typed confirmation, measuring again, no bulk marking of Old downloads. **Ship this to Windows as soon as it passes there.**
- *L1b, Linux:* mount guard, delete walk, scanner, Trash check, new protected paths, no deleting as root.
- Turn deleting on for Linux only when every safety test under Verification passes.

**L2 — Right numbers.** Used space, drive list, `drive_root`, local time, data folder.

**L3 — Trash.** Size in the sidebar, Empty Trash, error messages.

**L4 — Suggestions.** Variables, rules, guard agreement test.

**L5 — Desktop fit.** Wording, hidden admin button, fonts, check "Show in Files" and the folder picker on a real desktop, `.desktop` file and icon, README. Build releases on an older base image than the development one, so the program runs on older distributions.

## Verification

Tests that need mounts run in a container with `--tmpfs`, never on real disks.

- Cases A, B and C above, as regression tests: the file on the other filesystem survives, and the app says why.
- A bind mount from the same filesystem is refused (needs a privileged container).
- A symlink to a folder is never followed by scan or delete.
- An unreadable folder is flagged (run as a normal user, not root).
- Every protected path is refused; ordinary files in home are allowed.
- Each main folder is refused and a file inside it is allowed, also when the folder was moved or has a translated name.
- Just below and just above each size limit: no typing, typing needed, refused. Many small items add up the same as one big one.
- `delete::run` called directly with a big list and no typed confirmation deletes nothing.
- A folder that grew after the scan is skipped. So is one that was swapped for a link.
- When the mount table or drive size can't be read, nothing is deleted.
- In the dialog, a double click, Enter or Space never gets past the typed confirmation.
- Running as root on Linux, nothing can be deleted.
- On Windows, a volume mounted in a folder is not entered by scan or delete (needs administrator).
- Recycle a scratch folder, see it in the Files app, restore it.
- Scan `/` and `/home`: compare totals with `du -xsh` and `df`.
- Two scans show growth; copies show as duplicates and hard links don't.
- `cargo test --workspace` passes on both systems.

## Known limits (tell the user in the app or README)

- Deleting a file that a program still has open works, but the space is freed only when the program closes it.
- With btrfs or Timeshift snapshots, deleting may free less than shown.
- Hard-linked files (pnpm projects, Timeshift) are counted once per name, so folder sizes can be too high.
- Without root, the app can't measure Docker data or parts of `/var`. They show as unreadable.
