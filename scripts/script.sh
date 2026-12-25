#!/usr/bin/env bash
#
# Run the same local quality gates used by GitHub Actions.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

echo "==> Formatting"
cargo fmt --all -- --check

echo "==> Checking all targets"
cargo check --all-targets

echo "==> Clippy"
cargo clippy --all-targets --all-features -- -D warnings

echo "==> Tests"
cargo test --all-targets

echo "All bro checks passed."
