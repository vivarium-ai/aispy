#!/bin/sh
set -eu

SCRIPT_DIR=$(CDPATH='' cd -- "$(dirname "$0")" && pwd)
REPO_ROOT=$(CDPATH='' cd -- "$SCRIPT_DIR/.." && pwd)
cd "$REPO_ROOT"

podman pull docker.io/nvidia/cuda:13.0.0-devel-ubuntu24.04

podman run --rm -it \
  --name aispy-cuda \
  --platform linux/amd64 \
  -v "$PWD:/workspaces/aispy" \
  -w /workspaces/aispy \
  docker.io/nvidia/cuda:13.0.0-devel-ubuntu24.04 \
  bash
