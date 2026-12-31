# Rusty Cleanup

Disk space viewer and cleaner (Rust, egui) for Windows and Linux. `CONTRIBUTING.md` has the code map and release steps.

**Hard rule: nothing is ever deleted, moved or marked without the user's click.** Never weaken a check or a limit to make a test pass.

## Commands

If `cargo` isn't on the host, use Docker for everything:

```sh
docker compose run --rm dev                                                                      # all tests
docker compose run --rm dev cargo test --locked -p rusty-cleanup-core --lib limits::             # one core module
docker compose run --rm dev cargo test --locked -p rusty-cleanup the_first_page                  # one app test
docker compose run --rm dev cargo test --locked -p rusty-cleanup-core --test no_silent_deletes
docker compose run --rm dev cargo clippy --locked --workspace --all-targets
docker compose run --rm dev cargo clippy --locked --workspace --all-targets --target x86_64-pc-windows-gnu
docker compose run --rm safety                                                                   # tests with several mounted disks
```

- Before finishing: tests and both clippy runs. Add `safety` after touching deleting, scanning, mounts, Trash or protected paths.
- The Windows clippy run only type-checks. `#[cfg(windows)]` tests run only on Windows (CI does it, on a version tag or a manual run), so say that they were not run.
- On Linux, clippy already gives dead-code warnings for `crates/app/src/app/pictures.rs` (its only test is Windows-only). Ignore those, and add no others.
- **Don't run `cargo fmt`.** The code is not rustfmt-formatted and there is no config, so it would rewrite almost every file. Match the style around you.
- `/src` is read-only in the containers, even with an extra `-v`. After changing a version or dependency, `--locked` fails until `Cargo.lock` is updated:

  ```sh
  docker run --rm -u "$(id -u):$(id -g)" -v "$PWD:/src" -w /src -v rusty-cleanup_cache:/cache \
    -e CARGO_HOME=/cache/cargo rusty-cleanup-dev cargo update --workspace
  ```

## Deletion code

- `crates/core/tests/no_silent_deletes.rs` counts, per file, the exact number of calls such as `remove_file`, `fs::rename`, `File::create`, `OpenOptions` and `Command::new`. If it fails, first try to avoid the new call. Change the list only on purpose, with a comment saying why.
- That test finds the end of the real code by the exact text `#[cfg(test)]\nmod tests`. Keep the test module last in the file and with that name.
- `Approval::given_by_user` is called only in `views/delete_dialog.rs`, `delete::run` and `marks.add` only in `app.rs`.
- Safety checks belong in `core` (`delete.rs`), not in the UI. If something can't be checked, refuse to delete.
- On Linux, compare mounts (`platform::mount_of`), not device numbers: bind mounts share a device number. Don't use the `trash` crate to move files there, because it can fall back to copy and delete.
- The `test-deletes` feature unlocks permanent deletion on Linux for tests. The app's dev-dependencies turn it on, so workspace tests don't show how a release behaves. `tests/linux_normal_build.rs` does, through `safety`. Never enable it in normal dependencies.
- Never run ignored deletion tests outside `safety`. Its script picks unit tests by name: start new ones with `disks_` (several disks) or `root_` (running as root), or they won't run.

## Structure

- OS-specific code goes in `crates/core/src/platform`. `windows.rs` and `linux.rs` must expose the same functions, so add new ones to both. No OS `cfg` in the app crate outside tests; ask `platform` for names and abilities.
- Suggestions are data in `crates/core/src/rules.toml`: the first match wins, and each rule uses exactly one of `paths`, `dir_names` or `file_ext`. "Leave" paths must be protected and all other paths must not be; the test for this runs only on Windows.
- App tests drive the whole window with `egui_kittest`. `RC_SHOTS=<folder>` saves pictures but needs a GPU adapter, so it fails in the `dev` container.
- The Linux plan and its current progress are in `docs/superpowers/specs/2026-12-29-linux-support-design.md`. Update it, and the Linux notes in `README.md`, `packaging/release-notes.md` and `crates/app/Cargo.toml`, when Linux abilities change.

## Releases

A `v*` tag must match `version` in the root `Cargo.toml`, or CI fails. CI only makes a draft release. Don't tag or push unless asked.
