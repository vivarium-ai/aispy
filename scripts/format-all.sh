#!/bin/sh
set -eu

SCRIPT_DIR=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(CDPATH='' cd -- "$SCRIPT_DIR/.." && pwd)
cd "$REPO_ROOT"

# Format the root workspace.
cargo fmt --all "$@"

# Format the standalone eBPF project.
cargo fmt --manifest-path ebpf/Cargo.toml "$@"
