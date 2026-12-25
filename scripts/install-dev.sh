#!/usr/bin/env bash
#
# Build bro from this checkout and expose it through ~/.local/bin.
# The installed command is a symlink to the repository-owned release binary,
# so running this script again after changes refreshes the installed version.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
USER_BIN_DIR="${BRO_USER_BIN_DIR:-$HOME/.local/bin}"
DEV_DIR="$ROOT/.bro/dev"
BINARY="$DEV_DIR/bro"

for tool in cargo rustc git; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "error: required tool not found: $tool" >&2
    echo "Install Rust using https://rustup.rs/ and ensure git is available." >&2
    exit 1
  fi
done

echo "==> Building bro from $ROOT"
mkdir -p "$DEV_DIR"
(
  cd "$ROOT"
  cargo build --release --bin bro
  install -m 755 target/release/bro "$BINARY"
)

echo "==> Installing development command"
mkdir -p "$USER_BIN_DIR"
LINK="$USER_BIN_DIR/bro"
if [ -e "$LINK" ] || [ -L "$LINK" ]; then
  if [ ! -L "$LINK" ] || [ "$(readlink "$LINK")" != "$BINARY" ]; then
    echo "error: refusing to replace an existing command not owned by this checkout: $LINK" >&2
    exit 1
  fi
fi
ln -sfn "$BINARY" "$LINK"

echo
echo "Development installation complete."
echo "  $USER_BIN_DIR/bro -> $BINARY"
case ":$PATH:" in
  *":$USER_BIN_DIR:"*) echo "Run 'bro --help' from any directory." ;;
  *) echo "Add this to your shell configuration if needed:"
     echo "  export PATH=\"$USER_BIN_DIR:\$PATH\"" ;;
esac
