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

- `--no-cache` and `--copy-security` are Windows only and are refused elsewhere.
- On Linux and macOS, symbolic links are recreated as links. On Windows, links and junctions in a source are skipped.
- `/CLA` compares the access times found before the job reads each file. Copying and `/V` read files, which can change those times, so a later run may copy them again.
- Log field options (`/US` `/UD` `/UC` `/UPF` `/UPC` `/UPS` `/UFC` `/UCS` `/USC` `/USS` `/USD` `/UPR` `/UET` `/UE`) need a log file (`/QP`) and warn without one. With none, every file is logged. With any, the log holds only what is selected: copied (`/UC`), purged (`/UPF`) and failed (`/UE`) files, and the chosen counts in the summary; skipped files are left out. `/US` and `/UD` on their own keep every record and only choose which paths it shows. Failures are reported on the console and in the exit code either way.

## Ignored and unsupported options

These are accepted so that old commands keep running, but **have no effect**. The job prints a warning.

| Legacy flag | Option | What happens |
|---|---|---|
| `/TS` | `--search-threads` | Ignored |
| `/TP` | `--file-threads` | Ignored |
| `/FC` | `--block-size` | Ignored on Windows only |

An unrecognised `/FLAG` is skipped with a note.

These are **ignored without a warning on Linux and macOS**:

| Legacy flag | Option | What happens |
|---|---|---|
| `/CA` | `--copy-attrs` | Ignored (Unix permissions are always copied) |
| `/+R` `/-R` `/+H` `/-H` and the rest | `--set-*`, `--clear-*` | Ignored |
| `/FAD` | `--copy-if-attrs-diff` | Never matches, so existing files are not replaced on its account |
| `/EF*`, `/ED*` | `--exclude-hidden` and the other attribute excludes | Nothing is excluded |
| `/IF*`, `/ID*` (attribute forms) | `--include-hidden` and the other attribute includes | Nothing matches, so nothing is copied |

These are **refused** and the job does not start:

| Legacy flag | What is refused |
|---|---|
| `/EA` | FTP |
| `/CSSD`, `/CDSD` | Comparing security settings |
| `/CSA` | Copying security settings, on Linux and macOS |
| `/NC` | Bypassing the system cache, on Linux and macOS |

Two translations differ from what you might expect: `/CNF` turns off the log file, and `/T` means wait for the source.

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
