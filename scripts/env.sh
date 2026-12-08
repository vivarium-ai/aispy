#!/bin/sh

# AiSpy development environment.
# Compatible with POSIX sh and Bash.

aispy_prepend_path() {
  [ -d "$1" ] || return 0

  case ":$PATH:" in
    *":$1:"*) ;;
    *) PATH="$1:$PATH" ;;
  esac
}

aispy_prepend_path "${CARGO_HOME:-$HOME/.cargo}/bin"
aispy_prepend_path "$HOME/.duckdb/cli/latest"

export PATH

unset -f aispy_prepend_path
