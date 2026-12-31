#!/usr/bin/env bash
#
# Format the workspace, then run the same correctness gates used by CI.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

echo "==> Formatting workspace"
cargo fmt --all

echo "==> Checking workspace targets"
cargo check --workspace --all-targets

echo "==> Clippy"
cargo clippy --workspace --all-targets --all-features -- -D warnings

echo "==> Tests"
cargo test --workspace --all-targets

echo "==> Documentation tests"
cargo test --workspace --doc

echo "All Bro workspace checks passed."
