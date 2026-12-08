#!/bin/sh
set -eu

SCRIPT_DIR=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(CDPATH='' cd -- "$SCRIPT_DIR/.." && pwd)
cd "$REPO_ROOT"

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

command -v jq >/dev/null 2>&1 ||
    fail "jq executable missing"

# Create an isolated directory for this test execution.
output="${1:-target/aispy-test}"
mkdir -p "$output"
output="$(cd "$output" && pwd)"

execution_output="$(mktemp -d "$output/run.XXXXXXXX")"

host_output="$execution_output/host"
host_report="$execution_output/workload.json"
verification_report="$execution_output/verification.json"
missing_ebpf_output="$execution_output/missing-ebpf"
missing_ebpf_log="$execution_output/missing-ebpf.log"

printf 'Test artifacts: %s\n' "$execution_output"

# Positive test: host-only observation.
printf '\n=== Host observation ===\n'

{
    sudo ./target/debug/aispy \
        --config tests/fixtures/config/host.toml \
        run \
        --output "$host_output" \
        -- ./target/debug/aispy-test \
            --threads 4 \
            --iterations 100000 \
            --contention 10000 \
            --sleep-count 10 \
            --sleep-ms 50
} > "$host_report" ||
    fail "host observation failed"

cat "$host_report"

pass "host observation completed successfully"

# Verify deterministic workload results.
jq -e '
    .options.threads == 4 and
    .workers_completed == 4 and
    .compute_calls == 4 and
    .contention_count == 40000 and
    .sleep_calls == 40
' "$host_report" >/dev/null ||
    fail "unexpected workload results"

pass "workload results verified"

# Verify independently reported Linux thread identities.
jq -e '
    def valid_tid:
        type == "number" and
        . == floor and
        . > 0 and
        . <= 2147483647;

    (.process_id | valid_tid) and
    (.worker_tids | type == "array") and
    (.worker_tids | length == 4) and
    (.worker_tids | all(.[]; valid_tid)) and
    (.worker_tids | unique | length == 4) and
    (.process_id as $pid |
        .worker_tids | all(.[]; . != $pid))
' "$host_report" >/dev/null ||
    fail "invalid workload thread identities"

pass "workload thread identities verified"

# Verify persisted observation data.
printf '\n=== Observation verification ===\n'

test -s "$host_output/events.parquet" ||
    fail "events.parquet missing or empty"

# Construct verification arguments from independently reported TIDs.
worker_tids="$(jq -er '.worker_tids[]' "$host_report")" ||
    fail "failed to extract workload thread identifiers"

set --

for tid in $worker_tids
do
    set -- "$@" --thread "$tid"
done

./target/debug/aispy verify "$host_output" "$@" \
    > "$verification_report" ||
    fail "observation verification failed"

cat "$verification_report"

jq -e '
    (.events | type == "number") and
    (.events > 0) and
    (.run_id | type == "string") and
    (.run_id | length > 0)
' "$verification_report" >/dev/null ||
    fail "verification report contains no observations or run identifier"

pass "persisted observations verified"

# Verify that every workload worker has scheduler coverage.
jq -e --slurpfile workload "$host_report" '
    (.threads | type == "object") and
    (
        (.threads | keys | sort) ==
        ($workload[0].worker_tids | map(tostring) | sort)
    ) and
    (
        .threads | all(.[];
            .switches_in > 0 and
            .switches_out > 0
        )
    )
' "$verification_report" >/dev/null ||
    fail "incomplete workload thread attribution"

pass "all workload workers have scheduler coverage"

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

printf '\nTest artifacts: %s\n' "$execution_output"
printf 'PASS: all AiSpy integration tests passed\n'
