#!/usr/bin/env bash
# Run the whole test262 conformance suite against swiftforge-js and write a
# dated score.
#
# Why: "conformance" needs a number that a reader can reproduce, and the plan
# forbids a hand-picked subset. So this runs every `.js` file under the
# checkout's `test/` directory and reports what happened to each. Nothing is
# skipped because the engine is expected to fail it, and a suite that is absent
# produces *no* score and exit 2 — a skip is not a pass.
#
# The verdict is the runner's, not this script's: `examples/test262_run.rs`
# loads the Test262-defined bindings and the declared `includes`, supplies
# `print` (`$DONE` lives in `harness/doneprintHandle.js`), runs modules by URL,
# settles the job queue and compares the ending with the file's own
# frontmatter. This script starts one process per file, counts the `RESULT`
# lines and writes the record. It never inspects a test body.
#
# It runs in CI only: the `test262` job in `.github/workflows/ci.yml` clones the
# suite, runs this script and uploads the dated report. The run starts one
# process per test file — about 54 000 — and makes a laptop unusable, so the
# script refuses to start when `CI` is unset. `SF_TEST262_ALLOW_LOCAL=1`
# overrides that on purpose.
#
# Usage:
#   scripts/run-test262.sh [--suite DIR] [--out FILE] [--jobs N]
#
# Environment:
#   SF_TEST262_DIR          the checkout (default /tmp/test262)
#   SF_TEST262_JOBS         parallel processes (default 8)
#   SF_TEST262_ALLOW_LOCAL  set to 1 to run outside CI (not recommended)
#
# Exit codes: 0 every file that should pass passed, 1 at least one failure,
# 2 not CI, or no checkout or no runner (no score written).
#
# The suite is fetched by the CI job. By hand:
#   git clone --depth 1 https://github.com/tc39/test262 /tmp/test262

set -u

ROOT=$(cd "$(dirname "$0")/.." && pwd)
SUITE=${SF_TEST262_DIR:-/tmp/test262}
JOBS=${SF_TEST262_JOBS:-8}
DATE=$(date +%Y-%m-%d)
OUT=""

usage() {
    cat <<'USAGE'
Run every test262 file against swiftforge-js and write a dated score.

  scripts/run-test262.sh [--suite DIR] [--out FILE] [--jobs N]

  SF_TEST262_DIR          the checkout (default /tmp/test262)
  SF_TEST262_JOBS         parallel processes (default 8)
  SF_TEST262_ALLOW_LOCAL  set to 1 to run outside CI (not recommended)

This runs in CI only: it starts one process per test file and makes a laptop
unusable. The job is `test262 conformance run` in .github/workflows/ci.yml.

Exit codes: 0 all pass, 1 at least one failure, 2 not CI, or no checkout or
runner (and then no score is written).

The suite is fetched by the CI job. By hand:
  git clone --depth 1 https://github.com/tc39/test262 /tmp/test262
USAGE
}

