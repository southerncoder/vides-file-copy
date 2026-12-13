#!/bin/sh
# Runs inside the container. Source times are reset so cargo never reuses a
# build of older code from the target volume.
set -eu
find . -type f -exec touch {} +

cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --no-fail-fast --locked
cargo test -p videcopy-engine --test disk_full_test --locked -- --ignored
