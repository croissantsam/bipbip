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
if [ "${1:-}" = "--run" ]; then
  open "$APP"
fi