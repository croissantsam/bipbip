#!/usr/bin/env bash
# Build the engine, then build and run the macOS app.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
"$ROOT/scripts/build-engine.sh"
"$ROOT/scripts/build-app.sh" --run