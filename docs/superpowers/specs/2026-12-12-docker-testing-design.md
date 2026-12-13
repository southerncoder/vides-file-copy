# Docker testing design

## Intent
Show that videscopy works, above all that it never loses data, without any test
being able to reach real files on the development machine. "Works" means no data
loss first, RichCopy parity second (assumption, to be corrected if wrong).

## Goals
- One command runs the Linux build, clippy and tests in a disposable container.
- Destructive behaviour (purge, verified move, cancel with delete) is tested there.
- The desktop app is exercised end to end.

## Non-goals
- Paid or automatic CI.
- macOS in Docker. It is checked later on the owner's Mac, once the repository
  has a remote to clone from. Until then it stays unverified.
- Windows-only behaviour in Docker (CopyFileExW, ACLs, long paths, share modes).
  Those tests keep running on the host, in temporary folders, as today.

## Constraints
- Nothing from the host is mounted writable. The source is copied into the image.
- Tests run as a non-root user, so permission tests mean something.
- Tests run with `--network none`, without `--privileged`, and without the
  Docker socket. Dependencies are fetched while the image is built.
- `CARGO_TARGET_DIR` is set inside the container, so `.cargo/config.toml`
  (a D:\ path) has no effect. That file is kept out of the build context.

## Approaches
- **Docker (chosen).** Contains everything, already installed. Linux only.
- GitHub CI: all three systems, but costs money. Rejected by the owner.
- Virtual disk: a test volume, not a safety boundary. Not chosen.
- Windows virtual machine: covers Windows safely, heavy to set up. Not chosen.

## Parts
1. `docker/Dockerfile` and `docker/test.ps1`: build, then run clippy and tests.
2. Test additions:
   - A decoy tree beside the destination is unchanged after every purge and move.
   - Symlinks pointing outside the source or destination are not followed into
     deletion.
   - A full disk (small size-limited tmpfs) leaves old destination files intact.
   - A killed copy leaves no partial file under a final name.
   - Random file trees: a move never loses the only copy.
3. Desktop app end to end under a virtual display, using `tauri-driver`.
4. `.github/workflows/ci.yml`: kept, triggered by `workflow_dispatch` only, so it
   never runs by itself even before it is disabled in GitHub.

Any bug these tests find is fixed test first.

## Left to the builder
Base image, user names, test file layout, and the library for random trees.
If part 3 proves unworkable in a container, report it rather than weaken the
constraints above.
