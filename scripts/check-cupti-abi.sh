#!/bin/sh
set -eu

# Compile-time FFI signature check. No GPU or CUPTI shared library required.
CUDA_HOME=${CUDA_HOME:-/usr/local/cuda}
CUPTI_ROOT=${CUPTI_ROOT:-"$CUDA_HOME/extras/CUPTI"}
CC=${CC:-cc}

"$CC" -std=c11 -Wall -Wextra -Werror -fsyntax-only \
  -I"$CUDA_HOME/include" -I"$CUPTI_ROOT/include" -x c - <<'C'
#include <stdint.h>
#include <cupti.h>
#include <cupti_activity.h>

_Static_assert(sizeof(uint32_t) == 4, "u32 ABI mismatch");
static CUptiResult (CUPTIAPI *const version_fn)(uint32_t *) = &cuptiGetVersion;
int main(void) { return version_fn == 0; }
C
