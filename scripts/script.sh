#!/usr/bin/env bash
#
# Run the same quality gates used by GitHub Actions for every workspace member.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

echo "==> Formatting"
cargo fmt --all -- --check

echo "==> Checking workspace targets"
cargo check --workspace --all-targets

echo "==> Clippy"
cargo clippy --workspace --all-targets --all-features -- -D warnings

echo "==> Tests"
cargo test --workspace --all-targets

echo "==> Documentation tests"
cargo test --workspace --doc

echo "All Bro workspace checks passed."
