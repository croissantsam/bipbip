#!/bin/sh
# Run the full official Speedometer 3.1 suite through the engine and capture
# a concise PASS/FAIL + score summary. Honest: no fabricated numbers.
cd "$(dirname "$0")/.."
OUT="${1:-artifacts/speedometer/full-run.txt}"
mkdir -p "$(dirname "$OUT")"
cargo test -p swiftforge-bench --test speedometer_full -- --nocapture 2>&1 | \
  grep -E "OK|FAIL|starting|SCORE|failed|geomean|non-disabled|test result" | \
  tee "$OUT"