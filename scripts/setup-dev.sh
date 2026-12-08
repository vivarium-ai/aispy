#!/bin/sh
set -eu

SUDO=${SUDO:-}

SCRIPT_DIR=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
ENV_FILE="$HOME/.config/aispy/env.sh"

# Ubuntu development dependencies
$SUDO apt-get update
$SUDO apt-get install -y --no-install-recommends \
  ca-certificates \
  curl \
  git \
  make \
  build-essential \
  clang \
  llvm \
  libclang-dev \
  libelf-dev \
  zlib1g-dev \
  pkg-config \
  linux-tools-common \
  podman \
  ripgrep \
  jq \
  shellcheck

# Install the version-controlled environment configuration.
install -Dm644 "$SCRIPT_DIR/env.sh" "$ENV_FILE"

# shellcheck source=/dev/null
. "$ENV_FILE"

# Rust toolchain
if ! command -v rustup >/dev/null 2>&1; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs |
    sh -s -- -y --no-modify-path
fi

# Refresh PATH after Rust installation.
# shellcheck source=/dev/null
. "$ENV_FILE"

rustup toolchain install nightly
rustup component add rust-src --toolchain nightly

# Rust development utilities
if ! command -v aya-tool >/dev/null 2>&1; then
  cargo install --git https://github.com/aya-rs/aya -- aya-tool
fi

# DuckDB CLI
if ! command -v duckdb >/dev/null 2>&1; then
  curl -fsSL https://install.duckdb.org | sh
fi

# Refresh PATH after DuckDB installation.
# shellcheck source=/dev/null
. "$ENV_FILE"

# eBPF machinery
if ! command -v cargo-binstall >/dev/null 2>&1; then
  cargo install --locked cargo-binstall --version 1.26.2
fi

cargo binstall --no-confirm \
  bpf-linker@0.13.0 \
  bindgen-cli@0.73.2

# Register it once for future interactive Bash sessions.
REGISTRATION=". \"$HOME/.config/aispy/env.sh\""

touch "$HOME/.bashrc"

if ! grep -Fqx "$REGISTRATION" "$HOME/.bashrc"; then
  printf '\n%s\n' "$REGISTRATION" >> "$HOME/.bashrc"
fi

printf '\nDevelopment environment configured.\n'
printf 'Run: . "%s"\n' "$ENV_FILE"
