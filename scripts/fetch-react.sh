#!/usr/bin/env bash
# Fetch React 18 UMD builds used by the client-render milestone test
# (rust/crates/swiftforge-bench/tests/react_client_render.rs).
set -euo pipefail
DIR="${1:-/tmp/sfreact}"
mkdir -p "$DIR"
curl -sL https://cdn.jsdelivr.net/npm/react@18.3.1/umd/react.production.min.js -o "$DIR/react.js"
curl -sL https://cdn.jsdelivr.net/npm/react-dom@18.3.1/umd/react-dom.production.min.js -o "$DIR/react-dom.js"
echo "fetched React UMD into $DIR"