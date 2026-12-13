# Option reporting and legacy support

## Intent

Old RichCopy commands keep being typed. The user must be able to see what became of
every option, and no option may be dropped silently.

## Goals

- Every option typed on the command line, legacy or modern, gets one line: `ok`,
  `warning` or `error`.
- With no options, no option lines appear. The summary line is printed as today.
- Phase 2 adds the legacy features that are cheap to support.

## Non-goals

FTP, security comparison, Windows-only attributes on Linux and macOS, search
threads (`/TS`), per-file copy threads (`/TP`), GUI changes.

## Statuses

| Status | Meaning | Effect |
|---|---|---|
| `ok` | Applied as asked | Job runs |
| `warning` | No longer supported; affects only speed, logging or screen behavior | Job runs without it |
| `error` | Unknown, malformed, or unsupported and would change which files are copied, deleted or modified | Nothing is copied; exit code is non-zero |

All lines are printed before the job starts, so one run shows every problem.

An option that the rest of the command line makes useless is a `warning` with the
reason (time fields without a time comparison, comparisons with `/NE`, log fields
without `/QP`).

```text
ok      /P (--purge)
warning /TS (--search-threads): no longer supported, ignored
error   /EFS (--exclude-system): not supported on Linux; files you meant to leave out would be copied
```

- Lines go to stderr, in the order typed, using the spelling the user typed.
- `--quiet` hides `ok` lines. Warnings and errors always show.

## Phase 1: reporting

| Option | Status |
|---|---|
| `/TS`, `/TP`, `/SZ`, `/PP`, log field options, `/CCD`, `/CLA` | warning |
| `/FC` on Windows | warning |
| `/NC` on Linux and macOS | warning (today it refuses the job) |
| `/CNF` | warning; the log stays on (today it turns the log off) |
| Attribute options (`/IF*`, `/ID*`, `/EF*`, `/ED*`, `/+x`, `/-x`, `/FAD`) on Linux and macOS | error |
| `/CA` on Linux and macOS | ok (permissions are always copied) |
| `/EA`, `/CSSD`, `/CDSD`; `/CSA` options on Linux and macOS | error |
| Unknown `/FLAG`, or a value option with no value | error (today an unknown flag is skipped) |
| Everything else | ok |

Refusals that depend on the settings themselves live in `videscopy_domain::validate`,
so saved profiles and the GUI refuse them too. The per-option lines are produced by
the CLI from one table, and a test fails if an option has no entry.

`profile save` reports the options given to it. `profile run` has no typed options;
the engine's existing warnings and refusals cover it.

## Phase 2: support

Each item moves from warning or error to `ok` as it lands, with tests.

- `/SZ`: copy one file at a time.
- `/PP`: set the process priority. If the system refuses, `warning`.
- `/CCD`, `/CLA`: compare creation and last-access time. If a file system cannot
  report the time, copy the file and warn once.
- Log fields: with none selected, the log is as today. With some selected, it holds
  only those; `/UE` keeps failed files.
- Linux and macOS, read-only (no owner write permission) and hidden (name starts with
  a dot): include, exclude and `/FAD` work for both; `/+R` and `/-R` work; `/+H` and
  `/-H` stay errors because they would rename files.

## Approaches considered

1. Report only: smallest, adds no features.
2. **Report, then add the cheap features (chosen):** two deliverable phases.
3. Also threading options `/TS` and `/TP`: much more work for little speed gain.

## Testing

A failing test first for each status rule and feature; Windows `cargo test
--workspace` and the Docker Linux suite. macOS remains untested.
