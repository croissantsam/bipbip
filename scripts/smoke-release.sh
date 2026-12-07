#!/usr/bin/env bash
# Smoke-check the Release binary's fail-closed promise: launched with
# `SF_RENDERER=in-process` and no renderer to spawn, the app must show the load
# error overlay and never parse the document in the shell process.
#
# A script cannot read a launched app's window, so the app writes what the
# surface shows after its first load when `SF_SMOKE` names a file, then quits
# (BrowserViewController.reportSmoke). The page is a local file, so a
# shell-side parse would show up in the report as nodes.
#
# Usage: scripts/smoke-release.sh
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

ARCH="${ARCH:-$(uname -m)}"
case "$ARCH" in
  arm64|x86_64) ;;
  *) echo "unsupported arch: $ARCH" >&2; exit 1 ;;
esac

DERIVED="macos/DerivedData"
APP="$DERIVED/Build/Products/Release/SwiftForge.app"
BIN="$APP/Contents/MacOS/SwiftForge"

WORK="$(mktemp -d "${TMPDIR:-/tmp}/sf-smoke.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT

die() { echo "smoke-release: FAIL — $*" >&2; exit 1; }

echo "==> Building the engine"
"$ROOT/scripts/build-engine.sh"

echo "==> Building the Release app ($ARCH)"
xcodebuild \
  -project macos/SwiftForge.xcodeproj \
  -scheme SwiftForge \
  -configuration Release \
  -derivedDataPath "$DERIVED" \
  ARCHS="$ARCH" ONLY_ACTIVE_ARCH=YES \
  build > "$WORK/build.log" 2>&1 || {
    tail -40 "$WORK/build.log" >&2
    die "the Release build failed (log above)"
  }
[ -x "$BIN" ] || die "no Release binary at $BIN"
# The point is that no renderer can start. The engine also looks in the bundle,
# where build-app.sh copies one, so that copy would make this pass for the
# wrong reason.
rm -f "$APP/Contents/Resources/swiftforge-renderer"

PAGE="$WORK/page.html"
cat > "$PAGE" <<'HTML'
<html><body><h1>in-process</h1></body></html>
HTML
REPORT="$WORK/report.txt"

echo "==> Launching with SF_RENDERER=in-process and no renderer"
SF_RENDERER=in-process SF_HOME="file://$PAGE" SF_SMOKE="$REPORT" \
  "$BIN" > "$WORK/app.log" 2>&1 &
PID=$!

# The app quits itself once it has written the report; bound the wait in case
# the load never settles.
for _ in $(seq 1 300); do
  [ -s "$REPORT" ] && break
  kill -0 "$PID" 2>/dev/null || break
  sleep 0.1
done
[ -s "$REPORT" ] || {
  kill "$PID" 2>/dev/null || true
  cat "$WORK/app.log" >&2
  die "the app wrote no report"
}
wait "$PID" || {
  cat "$WORK/app.log" >&2
  die "the app exited with a failure"
}

echo "==> Surface after the load:"
sed 's/^/    /' "$REPORT"

value() { sed -n "s/^$1=//p" "$REPORT" | head -1; }

[ "$(value overlay)" = "failure" ] ||
  die "the error overlay is not showing (overlay=$(value overlay))"
[ "$(value nodes)" = "0" ] ||
  die "the document was parsed in the shell process ($(value nodes) nodes)"
case "$(value message)" in
  *"Could not load the page"*renderer*) ;;
  *) die "unexpected failure surface: $(value message)" ;;
esac
echo "smoke-release: PASS (the Release binary refuses SF_RENDERER=in-process)"
