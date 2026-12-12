#!/usr/bin/env bash
# Run the Web Platform Tests reftest subset against the engine and write a dated
# score.
#
# Why: "CSS conformance" needs a number a reader can reproduce, and the plan
# forbids a hand-picked subset. So this runs every `.html` file of a subset and
# reports what happened to each. A file that is not a reftest is reported as
# unsupported, never as a pass, and a suite that is absent produces *no* score
# and exit 2 — a skip is not a pass.
#
# The verdict is the runner's, not this script's: `wpt_reftest` loads the test
# and its reference through the engine's normal navigation and paint path,
# compares the two frames (with the tolerance the test's own `fuzzy` meta
# declares), and honours `rel="match"` / `rel="mismatch"`. This script starts one
# process per file, counts the `RESULT` lines and writes the record. It never
# inspects a test body.
#
# Usage:
#   scripts/run-wpt.sh [--suite DIR] [--subset NAME] [--out FILE] [--jobs N]
#
# Environment:
#   SF_WPT_DIR     the checkout (default /tmp/wpt)
#   SF_WPT_SUBSET  the directory under the checkout (default css)
#   SF_WPT_JOBS    parallel processes (default 8)
#
# Exit codes: 0 every reftest passed, 1 at least one failure, 2 no checkout or
# no runner (no score written).
#
# The checkout is fetched by hand or by the CI job:
#   git clone --depth 1 --filter=blob:none --sparse \
#       https://github.com/web-platform-tests/wpt /tmp/wpt
#   git -C /tmp/wpt sparse-checkout set css fonts resources common dom \
#       web-animations images media html
#
# Every directory a CSS test names with a root-absolute URL has to be there:
# `/resources/` (the test harness), `/common/` (shared helpers), `/fonts/`
# (Ahem), `/images/`, `/dom/` and `/web-animations/`. A file the checkout does
# not hold makes a test unsupported, not failed.

set -u

ROOT=$(cd "$(dirname "$0")/.." && pwd)
SUITE=${SF_WPT_DIR:-/tmp/wpt}
SUBSET=${SF_WPT_SUBSET:-css}
JOBS=${SF_WPT_JOBS:-8}
DATE=$(date +%Y-%m-%d)
OUT=""

usage() {
    cat <<'USAGE'
Run the WPT reftest subset against the engine and write a dated score.

  scripts/run-wpt.sh [--suite DIR] [--subset NAME] [--out FILE] [--jobs N]

  SF_WPT_DIR     the checkout (default /tmp/wpt)
  SF_WPT_SUBSET  the directory under the checkout (default css)
  SF_WPT_JOBS    parallel processes (default 8)

Exit codes: 0 every reftest passed, 1 at least one failure, 2 no checkout or no
runner (and then no score is written).

The checkout is fetched by hand or by the CI job:
  git clone --depth 1 --filter=blob:none --sparse \
      https://github.com/web-platform-tests/wpt /tmp/wpt
  git -C /tmp/wpt sparse-checkout set css fonts resources common dom \
      web-animations images media html
USAGE
}

