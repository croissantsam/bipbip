#!/usr/bin/env bash
# Build and launch the SwiftForge macOS app (Debug).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

xcodebuild \
  -project macos/SwiftForge.xcodeproj \
  -scheme SwiftForge \
  -configuration Debug \
  -derivedDataPath macos/DerivedData \
  build

APP="macos/DerivedData/Build/Products/Debug/SwiftForge.app"
echo "==> Built $APP"

# ADR 0010: the renderer runs out of process, so it ships inside the bundle.
# `SF_RENDERER=1` selects it at runtime; without the flag the shell keeps using
# the in-process engine.
echo "==> Bundling the renderer (swiftforge-renderer)"
# `uname -m` reports arm64; rustc wants aarch64-apple-darwin.
case "$(uname -m)" in
  arm64) TRIPLE="aarch64-apple-darwin" ;;
  x86_64) TRIPLE="x86_64-apple-darwin" ;;
  *) echo "unsupported arch: $(uname -m)" >&2; exit 1 ;;
esac
cargo build --release -p swiftforge-renderer --target "$TRIPLE"
RESOURCES="$APP/Contents/Resources"
mkdir -p "$RESOURCES"
cp "target/$TRIPLE/release/swiftforge-renderer" "$RESOURCES/swiftforge-renderer"
# Adding a file invalidates the app's signature; re-sign ad-hoc so the local
# build still launches. Distribution signing is a separate concern.
#
# ADR 0010, D6: the two processes are signed with different entitlements. The
# browser keeps the network; the renderer is signed with an empty entitlement
# set (its confinement is the seatbelt profile). Signing the renderer with the
# app's entitlements would hand a compromised renderer the browser's authority
# on any future hardened-runtime build.
codesign --force --sign - \
  --entitlements "$ROOT/macos/SwiftForgeRenderer.entitlements" \
  "$RESOURCES/swiftforge-renderer"
codesign --force --sign - \
  --entitlements "$ROOT/macos/SwiftForge.entitlements" \
  "$APP" || echo "warning: ad-hoc re-sign of the app failed"

echo "==> Renderer entitlements (must be empty):"
codesign -d --entitlements - "$RESOURCES/swiftforge-renderer" 2>&1 | sed 's/^/    /'
echo "==> Browser entitlements:"
codesign -d --entitlements - "$APP" 2>&1 | sed 's/^/    /'

if [ "${1:-}" = "--run" ]; then
  if [ "${SF_RENDERER:-0}" = "1" ]; then
    # `open` does not pass this shell's environment to the app, so run the
    # binary directly when the out-of-process engine is requested.
    SF_RENDERER=1 "$APP/Contents/MacOS/SwiftForge"
  else
    open "$APP"
  fi
fi