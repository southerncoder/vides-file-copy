# VidesCopy Safety Hardening Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** VidesCopy never loses data silently, behaves the same on Windows, macOS and Linux, and does only what its options say.

**Architecture:** Every file goes to a temp file beside its target, is flushed, then renamed over the target. A shared `JobControl` carries cancel and pause into every loop. Destructive steps (purge, move) run only after a complete, successful enumeration and copy, and purge moves files to a quarantine folder.

**Tech Stack:** Rust 2024 (toolchain 1.98.1), Cargo workspace `domain`, `fs-adapter`, `engine`, `verify-log`, `cli`, `gui` (Tauri v2, plain HTML/JS).

**Spec:** the safety review of 2026-12-12. It is restated in the coverage table at the end.

## Global Constraints

- Test first. Watch each new test fail before writing the code.
- After every task: `cargo test --workspace --no-fail-fast` passes and adds no warnings.
- Several source files have a BOM and CRLF line endings. Keep them.
- New `JobConfig` fields carry `#[serde(default)]`, so saved profiles still load.
- A dry run writes nothing and runs no hooks.
- An option that cannot be honoured is an error or a printed warning, never silently ignored.
- Reserved names in a destination: `.videscopy-trash`, `.videscopy.lock`, `.vcpart-*`.
- New dependencies allowed: `sha2`, `filetime` (already in the workspace), `unicode-normalization` (macOS), `xattr` (Unix). No others without a reason in the commit message.

## Review Focus

1. Disk full or network drop mid-file: the old destination file is intact and no temp file remains (Tasks 2 and 3).
2. Destination locked by another process, for example antivirus: the file is reported failed and the old copy is intact (Task 3).
3. Empty or wrong source with purge on: nothing is removed and the job exits non-zero (Task 7).
4. Windows paths over 260 characters: copy, verify and purge work (Task 3).
5. Source rewritten while being copied during a move: the source is kept (Task 4).

## Order

| Phase | Tasks | Ships |
|---|---|---|
| 0 Baseline | 1 | Committed, green baseline |
| 1 Stop data loss | 2–7 | Safe copy, move, purge |
| 2 Threading | 8–10 | Honest failures, responsive cancel, one writer |
| 3 Cross-platform | 11–13 | Same behaviour on three systems |
| 4 Honest features | 14–15 | No silent no-ops |
| 5 GUI security and CI | 16–18 | Hardened app, automated checks |

---

### Task 1: Baseline commit and green suite

**Files:** Modify `.gitignore`, `crates/gui/src/commands.rs` (or the engine, as the diagnosis shows).

- [ ] **Step 1:** Add to `.gitignore`: `setup.exe`, `*.msi`, `*.chm`, `EULA.doc`, `readme.txt`, `/analysis/`. These are the original vendor's files and decompiled material; do not commit them.
- [ ] **Step 2:** `git add .gitignore Cargo.toml Cargo.lock crates .github docs`, check `git status` lists nothing from step 1, commit `chore: baseline`.
- [ ] **Step 3:** Diagnose `real_corpus_integration_tests` ("S1 expected 115 files copied, got 88") with superpowers:systematic-debugging. First compare the file count in `D:\Code\PersonalDev\RichCopy\test_files` with 115. If the corpus changed, the test builds its own fixture or skips with a printed reason; if the engine drops files, fix the engine with a new small test.
- [ ] **Step 4:** Clear the two existing warnings (unread `config` in `adapter.rs`, unused `AttributeFilter` import in `filter.rs`).
- [ ] **Step 5:** `cargo test --workspace --no-fail-fast` shows zero failures. Commit.

### Task 2: Injectable failures

**Files:** Modify `crates/engine/src/engine.rs`. Create `crates/engine/tests/common/mod.rs`, `crates/engine/tests/fault_test.rs`.

**Interfaces — Produces:**
- `CopyEngine::with_adapter(config: Arc<JobConfig>, adapter: Arc<dyn FilesystemAdapter>) -> CopyEngine`
- `common::{write, read, job, engine, purge}` (moved from `data_loss_test.rs`)
- `common::FaultAdapter { inner: LocalAdapter, fault: Fault }`, `enum Fault { FailCopy(&'static str), PanicCopy(&'static str) }`, matched on the source file name.

- [ ] **Step 1: Failing test**

```rust
#[test]
fn a_failed_copy_is_counted_and_keeps_the_source_on_move() {
    // FailCopy("a.txt"), move job
    assert_eq!(result.files_failed, 1);
    assert!(src.join("a.txt").exists());
}
```
- [ ] **Step 2:** `cargo test -p videscopy-engine --test fault_test` fails: no `with_adapter`.
- [ ] **Step 3:** Add the constructor; `new` delegates to it. Move the helpers.
- [ ] **Step 4:** Test passes. Commit `test: injectable filesystem faults`.

