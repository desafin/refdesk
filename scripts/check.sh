#!/usr/bin/env bash
# Completion gate: formatting, lints, tests. Stops at the first step that fails; within the tests
# every test binary runs, so all the failing tests are listed.
set -euo pipefail

cd "$(dirname "$0")/.."

cargo fmt --all --check
cargo clippy --workspace --all-targets --features embedded -- -D warnings
cargo test --workspace --features embedded --no-fail-fast
