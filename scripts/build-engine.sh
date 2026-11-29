#!/usr/bin/env bash
# Build the Rust engine as a static library for the macOS shell and regenerate
# the C header consumed by Swift. Outputs land in rust/target/swiftforge/.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

ARCH="${ARCH:-$(uname -m)}"
case "$ARCH" in
  arm64|x86_64) ;;
  *) echo "unsupported arch: $ARCH" >&2; exit 1 ;;
esac

TARGET="aarch64-apple-darwin"
[ "$ARCH" = "x86_64" ] && TARGET="x86_64-apple-darwin"

PROFILE="${PROFILE:-release}"
OUT_DIR="rust/target/swiftforge"
mkdir -p "$OUT_DIR"

echo "==> Building swiftforge-ffi ($TARGET, $PROFILE)"
cargo build --release -p swiftforge-ffi --target "$TARGET"

LIB="target/$TARGET/$PROFILE/libswiftforge_ffi.a"
cp "$LIB" "$OUT_DIR/libswiftforge_ffi.a"

echo "==> Generating C header"
if command -v cbindgen >/dev/null 2>&1; then
  cbindgen rust/crates/swiftforge-ffi \
    --config rust/crates/swiftforge-ffi/cbindgen.toml \
    --output "$OUT_DIR/swiftforge_ffi.h"
else
  echo "cbindgen not found; installing..."
  cargo install cbindgen --locked
  cbindgen rust/crates/swiftforge-ffi \
    --config rust/crates/swiftforge-ffi/cbindgen.toml \
    --output "$OUT_DIR/swiftforge_ffi.h"
fi

echo "==> Done. Static lib + header in $OUT_DIR"