#!/usr/bin/env bash
#
# Remove only the bro development symlink owned by this checkout and its
# repository-local build binary. User data and unrelated bro installations
# are left untouched.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
USER_BIN_DIR="${BRO_USER_BIN_DIR:-$HOME/.local/bin}"
DEV_DIR="$ROOT/.bro/dev"
LINK="$USER_BIN_DIR/bro"
BINARY="$DEV_DIR/bro"

resolve() {
  readlink -f "$1" 2>/dev/null || printf '%s' "$1"
}

echo "==> Removing development command"
if [ -L "$LINK" ]; then
  TARGET="$(resolve "$LINK")"
  case "$TARGET" in
    "$DEV_DIR/"*)
      rm "$LINK"
      echo "  removed $LINK -> $TARGET"
      ;;
    *)
      echo "  skipped $LINK (not owned by this checkout: $TARGET)"
      ;;
  esac
elif [ -e "$LINK" ]; then
  echo "  skipped $LINK (not a symlink; leaving it untouched)"
fi

if [ -f "$BINARY" ]; then
  rm "$BINARY"
  echo "  removed $BINARY"
fi
rmdir "$DEV_DIR" 2>/dev/null || true
rmdir "$ROOT/.bro" 2>/dev/null || true

echo
echo "Development uninstall complete. Cargo's target directory and user data were left untouched."
