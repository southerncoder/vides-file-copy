# Docker Testing Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build, test and drive videscopy inside a disposable Linux container, with tests that show it does not lose data.

**Architecture:** An image holds the toolchain, a copy of the source and fetched crates. `docker/test.ps1` runs it offline and unprivileged. New tests live beside the existing ones; a Python WebDriver script drives the desktop app through `tauri-driver` under `xvfb`.

**Tech Stack:** Rust 1.98.1, Docker (Linux engine 29), Debian base image, proptest, tauri-driver, WebKitWebDriver, Python selenium.

**Spec:** `docs/superpowers/specs/2026-12-12-docker-testing-design.md`

## Global Constraints

- Nothing from the host is mounted writable. The source is copied into the image.
- Containers run as a non-root user with `--network none`, `--cap-drop ALL`, `--security-opt no-new-privileges`; never `--privileged`, never the Docker socket.
- `CARGO_TARGET_DIR` is set in the image; `.cargo/` is excluded from the build context.
- Existing Windows tests keep passing on the host: `cargo test --workspace --no-fail-fast`. New tests are temp-folder only and either pass on Windows or are `#[cfg(unix)]`.
- A bug a test finds is fixed test first, in the same task.
- Work on `safety-hardening`. Do not push.

## Review Focus

- Destination inside a source, or a source inside the destination, with purge or move: refused, nothing changed (Task 2).
- A Linux file name that is not UTF-8: copied and protected from purge under the same bytes (Task 2).
- A source folder that cannot be written during a move: the job reports failure and no data is lost (Task 2).
- A link already in the destination that points outside it: nothing is written through it (Task 3).
- A named pipe in a source: reported as failed, the job finishes (Task 3).

---

### Task 1: Container runner and a green Linux baseline

**Files:**
- Create: `docker/Dockerfile`, `docker/run.sh`, `docker/test.ps1`, `.dockerignore`
- Modify: whatever fails to build, lint or pass on Linux (never compiled there before)

**Interfaces:**
- Produces: `powershell docker/test.ps1` builds image `videscopy-test` and runs `docker/run.sh`; exit code is the script's. `run.sh` is `set -eu` and later tasks append steps to it.

- [ ] **Step 1:** Write `.dockerignore` excluding `target`, `.cargo`, `.git`, `.tokensave`, `.superpowers`, `analysis`, `*.exe`.
- [ ] **Step 2:** Write the Dockerfile: base `rust:1.98.1-bookworm`; apt `libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev`; `rustup component add clippy`; non-root user uid 1000; `ENV CARGO_TARGET_DIR=/target CARGO_NET_OFFLINE=true` (set offline only after `cargo fetch --locked`); `/target` and the source owned by the user.
- [ ] **Step 3:** Write `run.sh` (`cargo clippy --workspace --all-targets --locked -- -D warnings`, then `cargo test --workspace --no-fail-fast --locked`) and `test.ps1` (`docker build`, then `docker run --rm` with the Global Constraints flags and the named volume `videscopy-target:/target`; `exit $LASTEXITCODE`).
- [ ] **Step 4:** Run `powershell -File docker/test.ps1`. Expected: image builds; clippy or tests may fail, since this is the first Linux compile. List every failure.
- [ ] **Step 5:** Fix each failure. A real bug gets a failing test first; a Windows-only assumption in a test gets `#[cfg(windows)]` with a Linux counterpart where the behaviour exists.
- [ ] **Step 6:** Run `docker/test.ps1`. Expected: exit 0. Run `cargo test --workspace --no-fail-fast` on the host. Expected: 0 failed.
- [ ] **Step 7:** Commit: `test: run the Linux build and tests in Docker`.

### Task 2: Nothing outside the job changes

**Files:**
- Modify: `crates/engine/tests/common/mod.rs`
- Create: `crates/engine/tests/containment_test.rs`

**Interfaces:**
- Produces, in `common`: `pub fn snapshot(root: &Path) -> BTreeMap<PathBuf, Snap>` with `pub enum Snap { Dir, File(Vec<u8>), Link(PathBuf) }`, never following links; `Fault::CancelAfter(&'static str, Arc<OnceLock<Arc<JobControl>>>)`, which copies that file and then cancels.

Each test lays out `tmp/{src,dst,decoy}`, puts files in `decoy`, and asserts `snapshot(decoy)` is equal before and after.

