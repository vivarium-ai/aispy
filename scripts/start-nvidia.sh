#!/bin/sh
set -eu

SCRIPT_DIR=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(CDPATH='' cd -- "$SCRIPT_DIR/.." && pwd)
cd "$REPO_ROOT"

podman pull ghcr.io/vivarium-ai/aispy-dev:latest

podman run --rm -it \
  --name aispy-cuda \
  --platform linux/amd64 \
  -v "$PWD:/workspaces/aispy" \
  -w /workspaces/aispy \
  ghcr.io/vivarium-ai/aispy-dev:latest \
  bash