### Task 3: Atomic writes

**Files:** Create `crates/fs-adapter/src/copy.rs`, `crates/fs-adapter/tests/atomic_test.rs`. Modify `adapter.rs`, `lib.rs`, `error.rs`.

**Interfaces — Produces:** `copy::copy_atomic(src: &Path, dst: &Path, opts: &CopyOptions) -> Result<u64, FsError>`, called by `LocalAdapter::copy_file`.

- [ ] **Step 1: Failing tests** (assertions)

| Test | Setup | Assert |
|---|---|---|
| `failed_copy_keeps_the_old_destination` | Windows: deny read on a range with `LockFile`; Unix: source is a directory | dst reads `"old"`; no `.vcpart-*` in the folder |
| `successful_copy_leaves_no_temp_file` | plain copy | dst equals src; folder has one entry |
| `locked_destination_fails_and_survives` (Windows) | dst opened with `share_mode(0)` | `Err`; dst content unchanged |
| `readonly_destination_needs_force` | dst read-only | `Err` without force; replaced with force |
| `long_paths_copy` | nested path of 300+ chars | `Ok`, contents equal |

- [ ] **Step 2:** Run; the first test fails because the destination is truncated.
- [ ] **Step 3:** Implement. Order: same-file check → create parent → temp path `dst_dir/.vcpart-<pid>-<atomic counter>` opened with `create_new` → write → `sync_all` → timestamps and attributes on the temp → `std::fs::rename(temp, dst)` → Unix: `sync_all` on the parent directory. A drop guard removes the temp on every error path. Check read-only dst explicitly before writing. Keep the chunked loop and `progress_counter` for now.
- [ ] **Step 4:** Tests pass. Commit `fix: write destinations atomically`.

### Task 4: Safe move

**Files:** Modify `copy.rs`, `error.rs`, `engine.rs`. Test `atomic_test.rs`, `fault_test.rs`.

**Interfaces — Produces:** `FsError::SourceChanged { path: String }`.

- [ ] **Step 1: Failing tests**
  - `a_source_that_changes_during_copy_is_an_error`: a test-only `CopyOptions.on_block: Option<Arc<dyn Fn() + Send + Sync>>` appends to the source mid-copy. Assert `SourceChanged` and dst absent.
  - `move_always_verifies`: a `FaultAdapter` variant `Fault::Corrupt(name)` writes wrong bytes and returns `Ok`. Move job with `VerifyPolicy::None`. Assert source exists and `!result.is_success()`.
- [ ] **Step 2:** Run; both fail.
- [ ] **Step 3:** Record source length and modified time before and after the copy; differ → `SourceChanged` (retryable). In `engine.rs`, `need_verify` is also true when `move_files`; policy `None` becomes `Blake3`. Re-check length and modified time just before each source deletion.
- [ ] **Step 4:** Tests pass. Commit `fix: delete moved sources only after verification`.

### Task 5: Real SHA-256

**Files:** Modify `crates/verify-log/Cargo.toml`, `verify.rs`.

- [ ] **Step 1: Failing test** `sha256_detects_same_size_corruption`: files `"aaaa"` and `"aaab"` under `VerifyPolicy::Sha256` → `files_failed == 1`, detail starts with `"sha256:"`.
- [ ] **Step 2:** Fails: size-only comparison passes it.
- [ ] **Step 3:** Hash with `sha2::Sha256` in the same block loop as Blake3; delete `verify_size`.
- [ ] **Step 4:** Passes. Commit.

### Task 6: Verify reads the disk, not the cache

**Files:** Modify `verify.rs`.

Verifying right after a write can read back cached pages.

- [ ] **Step 1:** Add `open_for_verify(path: &Path) -> io::Result<File>`. Linux: `posix_fadvise(DONTNEED)` after the Task 3 `sync_all`. macOS: `fcntl(F_NOCACHE)`. Windows: keep buffered reads; unbuffered reads need sector-aligned buffers and are out of scope. Say so in `--help` for `--verify`.
- [ ] **Step 2:** Existing verify tests pass on each system (CI, Task 18). Commit.

### Task 7: Recoverable purge with a limit

**Files:** Create `crates/engine/src/purge.rs` (move `purge_orphans` there), `crates/engine/tests/purge_test.rs`. Modify `domain/src/policy.rs`, `config.rs`, `engine.rs`, `cli/src/args.rs`, `cli/src/main.rs`, `gui/frontend/index.html`.

