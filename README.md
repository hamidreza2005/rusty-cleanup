<div align="center">

<img src="packaging/linux/rusty-cleanup.svg" width="88" alt="">

# Rusty Cleanup

**See what fills your drives, and delete what you don't need.**

[![Release](https://img.shields.io/github/v/release/hamidreza2005/rusty-cleanup?label=release)](https://github.com/hamidreza2005/rusty-cleanup/releases) ![Windows and Linux](https://img.shields.io/badge/runs_on-Windows_%7C_Linux-2670d4) ![Written in Rust](https://img.shields.io/badge/written_in-Rust-b7410e) [![MIT license](https://img.shields.io/badge/license-MIT-3da639)](LICENSE)

[Download](#download) · [Features](#features) · [Safety](#safety) · [Contributing](CONTRIBUTING.md)

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/folders-light.png">
  <img src="docs/screenshots/folders.png" alt="The Folders page: a list of folders sorted by size, next to a map where every file is a block">
</picture>

</div>

Rusty Cleanup is a small native desktop app that shows where your disk space went and helps you get it back. It needs no account and doesn't go online. **It never deletes anything on its own.**

## Features

- 🗺️ **Folders and map**: everything on the drive, sorted by size, next to a map where bigger blocks are bigger files.
- 🧹 **Suggestions**: recognises caches, build output, virtual machines, AI models and more, and tells you what is safe to clear, what is your call and what to leave alone.
- 📈 **Growth**: remembers every scan, so you can see what ate your disk since last time.
- 👯 **Duplicates**: finds files with exactly the same contents.
- 📄 **Largest files**: filter by size and type.
- 🧾 **History**: a log of everything you deleted, how, and whether it worked.
- ⚡ **Fast**: a repeat scan of 2 million files and folders took about 8.5 seconds on the author's PC.
- 🌗 **Dark and light**, following your system.

## Screenshots

| Suggestions | What grew since the last scan |
|---|---|
| ![Suggestions, grouped into safe to clear, your call and leave alone](docs/screenshots/suggestions.png) | ![A list of files and folders that grew, are new or are gone](docs/screenshots/growth.png) |
| **Nothing goes without your OK** | **Duplicates** |
| ![The dialog that lists what will be deleted and asks how](docs/screenshots/review.png) | ![Two copies of the same video with buttons to mark all but one](docs/screenshots/duplicates.png) |

<sub>The drive in these pictures is made up.</sub>

## Download

Get the latest version from the [**releases page**](https://github.com/hamidreza2005/rusty-cleanup/releases).

| System | File | How to run it |
|---|---|---|
| Windows 10 and 11 | `…-windows-x86_64.exe` | Open it. There is nothing to install. |
| Linux | `…-x86_64.AppImage` | `chmod +x` the file, then open it. |
| Ubuntu 22.04+, Debian 12+ | `…_amd64.deb` | `sudo apt install ./rusty-cleanup_*_amd64.deb` |

> [!NOTE]
> **On Linux, files can only be moved to the Trash for now.** Deleting permanently and emptying the Trash aren't in the app yet, so you free the space from your Files app. The [plan](docs/superpowers/specs/2026-12-29-linux-support-design.md) says what is left to do.

Windows may say *"Windows protected your PC"* the first time, because the program isn't signed. Click **More info**, then **Run anyway**. Every release has a `SHA256SUMS.txt` to check the file against.

## How to use it

1. **Scan** a drive or a folder. This only reads.
2. **Look around.** Click a block on the map to find it in the list, double-click to zoom in.
3. **Tick** what you don't need.
4. **Review and delete…** shows exactly what will go. Nothing happens until you confirm there.

On the Folders page, the arrow keys move and open folders, and <kbd>Space</kbd> or <kbd>Delete</kbd> ticks an item.

## Safety

A tool that deletes files has to be careful, so this one is:

- **You always confirm.** Scanning, suggestions, growth and duplicates only read, and nothing is ticked for you.
- **Recycle Bin first.** Deleting permanently is a separate choice that asks twice. Items too big for the Recycle Bin are left alone, not destroyed.
- **Important places are refused**: whole drives, system folders, your profile, and main folders such as Documents and Pictures. You can still delete things inside your main folders.
- **Big deletions need extra care.** From 50 GB, 100,000 files, or a tenth of what is on the drive (and at least 5 GB), you have to type the size. More than half of the drive in one go (and at least 20 GB) is refused, unless it is a single file.
- **It checks again right before deleting.** Whatever grew by more than 1 GB, or can't be read, is left alone.
- **Tests guard these rules.** One of them fails if new code gains a way to delete or change files.

Still, keep a backup of anything you can't lose.

## Good to know

- Sizes are the space used on disk, which is what you get back by deleting.
- Files with several names, mostly in `C:\Windows`, are counted once per name.
- On Windows, settings, saved scans and the history are in `%LOCALAPPDATA%\rusty-cleanup`. The last 20 scans of each place are kept.
- The history is a text file, `deletions.jsonl`. If it can't be written, for example because the disk is full, a deletion you confirmed still goes ahead and the app tells you.

## Build it yourself

You need [Rust](https://rustup.rs):

```sh
git clone https://github.com/hamidreza2005/rusty-cleanup.git
cd rusty-cleanup
cargo run --release -p rusty-cleanup
```

[CONTRIBUTING.md](CONTRIBUTING.md) has the tests, the Linux packages and how the code is laid out.

## Contributing

Bug reports, ideas and pull requests are welcome. Good places to start:

- **Teach it a new cache.** What Suggestions knows is one readable file, [`rules.toml`](crates/core/src/rules.toml).
- **Help finish Linux.** The [Linux plan](docs/superpowers/specs/2026-12-29-linux-support-design.md) lists every step.
- **[Report a problem](https://github.com/hamidreza2005/rusty-cleanup/issues)** with your system, what you did and what happened.

Built with [egui](https://github.com/emilk/egui), [rayon](https://github.com/rayon-rs/rayon), [trash](https://github.com/Byron/trash-rs) and [BLAKE3](https://github.com/BLAKE3-team/BLAKE3).

## License

[MIT](LICENSE). Use it, change it and share it, as long as the copyright notice stays with it.