while [ $# -gt 0 ]; do
    case "$1" in
        --suite) SUITE=$2; shift 2 ;;
        --suite=*) SUITE=${1#*=}; shift ;;
        --out) OUT=$2; shift 2 ;;
        --out=*) OUT=${1#*=}; shift ;;
        --jobs) JOBS=$2; shift 2 ;;
        --jobs=*) JOBS=${1#*=}; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "unknown argument: $1" >&2; usage >&2; exit 2 ;;
    esac
done
OUT=${OUT:-/tmp/test262-${DATE}.md}

# A local run of this script takes the whole machine down: one process per file,
# tens of thousands of them. It belongs to CI, and this refusal is what keeps it
# there.
if [ -z "${CI:-}" ] && [ "${SF_TEST262_ALLOW_LOCAL:-}" != 1 ]; then
    echo "REFUSED: test262 runs in CI only (it makes a laptop unusable)." >&2
    echo "Run the 'test262 conformance run' job in .github/workflows/ci.yml:" >&2
    echo "  gh workflow run ci.yml --ref $(git -C "$ROOT" rev-parse --abbrev-ref HEAD 2>/dev/null || echo main)" >&2
    echo "To override on purpose: SF_TEST262_ALLOW_LOCAL=1 $0 ..." >&2
    exit 2
fi

if [ ! -d "$SUITE/test" ]; then
    echo "SKIP: no test262 checkout at $SUITE (no test/ directory)." >&2
    echo "No score was written: a suite that did not run is not a pass." >&2
    echo "Fetch it with: git clone --depth 1 https://github.com/tc39/test262 $SUITE" >&2
    exit 2
fi
COMMIT=$(git -C "$SUITE" rev-parse --short HEAD 2>/dev/null || echo unknown)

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

LIST=$(mktemp "${TMPDIR:-/tmp}/test262-list.XXXXXX")
RESULTS=$(mktemp "${TMPDIR:-/tmp}/test262-results.XXXXXX")
trap 'rm -f "$LIST" "$RESULTS"' EXIT

find "$SUITE/test" -type f -name '*.js' ! -name '*_FIXTURE.js' | sort > "$LIST"
TOTAL=$(wc -l < "$LIST" | tr -d ' ')
if [ "$TOTAL" -eq 0 ]; then
    echo "no test files under $SUITE/test; no score written" >&2
    exit 2
fi

echo "running $TOTAL files with $JOBS processes..." >&2

# One process per file, so a hang or an abort is that file's verdict and not
# the run's. `RESULT` is the runner's one-line answer; a process that dies
# without one has still not passed.
run_one() {
    file=$1
    rel=${file#"$SUITE"/}
    answer=$("$RUNNER" "$file" 2>/dev/null | grep '^RESULT' | tail -1)
    if [ -z "$answer" ]; then
        printf '%s\tRESULT\tFAIL\tno result (crash or killed)\n' "$rel"
    else
        printf '%s\t%s\n' "$rel" "$answer"
    fi
}
export -f run_one
export RUNNER SUITE

# Each worker writes its own batch file and the batches are concatenated
# after: parallel writers sharing one pipe interleaved their lines, which is
# how a run lost verdicts and produced lines that were not `RESULT` records.
PARTS=$(mktemp -d "${TMPDIR:-/tmp}/test262-parts.XXXXXX")
# `-a 4`: BSD split's two-letter suffixes run out at 676 batches, and 54 000
# files need more than that at 64 lines a batch.
split -l 64 -a 4 "$LIST" "$PARTS/part."
ls "$PARTS"/part.* | xargs -P "$JOBS" -n 1 bash -c '
    part=$0
    batch_out="$part.out"
    : > "$batch_out"
    while IFS= read -r file; do
        run_one "$file" >> "$batch_out"
    done < "$part"
' 2>/dev/null
cat "$PARTS"/part.*.out > "$RESULTS"
rm -rf "$PARTS"

sum_field() {
    awk -F'\t' -v want="$1" '$2 == "RESULT" && $3 == want { n++ } END { print n + 0 }' "$RESULTS"
}
pass=$(sum_field PASS)
fail=$(sum_field FAIL)
unsupported=$(sum_field UNSUPPORTED)
seen=$((pass + fail + unsupported))

# A file the driver never got an answer for is a gap, not a silence.
sed "s|^$SUITE/||" "$LIST" | sort > "$RESULTS.paths"
comm -23 "$RESULTS.paths" <(cut -f1 "$RESULTS" | sort -u) > "$RESULTS.missing"
# A line whose second field is not RESULT is not a verdict either.
awk -F'\t' '$2 != "RESULT" { print $1 }' "$RESULTS" | sort -u > "$RESULTS.bad"
cat "$RESULTS.bad" >> "$RESULTS.missing"
sort -u -o "$RESULTS.missing" "$RESULTS.missing"
# The raw verdicts stay beside the report, so a reader can regroup them.
cp "$RESULTS" "${OUT%.md}.tsv"
missing=$(wc -l < "$RESULTS.missing" | tr -d ' ')
trap 'rm -f "$LIST" "$RESULTS" "$RESULTS.paths" "$RESULTS.bad" "$RESULTS.missing"' EXIT
pct=$(awk -v p="$pass" -v t="$TOTAL" 'BEGIN { if (t == 0) print "0.0"; else printf "%.1f", 100 * p / t }')

{
    printf '# test262 — %s\n\n' "$DATE"
    printf 'Command: `scripts/run-test262.sh`  \n'
    printf 'Checkout: `%s` at `%s`  \n' "$SUITE" "$COMMIT"
    printf 'Engine: `swiftforge-js`, debug build; one process per file  \n'
    printf 'Modes: one run per file, or two when the file allows both — sloppy then `"use strict";`; `onlyStrict` strict only, `noStrict` sloppy only, `flags: [module]` as a module  \n'
    printf 'Harness: `harness/assert.js` + `harness/sta.js`, then `doneprintHandle.js` for `flags: [async]`, then its own `includes`; `print` feeds `$DONE`  \n'
    printf 'Modules: `./name_FIXTURE.js` resolves to the file next to the test; imports are real files  \n'
    printf 'Timeout: 10 s per file, inside the runner (`RESULT FAIL timeout`)  \n'
    printf '\n| Result | Files |\n|---|---|\n'
    printf '| pass | %d |\n| fail | %d |\n| unsupported (`flags: [raw]`, needs `$262`) | %d |\n' "$pass" "$fail" "$unsupported"
    printf '| counted | %d of %d |\n\n' "$seen" "$TOTAL"
    printf '**Score: %d/%d passed (%s%%)**, gaps: %d, not run: %d.\n\n' "$pass" "$TOTAL" "$pct" "$((fail + unsupported))" "$missing"
    printf 'A file is a pass only when every mode it allows ended the way the file\n'
    printf 'declares: `ok` for a positive test, or the declared error phase and type\n'
    printf 'for a `negative:` one. `unsupported` is not a pass and is not counted as\n'
    printf 'one. A `negative` test whose error text names no constructor passes on its\n'
    printf 'phase alone, because the engine does not name a constructor for every\n'
    printf 'throw; the count below is what that costs.\n\n'

    printf '## By directory\n\n| Directory | Files | Pass |\n|---|---|---|\n'
    awk -F'\t' '
        { split($1, parts, "/"); group = parts[1] "/" parts[2]; total[group]++ }
        $2 == "RESULT" && $3 == "PASS" { ok[group]++ }
        END { for (g in total) printf "| `%s` | %d | %d |\n", g, total[g], ok[g] + 0 }
    ' "$RESULTS" | sort
    printf '\n'

    printf '## Failures by error kind\n\n| Kind | Files |\n|---|---|\n'
    awk -F'\t' '
        $2 == "RESULT" && $3 == "FAIL" {
            d = $4
            if (match(d, /threw: [A-Za-z]+Error/)) k = substr(d, RSTART + 7, RLENGTH - 7)
            else if (d ~ /parse: SyntaxError/) k = "SyntaxError (parse)"
            else if (d ~ /async:/) k = "async / $DONE"
            else if (d ~ /negative/) k = "negative: wrong phase or type"
            else k = "other"
            count[k]++
        }
        END { if (length(count) == 0) print "| (none) | 0 |"; for (k in count) printf "| `%s` | %d |\n", k, count[k] }
    ' "$RESULTS" | sort -t'|' -k3 -rn
    printf '\n'

    printf '## Failures by feature declared\n\n| Feature | Files |\n|---|---|\n'
    awk -F'\t' '
        $2 == "RESULT" && $3 == "FAIL" {
            n = split($4, w, " ")
            for (i = 1; i <= n; i++) if (w[i] ~ /^features=/) {
                split(substr(w[i], 10), f, ",")
                for (j in f) if (f[j] != "") count[f[j]]++
            }
        }
        END { if (length(count) == 0) print "| (none) | 0 |"; for (k in count) printf "| `%s` | %d |\n", k, count[k] }
    ' "$RESULTS" | sort -t'|' -k3 -rn
    printf '\n'

    if [ "$missing" -gt 0 ]; then
        printf '## Not run\n\nThe driver produced no verdict for these files:\n\n```\n'
        cat "$RESULTS.missing"
        printf '```\n\n'
    fi

    printf '## Gaps\n\n'
    printf '```\n'
    awk -F'\t' '$2 == "RESULT" && $3 == "FAIL" { printf "fail\t%s\t%s\n", $1, $4 }
                $2 == "RESULT" && $3 == "UNSUPPORTED" { printf "unsupported\t%s\t%s\n", $1, $4 }' "$RESULTS" | sort
    printf '```\n'
} > "$OUT"

head -n 40 "$OUT"
echo
echo "gaps listed in $OUT"
if [ "$fail" -gt 0 ]; then
    exit 1
fi
exit 0
