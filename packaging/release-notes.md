See what fills your drives, and delete what you don't need. The app never deletes anything on its own.

## New in this version

- **Linux can move files to the Trash.** They stay on their own drive and can be restored from your Files app. Other drives connected inside a folder are never entered or deleted.
- **Persian, Arabic and Hebrew names** are shown in the right order.
- **More folders are protected on Linux**, such as `.config` and `.ssh`, and nothing can be deleted while the app runs as root.
- The project now has an MIT license.

## Downloads

| System | File | |
|---|---|---|
| Windows 10 and 11 | `rusty-cleanup-{version}-windows-x86_64.exe` | Nothing to install, just run it. |
| Linux | `rusty-cleanup-{version}-x86_64.AppImage` | Make it executable (`chmod +x`), then run it. |
| Ubuntu 22.04 or newer, Debian 12 or newer | `rusty-cleanup_{version}_amd64.deb` | `sudo apt install ./rusty-cleanup_{version}_amd64.deb` |

**On Linux, files can only be moved to the Trash for now.** Deleting permanently and emptying the Trash aren't in the app yet, so you free the space from your Files app.

**Windows may say "Windows protected your PC"** the first time, because the program isn't signed. Click *More info*, then *Run anyway*. You can compare the file with `SHA256SUMS.txt` first.
