# vides-file-copy

**VidesCopy**: a parallel, safety-first file copy tool for the command line and desktop, written in Rust and inspired by Robocopy and its RichCopy cousin.

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust 2024](https://img.shields.io/badge/rust-2024%20edition-orange.svg)](Cargo.toml)

> **Status: early (0.1.0), no releases yet.** Build it from source. It is tested on Windows and Linux; macOS has not been tested. Try `--dry-run` first, and keep a backup of anything you cannot afford to lose.

## Screenshots

The desktop app, shown on Linux.

![Main window after a finished copy: source and destination, totals and a list of copied files](docs/images/main.png)

| Profile paths | Copy method |
|---|---|
| ![New profile dialog with source and destination folders](docs/images/profile-paths.png) | ![New profile dialog with purge, move, verify and dry run switches](docs/images/profile-method.png) |

## Why

Copy tools are easy to write and easy to lose data with. VidesCopy keeps the familiar Robocopy/RichCopy options and is cautious about anything destructive.

- **No half-written files.** Each file is written to a temporary name, then renamed into place.
- **Moves are verified.** `--move` deletes a source file only after its copy passes a hash check and the source is unchanged.
- **Purge is reversible by default.** Removed files go to `.videscopy-trash` in the destination. A purge that would remove more than 50% of it, or that has an empty source, is refused.
- **Overlapping paths are refused,** so a job cannot copy a folder into itself.
- **Destination links are not followed,** so a job does not write outside the folder you named.
- **One job per destination,** enforced with a lock file.
- **Saved profiles cannot run commands silently.** Pre- and post-copy hooks need `--allow-hooks`.

## Features

- Parallel copying, with retries and a live progress bar
- Multiple sources, optionally consolidated into one folder, with a collision policy
- Filters by name pattern, date and attributes
- Optional verification after copying
- Dry runs, log files and saved profiles
- Windows security (ACL), attribute and cache-bypass options
- A desktop app (Tauri) with a live queue, pause, resume and cancel
- Legacy RichCopy flag syntax, translated on the fly

## Build

You need a recent stable [Rust](https://rustup.rs) (developed with 1.98).

```sh
git clone https://github.com/southerncoder/vides-file-copy
cd vides-file-copy
cargo build --release -p videscopy
```

The binary is `target/release/videscopy` (`videscopy.exe` on Windows).

To run the desktop app:

```sh
cargo run --release -p videscopy-gui --features tauri/custom-protocol
```

It needs Tauri's [system prerequisites](https://tauri.app/start/prerequisites/): WebView2 and the MSVC build tools on Windows, WebKitGTK on Linux, Xcode command line tools on macOS.

## Usage

```sh
# See what would happen. Nothing is changed.
videscopy copy ./photos --destination /backup/photos --dry-run

# Copy, then verify every file
videscopy copy ./photos --destination /backup/photos --copy-timestamps --verify

# Copy only what is newer than the destination
videscopy copy ./photos --destination /backup/photos --copy-timestamps --copy-if-src-newer

# Mirror: also remove destination files that are no longer in the source
videscopy copy ./photos --destination /backup/photos --purge --dry-run
```

> **By default every file is copied, overwriting what is there.** Use `--not-exists`, `--copy-if-src-newer`, `--copy-if-size-diff` or `--copy-if-ts-diff` to copy less.

Save options as a profile and run them again:

```sh
videscopy profile save nightly ./photos --destination /backup/photos --copy-timestamps --copy-if-src-newer
videscopy profile run nightly
```

RichCopy-style commands still work, with a deprecation notice:

```sh
videscopy ./photos /backup/photos /P /CT /TD 8
```

Run `videscopy copy --help` for every option. The exit code is non-zero when a job does not fully succeed.

### Platform notes

- `--copy-security` is Windows only and is refused elsewhere. `--no-cache` is Windows only and is ignored elsewhere, with a warning.
- On Linux and macOS, symbolic links are recreated as links. On Windows, links and junctions in a source are skipped.
- On Linux and macOS only the read-only and hidden attributes exist. Read-only means the owner cannot write; hidden means the name starts with a dot. Both work for including and excluding files and folders and for `/FAD`. `/+R` removes every write bit and `/-R` gives the owner write. Hidden cannot be set or cleared. Every other attribute option is refused.
- Permissions are always copied on Linux and macOS, with or without `/CA`.

### Option notes

- Attribute excludes (`/EF*`, `/ED*`) do not protect files that exist only in the destination: `/P` still removes them. To keep them, exclude by name, for example `/FED ".*"` for dot folders or `/FEF ".*"` for dot files. Keep the quotes, or a Unix shell expands the pattern.
- `/SC` sets how many found files may wait to be copied.
- `/SZ` copies one file at a time, whatever `/TD` says.
- `/PP` sets the process priority (`idle`, `below-normal`, `normal`, `above-normal`, `high`, `realtime`, or `0` to `5`). Raising it usually needs privileges. A refused priority gives a warning and the job runs anyway; on Windows, `realtime` without administrator rights runs at `high`.
- Copies keep the source's timestamps only with `/CT`: last write and last access, plus creation on Windows. Linux and macOS cannot set a creation time.
- `/CCD`, `/CLA` and `/CLW` only change what `/TSS`, `/TSD` or `/TSU` compare, and warn without one of them. To compare against the source's times on a later run, copy with `/CT`.
- With `/TSD` or `/TSU`, the last write time counts even when only `/CCD` or `/CLA` is selected, so a changed file is not left stale, and `/TSU` then never replaces a destination written later.
- `/CLA` compares the access times found before the job reads each file. Copying and `/V` read files, which can change those times, so a later run may copy them again.
- Log field options (`/US` `/UD` `/UC` `/UPF` `/UPC` `/UPS` `/UFC` `/UCS` `/USC` `/USS` `/USD` `/UPR` `/UET` `/UE`) need a log file (`/QP`) and warn without one. With none, every file is logged. With any, the log holds only what is selected: copied (`/UC`), purged (`/UPF`) and failed (`/UE`) files, and the chosen counts in the summary; skipped files are left out. `/US` and `/UD` on their own keep every record and only choose which paths it shows. Failures are reported on the console and in the exit code either way.

## Option status

Before a job starts, `copy` and `profile save` print one line to stderr for each option typed, in the order typed:

```text
ok      /P (--purge)
warning /TS (--search-threads): no longer supported, ignored
error   /EA: FTP is not supported
```

| Status | Meaning |
|---|---|
| `ok` | Applied as asked |
| `warning` | Ignored or without effect; the same files are still copied, removed and changed |
| `error` | It would change which files are copied, removed or changed. Nothing is copied and the exit code is non-zero |

`/NE` copies only missing files, so comparison options given with it warn that they have no effect. On Windows, `/CSA` with none of `/CSD`, `/CSG`, `/CSO` or `/CSS` is an error. A switch may be repeated.

Some original flags were never built and are errors that say why: `/+C` `/+I` `/+O` `/-C` `/-I` `/-O` (set or clear attributes), `/IDC` `/IDI` `/IDE` `/IDT` `/IDO` and `/EDC` `/EDI` `/EDE` `/EDT` `/EDO` (folders by attribute), `/PF` (use `profile run <name>`), and `/EA` `/EP` (FTP).

`--quiet` hides the `ok` lines only. An unknown flag is an error. `profile run` takes no copy options; its one option, `--allow-hooks`, prints an `ok` line. It still refuses a saved setting this system cannot apply.

These give a **warning**:

| Legacy flag | Option | When |
|---|---|---|
| `/TS` | `--search-threads` | Always |
| `/TP` | `--file-threads` | Always |
| `/CNF` | none | Always; the log file is written as usual |
| `/FC` | `--block-size` | On Windows |
| `/NC` | `--no-cache` | On Linux and macOS |
| `/PP` | `--priority` | The priority is refused |
| `/CCD` `/CLA` `/CLW` | `--check-created`, `--check-last-access`, `--check-last-write` | Without `/TSS`, `/TSD` or `/TSU` |
| `/US` and the other log fields | `--log-source-path` and the rest | Without `/QP` |

These give an **error**:

| Legacy flag | Option | When |
|---|---|---|
| `/EA` | none (FTP) | Always |
| `/CSSD` `/CDSD` | `--security-same-skip`, `--security-diff-copy` | Always |
| `/CSA` `/CSD` `/CSG` `/CSO` `/CSS` | `--copy-security` and its parts | On Linux and macOS |
| `/IFS` `/IFA` `/IFC` `/IFI` `/IFE` `/IFT` `/IFO` `/IDS` `/IDA` | `--include-system` and the other includes | On Linux and macOS |
| `/EFS` `/EFA` `/EFC` `/EFI` `/EFE` `/EFT` `/EFO` `/EDS` `/EDA` | `--exclude-system` and the other excludes | On Linux and macOS |
| `/+H` `/-H` `/+S` `/-S` `/+A` `/-A` `/+T` `/-T` | `--set-hidden`, `--clear-hidden` and the rest | On Linux and macOS |
| A flag missing its value, or an unknown `/FLAG` | | Always |

Everything else is `ok`. Some combinations are refused after these lines, with a message of their own: on Windows, `/CSA` needs at least one of `/CSD` `/CSG` `/CSO` `/CSS`.

One translation differs from what you might expect: `/T` means wait for the source.

## Project layout

| Crate | Purpose |
|---|---|
| `crates/domain` | Job configuration, policies and validation |
| `crates/fs-adapter` | Directory walking and file copying per platform |
| `crates/engine` | The copy pipeline, comparison, filtering and purge |
| `crates/verify-log` | Hash verification and logging |
| `crates/cli` | The `videscopy` command |
| `crates/gui` | The desktop app |

## Testing

```sh
cargo test --workspace
```

The full Linux checks, including a full-disk test and desktop app tests, run in a locked-down Docker container so they cannot touch your files. On Windows:

```powershell
./docker/test.ps1
```

The CI workflow is manual and currently disabled.

## Contributing

Issues and pull requests are welcome. For anything that changes how files are written or removed, please include a test.

## Author

Created and maintained by [SouthernCoder](https://github.com/southerncoder).

## License

Released under the [MIT License](LICENSE). Copyright © 2026 [SouthernCoder](https://github.com/southerncoder).

VidesCopy is an independent project. It is not affiliated with or endorsed by Microsoft. Robocopy and RichCopy are Microsoft's.
