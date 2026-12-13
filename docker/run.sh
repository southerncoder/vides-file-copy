#!/bin/sh
# Runs inside the container. Source times are reset so cargo never reuses a
# build of older code from the target volume.
set -eu
find . -type f -exec touch {} +

cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --no-fail-fast --locked
cargo test -p videscopy-engine --test disk_full_test --locked -- --ignored
cargo build -p videscopy-gui --features tauri/custom-protocol --locked
xvfb-run -a python3 docker/e2e.py