- [ ] **Step 1:** Write the tests:
  - `purge_leaves_neighbours_alone` (quarantine and `permanent: true`): orphan gone from `dst`, decoy equal.
  - `move_leaves_neighbours_alone`: sources gone, `dst` holds their bytes, decoy equal.
  - `cancel_with_delete_removes_only_this_jobs_copies`: `CancelCleanup::Delete`; an unrelated file already in `dst` survives, decoy equal, every source still exists.
  - `nested_source_and_destination_are_refused`: both nestings, with purge and with move; `run()` is `Err` and `snapshot(tmp)` is equal.
  - `non_utf8_names_survive_copy_and_purge` (`cfg(unix)`): name bytes `b"f\xff"`; copied, then a purge run reports `files_purged == 0`.
  - `move_from_an_unwritable_folder_reports_failure` (`cfg(unix)`, mode `0o555`): `!result.is_success()`, the bytes exist in both places. Restore the mode before the test ends.
- [ ] **Step 2:** Run `docker/test.ps1`. Expected: compile failure first for `snapshot` and `CancelAfter`; after adding them, record which tests pass and which fail.
- [ ] **Step 3:** For each test that passes immediately, break the guarded behaviour temporarily and see it fail, then restore. For each real failure, fix the engine.
- [ ] **Step 4:** Run `docker/test.ps1` and the host suite. Expected: 0 failed.
- [ ] **Step 5:** Commit: `test: purge, move and cancel never touch files outside the job`.

### Task 3: Links and special files

**Files:**
- Create: `crates/engine/tests/link_escape_test.rs` (`#![cfg(unix)]`)
- Modify: as needed `crates/engine/src/engine.rs`, `crates/fs-adapter/src/copy.rs`, `crates/engine/src/purge.rs`

**Interfaces:**
- Consumes: `common::{snapshot, write, job, engine, purge}`.

- [ ] **Step 1:** Write the tests:
  - `purge_does_not_follow_a_link_out_of_the_destination`: `dst/out -> ../decoy`, not in the source; decoy equal, `dst/out` no longer at its old path.
  - `a_source_link_is_copied_as_a_link`: `src/out -> ../decoy`; `dst/out` is a link; decoy equal, also after a move and after a purge run.
  - `copy_does_not_write_through_a_destination_folder_link`: `src/sub/a.txt`, `dst/sub -> ../decoy`, decoy holds `a.txt`. Assert decoy equal and `files_failed == 1`.
  - `a_named_pipe_is_reported_not_read`: create with `mkfifo`; run on a thread and require it to finish within 30 s; `files_failed == 1`, other files copied.
- [ ] **Step 2:** Run `docker/test.ps1`. Expected: at least the pipe test fails (known hang), probably the folder-link test too.
- [ ] **Step 3:** Fix: fail any source entry that is neither file, folder nor link; before writing, refuse a destination whose existing parent folders below the destination root include a link.
- [ ] **Step 4:** Run `docker/test.ps1` and the host suite. Expected: 0 failed.
- [ ] **Step 5:** Commit: `fix: do not write through destination links or read special files`.

The destination root itself may still be a link; only links below it are refused.

### Task 4: Full disk and killed copy

**Files:**
- Create: `crates/engine/tests/disk_full_test.rs`, `crates/cli/tests/kill_test.rs`
- Modify: `docker/run.sh`, `docker/test.ps1`

**Interfaces:**
- Consumes: `docker/run.sh`.
- Produces: `VIDESCOPY_SMALL_FS=/small`, a tmpfs from `--tmpfs /small:size=8m,uid=1000`.

- [ ] **Step 1:** Write `a_full_disk_keeps_the_old_file`, `#[ignore = "needs VIDESCOPY_SMALL_FS"]`: old 1 MiB `dst/big` on the small filesystem, 16 MiB source. Assert `files_failed == 1`, old bytes intact, no other file in `dst`. Run it again with move: source still present.
- [ ] **Step 2:** Add to `run.sh`: `cargo test -p videscopy-engine --test disk_full_test --locked -- --ignored`, and the tmpfs and variable to `test.ps1`.
- [ ] **Step 3:** Write `a_killed_copy_leaves_no_partial_file` (`cfg(unix)`): run `CARGO_BIN_EXE_videscopy` with `--move` on a 512 MiB non-zero source over an old destination file; kill when a second file appears in `dst`. Assert the destination name holds exactly the old bytes and the source is intact. Retry up to 5 times if the copy finished first; fail if no attempt was killed mid-copy. Then rerun and assert it completes.
- [ ] **Step 4:** Run `docker/test.ps1`. Expected: PASS. Prove each test can fail by temporarily copying straight to the final name in `copy_atomic`; both fail; restore.
- [ ] **Step 5:** Commit: `test: full disk and killed copy keep old files intact`.

