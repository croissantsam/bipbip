#!/usr/bin/env bash
# Build and launch the SwiftForge macOS app (Debug).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

# The Xcode target links rust/target/swiftforge/libswiftforge_ffi.a, and no
# build phase rebuilds it. Without this call the app silently linked the last
# engine someone built by hand, which is how a change could compile and never
# reach the app. cargo is incremental, so an unchanged engine costs a check.
echo "==> Building the engine first"
"$ROOT/scripts/build-engine.sh"

xcodebuild \
  -project macos/SwiftForge.xcodeproj \
  -scheme SwiftForge \
  -configuration Debug \
  -derivedDataPath macos/DerivedData \
  build

APP="macos/DerivedData/Build/Products/Debug/SwiftForge.app"
echo "==> Built $APP"

# ADR 0010: production always renders out of process, so the renderer ships
# inside the bundle. Only a debug/test host may request the in-process engine
# with `SF_RENDERER=in-process`; a production Release binary refuses it.
echo "==> Bundling the renderer (swiftforge-renderer)"
# `uname -m` reports arm64; rustc wants aarch64-apple-darwin.
case "$(uname -m)" in
  arm64) TRIPLE="aarch64-apple-darwin" ;;
  x86_64) TRIPLE="x86_64-apple-darwin" ;;
  *) echo "unsupported arch: $(uname -m)" >&2; exit 1 ;;
esac
cargo build --release -p swiftforge-renderer --target "$TRIPLE"
# ADR 0058, D2: the worker's realm runs in a process of its own, which the
# browser owns and keeps after a tab closes.
echo "==> Bundling the worker host (swiftforge-worker-host)"
cargo build --release -p swiftforge-worker-host --target "$TRIPLE"
RESOURCES="$APP/Contents/Resources"
mkdir -p "$RESOURCES"
cp "target/$TRIPLE/release/swiftforge-renderer" "$RESOURCES/swiftforge-renderer"
cp "target/$TRIPLE/release/swiftforge-worker-host" "$RESOURCES/swiftforge-worker-host"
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
# The host gets the renderer's empty entitlement set for the same reason: its
# confinement is meant to be its own seatbelt profile, not the browser's
# authority.
codesign --force --sign - \
  --entitlements "$ROOT/macos/SwiftForgeRenderer.entitlements" \
  "$RESOURCES/swiftforge-worker-host"
codesign --force --sign - \
  --entitlements "$ROOT/macos/SwiftForge.entitlements" \
  "$APP" || echo "warning: ad-hoc re-sign of the app failed"

echo "==> Renderer entitlements (must be empty):"
codesign -d --entitlements - "$RESOURCES/swiftforge-renderer" 2>&1 | sed 's/^/    /'
echo "==> Browser entitlements:"
codesign -d --entitlements - "$APP" 2>&1 | sed 's/^/    /'

if [ "${1:-}" = "--run" ]; then
  # `open` does not pass this shell's environment to the app, so run the
  # binary directly when a test override or renderer path is set.
  if [ -n "${SF_RENDERER:-}" ] || [ -n "${SF_RENDERER_BIN:-}" ]; then
    "$APP/Contents/MacOS/SwiftForge"
  else
    open "$APP"
  fi
fi