#!/usr/bin/env bash
# Fetch croissantlabs.com (React 19 + TanStack Start streaming SSR) and all of
# its module chunks, used by the streaming-hydration probe test
# (rust/crates/swiftforge-bench/tests/croissant_render.rs).
#
# The site streams HTML and code-splits aggressively: index-*.js dynamically
# imports route/home chunks listed in its __vite__mapDeps array. We mirror the
# whole graph so the probe runs fully offline.
#
# Usage: scripts/fetch-croissant.sh [DIR]   (default DIR=/tmp/croissant)
set -euo pipefail
DIR="${1:-/tmp/croissant}"
BASE="https://www.croissantlabs.com"
mkdir -p "$DIR/assets"

# 1. The shell HTML (streaming SSR shell with inline $R.tsr / $_TSR setup).
curl -sSL -m 30 -o "$DIR/index.html" "$BASE/"

# 2. The entry chunks referenced directly from the HTML <link modulepreload>.
html_assets=$(grep -oE '/assets/[A-Za-z0-9()._-]+\.(js|css)' "$DIR/index.html" | sort -u)
for a in $html_assets; do
  curl -sSL -m 30 -o "$DIR/$a" "$BASE/$a"
done

# 3. Every chunk the index bundle dynamically imports (__vite__mapDeps).
index_js=$(grep -oE '/assets/index-[A-Za-z0-9_-]+\.js' "$DIR/index.html" | head -1)
chunks=$(grep -oE '"assets/[A-Za-z0-9()._-]+\.js"' "$DIR/$index_js" | tr -d '"' | sort -u)
for c in $chunks; do
  # URL-encode parentheses in route-group names like "(home)".
  enc=$(printf '%s' "$c" | sed 's/(/%28/g; s/)/%29/g')
  curl -sSL -m 30 -o "$DIR/$c" "$BASE/$enc"
done

echo "fetched croissantlabs.com into $DIR ($(find "$DIR" -type f | wc -l | tr -d ' ') files)"