while [ $# -gt 0 ]; do
    case "$1" in
        --suite|--root) SUITE=$2; shift 2 ;;
        --suite=*|--root=*) SUITE=${1#*=}; shift ;;
        --subset) SUBSET=$2; shift 2 ;;
        --subset=*) SUBSET=${1#*=}; shift ;;
        --out) OUT=$2; shift 2 ;;
        --out=*) OUT=${1#*=}; shift ;;
        --jobs) JOBS=$2; shift 2 ;;
        --jobs=*) JOBS=${1#*=}; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "unknown argument: $1" >&2; usage >&2; exit 2 ;;
    esac
done
OUT=${OUT:-/tmp/wpt-${SUBSET}-${DATE}.md}

if [ ! -d "$SUITE/$SUBSET" ]; then
    echo "SKIP: no WPT checkout at $SUITE (no $SUBSET directory)." >&2
    echo "No score was written: a suite that did not run is not a pass." >&2
    echo "Fetch it with:" >&2
    echo "  git clone --depth 1 --filter=blob:none --sparse https://github.com/web-platform-tests/wpt $SUITE" >&2
    echo "  git -C $SUITE sparse-checkout set css fonts resources common dom web-animations images media html" >&2
    exit 2
fi
COMMIT=$(git -C "$SUITE" rev-parse --short HEAD 2>/dev/null || echo unknown)

echo "building the runner..." >&2
if ! cargo build --quiet -p swiftforge-wpt --manifest-path "$ROOT/Cargo.toml"; then
    echo "the runner did not build; no score written" >&2
    exit 2
fi
TARGET_DIR=$(cargo metadata --no-deps --format-version 1 \
    --manifest-path "$ROOT/Cargo.toml" \
    | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
RUNNER="$TARGET_DIR/debug/wpt_reftest"
if [ ! -x "$RUNNER" ]; then
    echo "runner binary not found at $RUNNER; no score written" >&2
    exit 2
fi

LIST=$(mktemp "${TMPDIR:-/tmp}/wpt-list.XXXXXX")
RESULTS=$(mktemp "${TMPDIR:-/tmp}/wpt-results.XXXXXX")
trap 'rm -f "$LIST" "$RESULTS"' EXIT

"$RUNNER" --root "$SUITE" --subset "$SUBSET" --list | sort > "$LIST"
TOTAL=$(wc -l < "$LIST" | tr -d ' ')
if [ "$TOTAL" -eq 0 ]; then
    echo "no .html files under $SUITE/$SUBSET; no score written" >&2
    exit 2
fi

echo "running $TOTAL files with $JOBS processes..." >&2

# One process per file, so a hang or an abort is that file's verdict and not the
# run's. A process that dies without a `RESULT` line has still not passed.
run_one() {
    file=$1
    answer=$("$RUNNER" --root "$SUITE" "$file" 2>/dev/null | grep '^RESULT' | tail -1)
    if [ -z "$answer" ]; then
        printf '%s\tRESULT\tFAIL\tno result (crash or killed)\n' "$file"
    else
        printf '%s\n' "$file" | tr -d '\n'
        printf '\t%s\n' "$answer"
    fi
}
export -f run_one
export RUNNER SUITE

# Each worker writes its own batch file and the batches are concatenated after:
# parallel writers sharing one pipe interleave their lines.
PARTS=$(mktemp -d "${TMPDIR:-/tmp}/wpt-parts.XXXXXX")
split -l 32 -a 4 "$LIST" "$PARTS/part."
ls "$PARTS"/part.* | xargs -P "$JOBS" -n 1 bash -c '
    part=$0
    batch_out="$part.out"
    : > "$batch_out"
    while IFS= read -r file; do
        run_one "$file" >> "$batch_out"
    done < "$part"
' 2>/dev/null
cat "$PARTS"/part.*.out > "$RESULTS" 2>/dev/null
rm -rf "$PARTS"

sum_field() {
    awk -F'\t' -v want="$1" '$2 == "RESULT" && $3 == want { n++ } END { print n + 0 }' "$RESULTS"
}
pass=$(sum_field PASS)
fail=$(sum_field FAIL)
unsupported=$(sum_field UNSUPPORTED)

# A file the driver never got an answer for is a gap, not a silence.
cut -f1 "$RESULTS" | sort -u > "$RESULTS.seen"
comm -23 "$LIST" "$RESULTS.seen" > "$RESULTS.missing"
missing=$(wc -l < "$RESULTS.missing" | tr -d ' ')
cp "$RESULTS" "${OUT%.md}.tsv"

# A file with no reftest link is not judged at all; it is not a failed reftest.
not_a_reftest=$(awk -F'\t' '$2 == "RESULT" && $3 == "UNSUPPORTED" && $4 == "no rel=match or rel=mismatch link" { n++ } END { print n + 0 }' "$RESULTS")
waits=$(awk -F'\t' '$2 == "RESULT" && $3 == "UNSUPPORTED" && $4 ~ /reftest-wait/ { n++ } END { print n + 0 }' "$RESULTS")
reftests=$((TOTAL - not_a_reftest))
pct=$(awk -v p="$pass" -v t="$reftests" 'BEGIN { if (t <= 0) print "0.0"; else printf "%.1f", 100 * p / t }')

{
    printf '# WPT reftests — `%s` — %s\n\n' "$SUBSET" "$DATE"
    printf 'Command: `scripts/run-wpt.sh --subset %s`  \n' "$SUBSET"
    printf 'Checkout: `%s` at `%s`  \n' "$SUITE" "$COMMIT"
    printf 'Engine: `swiftforge-page`, debug build; one process per file, %s at a time  \n' "$JOBS"
    printf 'Viewport: 800x600 CSS pixels, the WPT reftest size  \n'
    printf 'Path: the engine'"'"'s own navigation and frame paint — the test and its reference are served from the checkout under `http://wpt.test/`  \n'
    printf 'Tolerance: exact, unless the test declares `<meta name="fuzzy">`  \n'
    printf 'Timeout: 60 s per file, inside the runner (`RESULT FAIL timeout`)  \n'
    printf '\n| Result | Files |\n|---|---|\n'
    printf '| pass | %d |\n| fail | %d |\n| unsupported (not a reftest, `reftest-wait`, outside the checkout) | %d |\n' "$pass" "$fail" "$unsupported"
    printf '| counted | %d of %d |\n| not run | %d |\n\n' "$((pass + fail + unsupported))" "$TOTAL" "$missing"
    printf '**Score: %d/%d reftests passed (%s%%)**, gaps: %d, not run: %d.\n\n' \
        "$pass" "$reftests" "$pct" "$fail" "$missing"
    printf 'A file passes only when every link it declares holds: the picture matches\n'
    printf 'each `rel="match"` reference and differs from each `rel="mismatch"` one.\n'
    printf '`unsupported` is not a pass and is not counted as one. %d files of the\n' "$not_a_reftest"
    printf 'subset declare no reftest link, and %d wait for their own script\n' "$waits"
    printf '(`reftest-wait`), which needs frame pumping this runner does not do.\n\n'

    printf '## By directory\n\n| Directory | Files | Pass |\n|---|---|---|\n'
    awk -F'\t' '
        { n = split($1, parts, "/"); group = parts[1] "/" parts[2]; total[group]++ }
        $2 == "RESULT" && $3 == "PASS" { ok[group]++ }
        END { for (g in total) printf "| `%s` | %d | %d |\n", g, total[g], ok[g] + 0 }
    ' "$RESULTS" | sort
    printf '\n'

    printf '## Failures by first word of the reason\n\n| Reason | Files |\n|---|---|\n'
    awk -F'\t' '
        $2 == "RESULT" && $3 == "FAIL" {
            d = $4
            if (d ~ /^timeout/) k = "timeout"
            else if (d ~ /^the test page did not paint/) k = "the test page did not paint"
            else if (d ~ /^the reference/) k = "the reference did not paint"
            else if (d ~ /^differs from/) k = "picture differs from its reference"
            else if (d ~ /^should differ from/) k = "picture should differ from its reference"
            else k = "other"
            count[k]++
        }
        END { if (length(count) == 0) print "| (none) | 0 |"; for (k in count) printf "| %s | %d |\n", k, count[k] }
    ' "$RESULTS" | sort -t'|' -k3 -rn
    printf '\n'

    if [ "$missing" -gt 0 ]; then
        printf '## Not run\n\nThe runner produced no verdict for these files:\n\n```\n'
        cat "$RESULTS.missing"
        printf '```\n\n'
    fi

    printf '## Gaps\n\n```\n'
    awk -F'\t' '$2 == "RESULT" && $3 != "PASS" { printf "%s\t%s\t%s\n", $3, $1, $4 }' "$RESULTS" | sort
    printf '```\n'
} > "$OUT"

head -n 24 "$OUT"
echo
echo "gaps listed in $OUT"
if [ "$fail" -gt 0 ]; then
    exit 1
fi
exit 0
