#!/bin/sh
set -eu

SCRIPT_DIR=$(CDPATH='' cd -- "$(dirname "$0")" && pwd)
REPO_ROOT=$(CDPATH='' cd -- "$SCRIPT_DIR/.." && pwd)
cd "$REPO_ROOT"

output="${1:-target/observation-smoke-run}"
mkdir -p "$output"
output="$(cd "$output" && pwd)"
rm -f "$output/events.parquet"

./target/debug/aispy run \
    --output target/aispy-test-run \
    -- ./target/debug/aispy-test \
        --threads 4 \
        --iterations 100000 \
        --contention 10000 \
        --sleep-count 10 \
        --sleep-ms 50

test -s "$output/events.parquet" || {
  echo 'FAIL: events.parquet missing or empty' >&2
  exit 1
}

echo "PASS: $output/events.parquet"
