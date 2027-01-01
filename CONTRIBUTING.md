# Contributing

Thanks for helping! One rule comes before all others: **nothing is ever deleted without the user's permission.** Read [`no_silent_deletes.rs`](crates/core/tests/no_silent_deletes.rs) before touching anything that deletes. It fails if new code gains a way to delete or change files.

## Where things are

| Place | What it is |
|---|---|
| `crates/core` | All the logic, no UI. Anything specific to one operating system is in `src/platform`. |
| `crates/app` | The window, built with egui. Colours, fonts and buttons are in `src/theme.rs`. Anything that shows a file name goes through `views::on_screen`, or Persian and Arabic come out in the wrong order. |
| `crates/core/src/rules.toml` | What Suggestions knows |
| `crates/core/src/limits.rs` | When a deletion counts as big, or too big |
| `docs/superpowers/specs` | Design notes, including the plan for Linux |

## Test

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
```

On Linux without Rust, only Docker is needed. The container can't write to the project or to anything else of yours, so tests that delete can't harm it. Run `safety` too after changing anything about deleting, scanning or protected folders.

```sh
docker compose run --rm dev    # tests
docker compose run --rm safety # deletion tests on made-up disks, and on a build as released
docker compose run --rm dev cargo clippy --locked --workspace --all-targets
# Check that the Windows code still compiles:
docker compose run --rm dev cargo clippy --locked --workspace --all-targets --target x86_64-pc-windows-gnu
```

## Linux packages

Builds the AppImage and the `.deb` into `dist/`:

```sh
docker compose run --rm packages
```

## Screenshots

If the look changes, take the README's pictures again on Windows. They show an invented drive, never your files.

```sh
cargo test -p rusty-cleanup readme_pictures -- --ignored
```

## Release a new version

1. Raise `version` in `Cargo.toml`, run `cargo check` so `Cargo.lock` follows, and update "New in this version" in `packaging/release-notes.md`.
2. Commit and push. **Only then** make the tag, with the same number, and push it:

   ```sh
   git push origin main
   git tag -a v1.2.3 -m "Rusty Cleanup 1.2.3"
   git push origin v1.2.3
   ```

3. GitHub tests on both systems, builds the three files and makes a **draft** release. Try the files, then publish the draft.

To try the builds without a release, use *Run workflow* on the Release page under Actions.