**Interfaces — Produces:**
- `PurgePolicy { permanent: bool, max_percent: u8 }`, default `{ false, 50 }`, field `JobConfig.purge: PurgePolicy` with `#[serde(default)]`.
- `EngineResult.purge_refused: Option<u64>`; `is_success()` is false when `Some`.
- `purge_orphans(dst_root: &Path, expected: &HashSet<PathBuf>, protected: &HashSet<PathBuf>, config: &JobConfig) -> PurgeOutcome { purged: u64, refused: Option<u64> }`
- CLI `--purge-permanently`, `--max-purge-percent <0-100>`.

- [ ] **Step 1: Failing tests**
  - `purged_files_go_to_quarantine`: orphan `sub/x.txt` ends at `dst/.videscopy-trash/<run-id>/sub/x.txt`.
  - `quarantine_is_never_purged`: a second run leaves it.
  - `purge_refuses_past_the_limit`: 20 orphans, 5 kept → `purge_refused == Some(20)`, all 25 remain.
  - `purge_refuses_an_empty_source`: empty source, 3 files in dst → nothing removed, `!is_success()`.
  - `source_reserved_names_are_not_copied`: `src/.videscopy-trash/y` does not appear in dst.
- [ ] **Step 2:** Run; all fail.
- [ ] **Step 3:** Two passes: collect candidates, then decide. Refuse when nothing is expected and candidates exist, or candidates > 10 and exceed `max_percent` of destination files. Move with `rename` (same volume). `<run-id>` is UTC seconds plus pid. A dry run lists candidates and the refusal.
- [ ] **Step 4:** Tests pass; update existing purge tests that expect deletion. Commit `feat: recoverable, bounded purge`.

### Task 8: Panics and partial failures

**Files:** Modify `engine.rs`. Test `fault_test.rs`.

- [ ] **Step 1: Failing test** `a_panicking_worker_fails_the_job_and_blocks_purge`: `PanicCopy("a.txt")`, purge on, one orphan. Assert `files_failed >= 1`, orphan exists, `!is_success()`.
- [ ] **Step 2:** Fails: success, orphan purged.
- [ ] **Step 3:** Wrap each `copy_file` call in `std::panic::catch_unwind(AssertUnwindSafe(..))` and treat a panic as a failed item. A failed `join` of walker, router or worker adds one failure and sets `incomplete`, which skips purge. Also skip purge when `files_failed > 0`.
- [ ] **Step 4:** Passes. Commit `fix: count panics as failures`.

### Task 9: JobControl for cancel and pause

**Files:** Create `crates/domain/src/control.rs`. Modify `copy.rs`, `adapter.rs`, `engine.rs`, `gui/src/commands.rs`, `cli/src/main.rs`.

**Interfaces — Produces:**
```rust
pub struct JobControl { /* Mutex<State> + Condvar */ }
impl JobControl {
    pub fn cancel(&self); pub fn pause(&self); pub fn resume(&self);
    pub fn is_cancelled(&self) -> bool;
    /// Blocks while paused. Returns false once cancelled.
    pub fn checkpoint(&self) -> bool;
    /// Interruptible sleep. Returns false once cancelled.
    pub fn sleep(&self, d: Duration) -> bool;
}
```
`CopyEngine::control() -> Arc<JobControl>` replaces `cancel_flag()` and `pause_flag()`. `CopyOptions.control: Option<Arc<JobControl>>`. `FsError::Cancelled`. `EngineResult.cancelled: bool`, which makes `is_success()` false (update the literal in `outcome_test.rs`).

- [ ] **Step 1: Failing tests**
  - `cancel_interrupts_a_large_file`: `on_block` cancels after the first block → `Cancelled`, dst absent.
  - `cancel_interrupts_delayed_start`: `start_after` one hour ahead, cancel from another thread → `run` returns within 2 s.
  - `cancel_interrupts_retry_wait`: `FailCopy`, `retry_interval_secs: 60` → returns within 2 s.
- [ ] **Step 2:** Run; they time out or fail.
- [ ] **Step 3:** Call `checkpoint()` per block, per routed entry and per walked directory; use `sleep()` for delayed start, `wait_for_sources` and retries. A cancelled file is neither failed nor verified.
- [ ] **Step 4:** Pass. Commit `refactor: one cancellable job control`.

### Task 10: One writer per destination

**Files:** Create `crates/engine/src/lock.rs`. Modify `engine.rs`, `gui/src/commands.rs`.

