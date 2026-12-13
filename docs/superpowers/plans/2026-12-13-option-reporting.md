# Option Reporting and Legacy Support Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every typed option is reported as `ok`, `warning` or `error`, then the cheap legacy features are implemented.

**Architecture:** A new `crates/cli/src/report.rs` holds one status table keyed by clap argument id. `compat::translate` returns what was typed along with the translated arguments. Refusals that depend on settings live in `videscopy_domain::validate`, so profiles and the GUI share them.

**Tech Stack:** Rust 2024, clap 4 derive, `windows` 0.61, `libc` 0.2.

**Spec:** `docs/superpowers/specs/2026-12-13-option-reporting-design.md`

## Global Constraints

- Line format: status padded to 8 columns (`ok      `, `warning `, `error   `), the spelling typed, ` (--long)` for legacy flags, then `: reason` for warning and error.
- Option lines go to stderr, in the order typed, all before the job starts. `--quiet` hides `ok` only.
- Sources and destination get no line.
- Any `error` line: nothing is copied, exit code non-zero.
- Test first for every change. Linux runs in Docker: `.\docker\test.ps1`. Windows: `cargo test --workspace`. macOS is untested.

## Review Focus

- `/TD` as the last token, or followed by another flag: `error`, not the flag swallowed as a value.
- `/EFH` with `/P` on Linux before Task 8: nothing is copied and nothing is purged.
- A saved profile holding an attribute filter, run on Linux: refused by the engine.
- An absolute Unix path given as a value (`/QP /var/log/x.log`): taken as the value.
- Log field selection with a failed file and no `/UE`: the run still prints the failure and exits non-zero.

---

## Phase 1: reporting

### Task 1: Status table

**Files:** Create `crates/cli/src/report.rs`; modify `crates/cli/src/main.rs` (`mod report;`).

**Interfaces (produces):**
```rust
pub enum Status { Ok, Warning(&'static str), Error(&'static str) }
/// `None` means the table has no entry, which a test forbids.
pub fn status_for(arg_id: &str, windows: bool) -> Option<Status>;
pub fn format_line(status: &Status, typed: &str, long: Option<&str>) -> String;
```

- [ ] **Step 1: Failing tests**
  - `every_option_has_a_status`: for each non-positional argument of `args::Cli::command()` except `destination`, `help`, `version`, `status_for(id, w)` is `Some` for `w` true and false.
  - `speed_options_warn`: `queue_depth`, `search_threads`, `file_threads`, `serialize_io`, `priority`, `check_created`, `check_last_access`, `error_log` and every `log_*` field option are `Warning` on both.
  - `platform_statuses`: `block_size` is `Warning` on Windows, `Ok` elsewhere; `no_cache` is `Ok` on Windows, `Warning` elsewhere; `exclude_hidden`, `include_readonly`, `set_readonly`, `copy_if_attrs_diff`, `copy_security` are `Ok` on Windows and `Error` elsewhere; `copy_attrs` is `Ok` on both; `security_same_skip` and `security_diff_copy` are `Error` on both.
  - `line_format`: `format_line(&Status::Warning("no longer supported, ignored"), "/SC", Some("--queue-depth"))` equals `"warning /SC (--queue-depth): no longer supported, ignored"`.
- [ ] **Step 2:** `cargo test -p videscopy report` → FAIL (module missing).
- [ ] **Step 3:** Implement. `log_file`, `log_overwrite`, `no_log` are `Ok`. `copy_security_*` sub-flags follow `copy_security`. Reasons: warnings "no longer supported, ignored"; attribute errors "not supported on this system; the wrong files would be copied or changed"; security "not supported".
- [ ] **Step 4:** `cargo test -p videscopy report` → PASS. Commit.

### Task 2: Track what was typed, and report it

**Files:** Modify `crates/cli/src/compat.rs`, `crates/cli/src/main.rs`, `crates/cli/src/report.rs`; create `crates/cli/tests/option_report_test.rs`.

**Interfaces:**
```rust
// compat.rs
pub struct Typed { pub token: String, pub long: Option<&'static str>, pub problem: Option<Status> }
pub struct Translated { pub args: Vec<OsString>, pub typed: Vec<Typed> }
pub fn translate(args: &[OsString]) -> Result<Translated, String>;
// report.rs
/// Lines for options given in modern syntax, in typed order.
pub fn modern_lines(matches: &clap::ArgMatches, windows: bool) -> Vec<(Status, String)>;
pub fn legacy_lines(typed: &[compat::Typed], windows: bool) -> Vec<(Status, String)>;
/// Prints to stderr; returns true if any line is an error.
pub fn print(lines: &[(Status, String)], quiet: bool) -> bool;
```

- [ ] **Step 1: Failing unit tests in `compat.rs`** (update the existing ones to `.args`):
  - `/ZZ` → `problem` is `Error("unknown option")`.
  - `/TD` last, and `/TD /P` → `Error("needs a value")`; `/P` still translated.
  - `/EA x` → `Error("FTP is not supported")`, neither token in `args`.
  - `/CNF` → `Warning`, no `--no-log` in `args`.
  - `/QA` → in `typed`, `long` `None`, no problem, nothing added to `args`.
  - `/QP /var/log/x.log` → value kept.