### Task 5: Random trees

**Files:**
- Create: `crates/engine/tests/random_tree_test.rs`
- Modify: `crates/engine/Cargo.toml` (dev-dependency `proptest = "1"`), `Cargo.lock`

**Interfaces:**
- Consumes: `common::{snapshot, faulty, Fault, job, engine, purge}`.

Generate trees of up to 20 files, depth 3, names from a small fixed pool so source and destination collide, contents up to 64 bytes, and at most one injected `FailCopy`. 64 cases per property.

- [ ] **Step 1:** Write the properties:
  - `move_never_loses_the_only_copy`: every original source content is afterwards at its source path or its destination path.
  - `purge_keeps_everything_recoverable`: every original destination file not overwritten by a source file is at its path or under `.videscopy-trash`.
  - `copy_twice_is_stable`: after a successful copy the destination holds every source file's bytes, and a second run leaves `snapshot(dst)` equal.
- [ ] **Step 2:** Run `cargo test -p videscopy-engine --test random_tree_test` on the host. Expected: compile failure until proptest is added, then PASS or a minimal failing tree. Fix any failure in the engine.
- [ ] **Step 3:** Break the move's "delete only after a good copy" rule temporarily; expected: property 1 fails. Restore.
- [ ] **Step 4:** Run `docker/test.ps1` (rebuilds the image with the new crates) and the host suite. Expected: 0 failed.
- [ ] **Step 5:** Commit: `test: random trees keep data under move, purge and repeat copies`.

### Task 6: Drive the desktop app

**Files:**
- Create: `docker/e2e.py`
- Modify: `docker/Dockerfile`, `docker/run.sh`; `crates/gui/**` only to fix what this finds

**Interfaces:**
- Consumes: binary `$CARGO_TARGET_DIR/debug/videscopy-gui`.
- Produces: `run.sh` ends with `cargo build -p videscopy-gui --features tauri/custom-protocol --locked` and `xvfb-run -a python3 docker/e2e.py`.

- [ ] **Step 1:** Add apt `webkit2gtk-driver xvfb xauth python3-selenium` (if the package is missing, a venv with pinned `selenium`) and `cargo install tauri-driver --locked` pinned with `--version` to the version first installed.
- [ ] **Step 2:** Write `e2e.py` (stdlib `unittest` + selenium): start `tauri-driver` on 127.0.0.1:4444, capability `tauri:options.application`, each test in its own temp dir with `VIDESCOPY_PROFILE_DIR` inside it. Tests:
  - `test_copy_from_the_toolbar`: fill `#src-input`, `#dst-input` (fire `input`), click `#btn-start`, wait for `#sum-copied` = `2 copied`; files match on disk.
  - `test_saved_purge_profile_quarantines`: New, name, paths, tick `#pm-purge`, Save; profile file exists; Start; orphan is under `.videscopy-trash`.
  - `test_refusing_hook_consent_runs_nothing`: a profile with a pre-copy `touch` command; replace `window.confirm` with one returning `false`; Start; marker file absent, nothing copied.
- [ ] **Step 3:** Run `docker/test.ps1`. Expected: three tests PASS. Failures in the app (CSP included) are fixed test first.
- [ ] **Step 4:** If `tauri-driver` cannot start a session under these container limits, stop and report; do not loosen the Global Constraints.
- [ ] **Step 5:** Commit: `test: drive the desktop app end to end in Docker`.

### Task 7: Manual-only CI

**Files:**
- Modify: `.github/workflows/ci.yml`

- [ ] **Step 1:** Replace the `on:` block with `on:` / `workflow_dispatch:`. Keep the jobs.
- [ ] **Step 2:** Run `python -c "import yaml;print(yaml.safe_load(open('.github/workflows/ci.yml'))[True])"`. Expected: `{'workflow_dispatch': None}`.
- [ ] **Step 3:** Commit: `ci: run only when started by hand`.

## After all tasks

Run `docker/test.ps1` and `cargo test --workspace --no-fail-fast` on the host once more. Expected: exit 0, 0 failed. macOS stays unverified until the repository has a remote.