**Interfaces — Produces:** `DestinationLock::acquire(dst: &Path) -> anyhow::Result<DestinationLock>` using `File::try_lock` on `dst/.videscopy.lock`; drop unlocks and removes the file. `JobHandle.thread: Option<JoinHandle<()>>`.

- [ ] **Step 1: Failing tests**
  - `a_second_job_on_the_same_destination_is_refused`: hold the lock, `run()` errors with "another job".
  - `starting_a_job_waits_for_the_previous_one` (GUI): the old `finished` flag is true before the new engine runs.
- [ ] **Step 2:** Fail.
- [ ] **Step 3:** Lock after `ensure_no_overlap`; skip in dry run. The GUI's new job thread cancels, then joins the old one, then runs.
- [ ] **Step 4:** Pass. Commit `fix: serialise jobs per destination`.

### Task 11: Name comparison on macOS

**Files:** Modify `crates/engine/src/paths.rs`, `Cargo.toml`.

- [ ] **Step 1: Failing tests** (`#[cfg(any(windows, target_os = "macos"))]`): `path_key("A/File.TXT") == path_key("a/file.txt")`; macOS only: composed `é` equals decomposed `e\u{301}`.
- [ ] **Step 2:** Fails on macOS (run in CI).
- [ ] **Step 3:** Fold case on both systems; on macOS apply NFC first. A case-sensitive Mac volume then purges less, which is the safe direction.
- [ ] **Step 4:** Passes. Commit.

### Task 12: Links, permissions, extended attributes

**Files:** Modify `walk.rs`, `adapter.rs`, `copy.rs`, `engine.rs`, `fs-adapter/Cargo.toml`.

**Interfaces — Produces:** `WalkEntry.is_symlink: bool`.

- [ ] **Step 1: Failing tests**
  - Unix `executable_bit_is_kept`: mode `0o755` survives.
  - Unix `symlinks_are_recreated_not_followed`: dst `link` has the same `read_link` target.
  - Windows `links_are_skipped_and_reported`: a junction in the source gets a `Skipped` history row and nothing under it is copied.
  - Move job: a skipped link stays in the source.
- [ ] **Step 2:** Fail.
- [ ] **Step 3:** Set `is_symlink` from `file_type()`, never descend into links. Unix: recreate with `std::os::unix::fs::symlink` through the temp-and-rename path; copy mode bits and `xattr` entries onto the temp file.
- [ ] **Step 4:** Pass. Commit `feat: preserve links and permissions`.

### Task 13: Windows native copy and timestamp tolerance

**Files:** Modify `copy.rs`, `domain/src/policy.rs`, `engine/src/filter.rs` (`should_copy`), `args.rs`, `main.rs`.

**Interfaces — Produces:** `ComparePolicy.timestamp_tolerance_secs: u32` (default 2); CLI `--ts-tolerance <secs>`.

- [ ] **Step 1: Failing tests**
  - Windows `alternate_data_streams_are_copied`: write `src.txt:meta`, assert it on dst.
  - `times_within_tolerance_are_the_same`: 1 s apart is skipped under `--copy-if-ts-diff`; 3 s apart is copied.
