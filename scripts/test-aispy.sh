#!/bin/sh
set -eu

SCRIPT_DIR=$(CDPATH='' cd -- "$(dirname "$0")" && pwd)
REPO_ROOT=$(CDPATH='' cd -- "$SCRIPT_DIR/.." && pwd)
cd "$REPO_ROOT"

output="${1:-target/aispy-test}"
mkdir -p "$output"
output="$(cd "$output" && pwd)"

host_output="$output/host"
missing_ebpf_output="$output/missing-ebpf"
missing_ebpf_log="$output/missing-ebpf.log"

fail() {
    printf 'FAIL: %s\n' "$*" >&2
    exit 1
}

pass() {
    printf 'PASS: %s\n' "$*"
}

# Verify required executables exist.
test -x target/debug/aispy ||
    fail "aispy executable missing"

test -x target/debug/aispy-test ||
    fail "aispy-test executable missing"

# Remove artifacts from previous test executions.
sudo rm -rf -- "$host_output" "$missing_ebpf_output"
rm -f -- "$missing_ebpf_log"

# Positive test: host-only observation.
printf '\n=== Host observation ===\n'

sudo ./target/debug/aispy \
    --config tests/fixtures/config/host.toml \
    run \
    --output "$host_output" \
    -- ./target/debug/aispy-test \
        --threads 4 \
        --iterations 100000 \
        --contention 10000 \
        --sleep-count 10 \
        --sleep-ms 50 ||
    fail "host observation failed"

pass "host observation completed successfully"

test -s "$host_output/events.parquet" ||
    fail "events.parquet missing or empty"

pass "events.parquet exists and is nonempty"

# Negative test: required eBPF object is missing.
printf '\n=== Required collector failure ===\n'

if {
    sudo ./target/debug/aispy \
        --config tests/fixtures/config/missing-ebpf.toml \
        run \
        --output "$missing_ebpf_output" \
        -- ./target/debug/aispy-test
} > "$missing_ebpf_log" 2>&1
then
    fail "missing required eBPF object was accepted"
fi

cat "$missing_ebpf_log"

grep -Fq "required eBPF collector unavailable" "$missing_ebpf_log" ||
    fail "expected collector failure diagnostic missing"

pass "required collector failure reported"

test ! -e "$missing_ebpf_output" ||
    fail "unexpected run artifacts created"

pass "no run artifacts created"

printf '\nPASS: all AiSpy integration tests passed\n'
