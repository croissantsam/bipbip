#!/bin/sh
# Merge each session worktree branch into main (the current worktree),
# then build. Reports per-branch merge result. Run from repo root.
set -e
cd "$(dirname "$0")/.."
# No session branch is open since 2026-12-11: the ones this list named are
# merged and deleted. Add a branch here when a stream starts.
BRANCHES=""
for b in $BRANCHES; do
  if git rev-parse --verify -q "$b" >/dev/null; then
    ahead=$(git rev-list --count main.."$b" 2>/dev/null || echo 0)
    if [ "$ahead" = "0" ]; then
      echo "== $b: no new commits =="
    else
      echo "== merging $b ($ahead commits ahead) =="
      git -c user.email=agent@swiftforge -c user.name=SwiftForge merge --no-edit "$b" || {
        echo "   MERGE CONFLICT in $b — leaving for manual resolution";
        git merge --abort 2>/dev/null || true;
      }
    fi
  fi
done
echo "== building =="
cargo build --release -p swiftforge-bench 2>&1 | tail -3