- [ ] **Step 2:** Fail.
- [ ] **Step 3:** Windows: `CopyFileExW` into the temp path with a progress callback that updates the counter, honours `JobControl` (pause blocks, cancel returns `PROGRESS_CANCEL`) and fires `on_block`; then flush, then rename. Prefix long paths with `\\?\`. Apply the tolerance in `should_copy`.
- [ ] **Step 4:** All Task 3, 4 and 9 tests still pass. Commit `feat: native Windows copy`.

### Task 14: Implement or refuse each option

**Files:** Create `crates/domain/src/validate.rs`, `crates/engine/src/joblog.rs`. Modify `copy.rs`, `engine.rs`, `main.rs`, `index.html`.

**Interfaces — Produces:**
- `validate(config: &JobConfig) -> Result<Vec<String>, String>`: `Err` refuses the job, `Ok` carries warnings.

| Option | Decision |
|---|---|
| `--copy-attrs` | Implement (Windows attributes; Unix covered by Task 12) |
| `--set-date` | Implement with `filetime` |
| File logging (`logging.log_file`, `mode`, `fields`) | Implement in `joblog.rs`; open failure aborts the job |
| `--no-cache` | Windows: `COPY_FILE_NO_BUFFERING`; elsewhere `Err` |
| `--copy-security` | Windows: copy chosen DACL/owner/group/SACL with `Get/SetNamedSecurityInfoW`; a privilege failure fails the file. Elsewhere `Err` |
| `--search-threads`, `--file-threads`, `--serialize-io` | Warn when not default; remove from the GUI |

- [ ] **Step 1: Failing tests:** one per row, asserting the effect (hidden attribute present; mtime equals the set date; log lists `a.txt`; ACL entry present) or the `Err`/warning text.
- [ ] **Step 2:** Fail.
- [ ] **Step 3:** Implement row by row, one commit each. Metadata failures count the file as failed.
- [ ] **Step 4:** Pass.

### Task 15: Hooks need consent

**Files:** Modify `engine.rs`, `main.rs`, `args.rs`, `commands.rs`, `index.html`.

**Interfaces — Produces:** `JobConfig.dry_run` suppresses hooks; `profile run --allow-hooks`; `start_job(config_json: String, allow_hooks: bool)`.

- [ ] **Step 1: Failing tests:** `dry_run_runs_no_hooks` (hook would create a marker file); `profile_with_hooks_needs_allow_hooks` (CLI exits non-zero and names the command); GUI `start_job_inner` refuses hooks without `allow_hooks`.
- [ ] **Step 2:** Fail.
- [ ] **Step 3:** The GUI shows the exact command lines in a confirm dialog. Flags typed on the command line (`--pre-command`) are already consent. A failed post hook is reported instead of ignored.
- [ ] **Step 4:** Pass. Commit `fix: hooks require consent`.

### Task 16: GUI input checks

**Files:** Modify `commands.rs`, `index.html`.

**Interfaces — Produces:** `validate_profile_name(name: &str) -> Result<(), String>` (allow letters, digits, space, `-`, `_`, `.`; 1–64 chars; no leading `.`; reject Windows reserved names); `retry_item(seq: u64, state)` replaces the path arguments.

- [ ] **Step 1: Failing tests:** `..\x`, `a/b`, `C:\x`, `CON`, empty are rejected by save, load and delete; `retry_item` with an unknown or non-failed `seq` errors.
- [ ] **Step 2:** Fail.
- [ ] **Step 3:** Call the validator in all three profile commands. `retry_item` looks up paths in the job's history and copies with the job's own options.
- [ ] **Step 4:** Pass. Commit `fix: validate GUI requests`.

### Task 17: Content security policy

**Files:** Create `crates/gui/frontend/main.js`. Modify `index.html`, `tauri.conf.json`, `commands.rs` tests.

- [ ] **Step 1: Failing test** `page_has_no_inline_script`: `index.html` has no `onclick=` and no `<script>` with a body; `csp` in `tauri.conf.json` is not null.
- [ ] **Step 2:** Fails (32 lines with `onclick=`).
- [ ] **Step 3:** Move the script to `main.js`, replace handlers with `addEventListener`, point the `include_str!` tests at `main.js`. Set `csp` to `default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src ipc: http://ipc.localhost`.
- [ ] **Step 4:** Test passes. Run `cargo tauri dev` and click every button: start, pause, resume, cancel, browse, profile new/edit/delete, retry, copy CLI. No CSP errors in the console. Commit `feat: enable content security policy`.

### Task 18: CI on three systems

**Files:** Create `.github/workflows/ci.yml`; add `crates/gui/icons/icon.png` if the Unix build needs it.

- [ ] **Step 1:** Matrix `windows-latest`, `macos-latest`, `ubuntu-latest`: `actions/checkout@v4`, `dtolnay/rust-toolchain@stable`, then `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace --no-fail-fast`. Ubuntu first installs `libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev`.
- [ ] **Step 2:** Fix what clippy and the non-Windows runs report; gate Windows-only tests with `#[cfg(windows)]`.
- [ ] **Step 3:** All three jobs green. Commit.

Set this up right after Task 1 if a GitHub remote exists; Tasks 11 and 12 can only be verified there.

---

## Coverage

| Recommendation | Task |
|---|---|
| Atomic writes | 3 |
| Safe move | 4, 6 |
| Recoverable, bounded purge | 7 |
| SHA-256 verify | 5 |
| Attributes, security, set date, no cache, logging | 14 |
| Case folding on macOS | 11 |
| Unix permissions, symlinks | 12 |
| Data streams, ACLs, native copy | 13, 14 |
| Timestamp tolerance | 13 |
| Worker panics | 8 |
| Cancel, pause, delayed start, polling | 9 |
| One job at a time, destination lock | 10 |
| Unused threading settings | 14 |
| Profile names, retry paths | 16 |
| Content security policy | 17 |
| Hooks, dry run | 15 |
| Commit, CI, fault injection | 1, 18, 2 |

Not planned: more copy parallelism, Windows unbuffered verify reads, `copy_file_range` on Linux. Revisit after Phase 2.
