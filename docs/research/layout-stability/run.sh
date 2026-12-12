#!/usr/bin/env bash
# Reproduces the tables of docs/research/layout-stability.md (spike #178).
# Run from the repository root. Needs git, python3 and the test repositories:
#   cargo run --release -p atlas-testrepos -- fetch tokio django excalidraw --history 4000
# with ATLAS_TEST_REPOS set to the folder they were fetched to.
set -euo pipefail

repos="${ATLAS_TEST_REPOS:?set ATLAS_TEST_REPOS to the test repository folder}"
out="${1:-target/layout-stability}"
mkdir -p "$out"
cargo build --release -p atlas-layout --example replay_rules --example live_change
bin=target/release/examples

for r in tokio django excalidraw; do
  for n in 500 2000; do
    python3 -I docs/research/layout-stability/git_history.py "$repos/$r" --commits "$n" > "$out/$r-$n.txt"
  done
done

"$bin/replay_rules" --synthetic --rule3 sdd,nudge,hold --slack 112,125,150 --twice > "$out/synthetic-500.md"
for s in 2 3 4 5; do
  "$bin/replay_rules" --synthetic --seed "$s" --rules sdd,annex,hybrid:1 --rule3 sdd,hold > "$out/synthetic-500-seed$s.md"
done
"$bin/replay_rules" --synthetic --commits 2000 --rule3 sdd,hold --slack 112,125,150 > "$out/synthetic-2000.md"
for r in tokio django excalidraw; do
  "$bin/replay_rules" --history "$out/$r-500.txt" --rule3 sdd,nudge,hold --slack 112,125,150 --twice > "$out/$r-500.md"
  "$bin/replay_rules" --history "$out/$r-2000.txt" --rule3 sdd,hold --slack 112,125,150 > "$out/$r-2000.md"
done
for g in sdd push parent annex hybrid:1; do
  echo "== $g"
  "$bin/live_change" --growth "$g"
done > "$out/live_change.txt"