- [ ] **Step 2: Failing integration tests** (`assert_cmd`, temp source holding one file):
  - `no_options_prints_no_option_lines`: stderr has no line starting `ok `, `warning ` or `error `.
  - `good_and_warned_options_are_listed`: `/P /SC 9` → stderr contains `ok      /P (--purge)` then `warning /SC (--queue-depth)`; file copied.
  - `quiet_hides_ok_only`: `-q --verify --queue-depth 9` → the warning, no `ok` line.
  - `unknown_flag_stops_the_job`: `/ZZ /SC 9` → failure, both lines, destination empty.
  - `modern_order_and_spelling`: `-P --verify` → lines `ok      -P` then `ok      --verify`.
- [ ] **Step 3:** `cargo test -p videscopy` → the new tests FAIL.
- [ ] **Step 4:** Implement. A value option's value is missing if there is no next token or it matches a known flag. `main` uses `App::command().try_get_matches_from`, prints lines for `copy`, `profile save` and `profile run`, exits 1 on any error. If clap rejects the arguments, print the legacy errors first, then clap's message. Order modern lines by `ArgMatches::indices_of`, only for `ValueSource::CommandLine`.
- [ ] **Step 5:** `cargo test -p videscopy` → PASS. Commit.

### Task 3: Settings refusals

**Files:** Modify `crates/domain/src/validate.rs`.

- [ ] **Step 1: Failing tests** `#[cfg(not(windows))]`: an exclude-hidden filter, a set-readonly mutation and `attribute_different` each make `validate` return `Err`; `no_system_cache` returns `Ok` with `"ignored setting: bypass system cache"`. All platforms: `queue_depth` other than the default yields `"ignored setting: queue depth"`.
- [ ] **Step 2:** `.\docker\test.ps1` → those tests FAIL.
- [ ] **Step 3:** Implement. In the CLI, `run_copy` must not repeat these warnings for options already reported (set the engine's `validate` warnings aside when typed options are known; GUI and `profile run` keep them).
- [ ] **Step 4:** Docker and `cargo test --workspace` → PASS. Commit. Phase 1 is shippable.

## Phase 2: support

Each task also changes its entry in `status_for` (test first) and drops its entry from `validate`.

### Task 4: `/SZ`
- [ ] Failing test in `engine.rs`: with `serialize_disk_access` and `directory_copy_threads` 8, `fn copy_workers(&ConcurrencyPolicy) -> usize` returns 1; without it, 8.
- [ ] Implement, use it for the worker count, status `Ok`, run tests, commit.

### Task 5: `/PP`
**Files:** Create `crates/fs-adapter/src/priority.rs`; modify `engine.rs`, `fs-adapter/Cargo.toml` (feature `Win32_System_Threading`).
**Produces:** `pub fn set_process_priority(p: &ProcessPriority) -> std::io::Result<()>`.
- [ ] Failing test: setting `BelowNormal` succeeds and `GetPriorityClass` / `getpriority` reads it back (below-normal class; nice 10). Run it in its own test binary so it does not slow other tests.
- [ ] Implement: idle 19, below-normal 10, above-normal -5, high -10, realtime -20 as nice values; matching Windows classes; normal does nothing. The engine calls it unless dry run; on error `warn!("priority not changed: {e}")`. Status `Ok`. Commit.

### Task 6: `/CCD`, `/CLA`
**Files:** `crates/engine/src/compare.rs`.
- [ ] Failing tests with `--copy-if-ts-diff`, set file times with `filetime`: equal last write but different last access copies only when `last_access` is selected; with several fields, "differs" and "newer" hold if any field does, "same" only if all do; a time that cannot be read means copy.
- [ ] Implement: read source and destination metadata when creation or last access is selected; warn once per job if unavailable. Statuses `Ok`. Commit.

### Task 7: Log field selection
**Files:** `crates/engine/src/joblog.rs`, `engine.rs`.
- [ ] Failing tests: no selection → log as today; only `copied_files` + `source_path` → `copied` records with `source`, no `destination`, no `skipped`; `failed` records only with `error_file`; `purged` only with `purged_file_list`; the summary `detail` holds only the selected counts; neither path selected → records keep `source`.
- [ ] Implement. Add the counters the summary needs and the engine lacks (source files, bytes, folders; purged bytes) to the walk and purge stages. Statuses `Ok`. Commit.

### Task 8: Read-only and hidden on Linux and macOS
**Files:** `crates/fs-adapter/src/adapter.rs`, `lib.rs`, `crates/engine/src/compare.rs`, `validate.rs`, `report.rs`.
**Produces:** `pub fn file_attributes(path: &Path, meta: &Metadata) -> u32` (Unix: `0x1` when no owner write bit, `0x2` when the name starts with `.`), used by the walker and by `/FAD`.
- [ ] Failing Unix tests: the two bits; `/EFH` skips a dot file; `/IFR` copies only the unwritable file; `/+R` removes write bits and `/-R` adds owner write; `/+H`, `/EFS` still refused.
- [ ] Implement, statuses `Ok` for the read-only and hidden options and `/FAD`, Docker → PASS. Commit.

### Task 9: README
- [ ] Replace "Ignored and unsupported options" with the three statuses and a table that matches `status_for`; correct the `/CNF` note. Run both suites. Commit.
