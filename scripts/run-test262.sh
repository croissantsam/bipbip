#!/usr/bin/env bash
# Run the whole test262 conformance suite against swiftforge-js and write a
# dated score.
#
# Why: "conformance" needs a number that a reader can reproduce, and the plan
# forbids a hand-picked subset. So this runs every `.js` file under the
# checkout's `test/` directory, one process per file, and reports what happened
# to each. Nothing is skipped because the engine is expected to fail it, and a
# suite that is absent produces *no* score and exit 2 — a skip is not a pass.
#
# Usage:
#   scripts/run-test262.sh [--suite DIR] [--out FILE]
#
# Environment:
#   SF_TEST262_DIR  the checkout (default /tmp/test262)
#
# Exit codes: 0 every file that should pass passed, 1 at least one failure,
# 2 no checkout or no runner was available (no score written).
#
# Fetch the suite once with:
#   git clone --depth 1 https://github.com/tc39/test262 /tmp/test262

set -u

ROOT=$(cd "$(dirname "$0")/.." && pwd)
SUITE=${SF_TEST262_DIR:-/tmp/test262}
DATE=$(date +%Y-%m-%d)
OUT=""

usage() {
    cat <<'USAGE'
Run every test262 file against swiftforge-js and write a dated score.

  scripts/run-test262.sh [--suite DIR] [--out FILE]

  SF_TEST262_DIR   the checkout (default /tmp/test262)

Exit codes: 0 all pass, 1 at least one failure, 2 no checkout or runner
(and then no score is written).

Fetch the suite once with:
  git clone --depth 1 https://github.com/tc39/test262 /tmp/test262
USAGE
}

while [ $# -gt 0 ]; do
    case "$1" in
        --suite) SUITE=$2; shift 2 ;;
        --suite=*) SUITE=${1#*=}; shift ;;
        --out) OUT=$2; shift 2 ;;
        --out=*) OUT=${1#*=}; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "unknown argument: $1" >&2; usage >&2; exit 2 ;;
    esac
done
OUT=${OUT:-/tmp/test262-${DATE}.md}

if [ ! -d "$SUITE/test" ]; then
    echo "SKIP: no test262 checkout at $SUITE (no test/ directory)." >&2
    echo "No score was written: a suite that did not run is not a pass." >&2
    echo "Fetch it with: git clone --depth 1 https://github.com/tc39/test262 $SUITE" >&2
    exit 2
fi

echo "building the runner..." >&2
if ! cargo build --quiet -p swiftforge-js --example test262_run \
        --manifest-path "$ROOT/Cargo.toml"; then
    echo "the runner did not build; no score written" >&2
    exit 2
fi
TARGET_DIR=$(cargo metadata --no-deps --format-version 1 \
    --manifest-path "$ROOT/Cargo.toml" \
    | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
RUNNER="$TARGET_DIR/debug/examples/test262_run"
if [ ! -x "$RUNNER" ]; then
    echo "runner binary not found at $RUNNER; no score written" >&2
    exit 2
fi

# `timeout` is GNU coreutils; macOS ships neither it nor `gtimeout` by default.
# Without one, a hung test stops the run, so the report says which case applied.
TIMEOUT=$(command -v timeout || command -v gtimeout || true)

LIST=$(mktemp "${TMPDIR:-/tmp}/test262-list.XXXXXX")
FAILLIST=$(mktemp "${TMPDIR:-/tmp}/test262-fail.XXXXXX")
trap 'rm -f "$LIST" "$FAILLIST"' EXIT

find "$SUITE/test" -type f -name '*.js' ! -name '*_FIXTURE.js' | sort > "$LIST"
TOTAL=$(wc -l < "$LIST" | tr -d ' ')
if [ "$TOTAL" -eq 0 ]; then
    echo "no test files under $SUITE/test; no score written" >&2
    exit 2
fi

# The frontmatter is the file's own declaration: `flags` and `negative` are
# read here instead of in the runner, so the runner cannot disagree with it.
frontmatter() {
    awk '/\/\*---/{inside=1; next} /---\*\//{if (inside) exit} inside {print}' "$1"
}

pass=0
fail=0
unsupported=0
seen=0

while IFS= read -r file; do
    rel=${file#"$SUITE/"}
    fm=$(frontmatter "$file")
    flags=$(printf '%s\n' "$fm" | sed -n 's/^flags:[[:space:]]*\[\(.*\)\].*/\1/p' | head -1)

    # `raw` needs the $262 harness object and `async` needs $DONE: both are a
    # host the engine does not have, so these are counted apart, never as a
    # pass. A feature list is *not* a reason to skip: the file runs and fails.
    case "$flags" in
        *raw*|*async*)
            unsupported=$((unsupported + 1))
            printf 'unsupported\t%s\tflags=%s\n' "$rel" "$flags" >> "$FAILLIST"
            continue
            ;;
    esac

    module=""
    case "$flags" in *module*) module="--module" ;; esac

    phase=$(printf '%s\n' "$fm" \
        | sed -n 's/^[[:space:]]*phase:[[:space:]]*\([a-z]*\).*/\1/p' | head -1)
    expect_fail=0
    if printf '%s\n' "$fm" | grep -q '^negative:'; then
        expect_fail=1
    fi

    if [ -n "$TIMEOUT" ]; then
        out=$("$TIMEOUT" 20 "$RUNNER" "$file" $module 2>&1)
        code=$?
    else
        out=$("$RUNNER" "$file" $module 2>&1)
        code=$?
    fi

    if [ "$code" -eq 124 ]; then
        fail=$((fail + 1))
        printf 'timeout\t%s\t%s\n' "$rel" "$out" >> "$FAILLIST"
    elif [ "$expect_fail" -eq 1 ]; then
        case "$phase" in
            parse)
                if [ "$code" -eq 2 ]; then pass=$((pass + 1)); else
                    fail=$((fail + 1))
                    printf 'negative-parse-expected\t%s\texit=%s %s\n' "$rel" "$code" "$out" >> "$FAILLIST"
                fi ;;
            *)
                if [ "$code" -eq 3 ]; then pass=$((pass + 1)); else
                    fail=$((fail + 1))
                    printf 'negative-%s-expected\t%s\texit=%s %s\n' "${phase:-runtime}" "$rel" "$code" "$out" >> "$FAILLIST"
                fi ;;
        esac
    else
        if [ "$code" -eq 0 ]; then
            pass=$((pass + 1))
        else
            fail=$((fail + 1))
            printf 'fail\t%s\texit=%s %s\n' "$rel" "$code" "$out" >> "$FAILLIST"
        fi
    fi

    seen=$((seen + 1))
    if [ $((seen % 500)) -eq 0 ]; then
        printf '\r%d/%d files: %d pass, %d fail\n' "$seen" "$TOTAL" "$pass" "$fail" >&2
    fi
done < "$LIST"

pct=$(awk -v p="$pass" -v t="$TOTAL" 'BEGIN { if (t == 0) print "0.0"; else printf "%.1f", 100 * p / t }')
gaps=$((fail + unsupported))

{
    printf '# test262 — %s\n\n' "$DATE"
    printf 'Command: `scripts/run-test262.sh`  \n'
    printf 'Checkout: `%s`  \n' "$SUITE"
    printf 'Engine: `swiftforge-js`, tree-walking interpreter; one run per file, sloppy mode  \n'
    if [ -n "$TIMEOUT" ]; then
        printf 'Timeout: 20 s per file (`%s`)  \n' "$TIMEOUT"
    else
        printf 'Timeout: none — a hung test stops the run  \n'
    fi
    printf '\n| Result | Files |\n|---|---|\n'
    printf '| pass | %d |\n| fail | %d |\n| unsupported (`flags: async`/`raw`) | %d |\n' "$pass" "$fail" "$unsupported"
    printf '| total | %d |\n\n' "$TOTAL"
    printf '**Score: %d/%d passed (%s%%)**, gaps: %d.\n\n' "$pass" "$TOTAL" "$pct" "$gaps"
    printf 'A file is a pass only when the run ended the way the file declares:\n'
    printf '`ok` for a positive test, or the declared error phase for a `negative:`\n'
    printf 'one. `unsupported` is not a pass and is not counted as one.\n\n'
    printf '## Gaps\n\n```\n'
    cat "$FAILLIST"
    printf '```\n'
} > "$OUT"

# The file is the record; the terminal gets the summary and the first gaps.
head -n 40 "$OUT" | grep -v '^```$'
echo
echo "gaps listed in $OUT"
if [ "$fail" -gt 0 ]; then
    exit 1
fi
exit 0
