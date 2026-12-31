#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Rung 8: random programs with a request before every boundary, diffed against the reference.
# Usage: scripts/rung8.sh [python] [options of scripts/random_programs.py]
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
PYTHON=${1:-"$ROOT/external/z80-python/.venv/bin/python"}
. "$ROOT/scripts/not_run.sh"
need_reference "rung 8" "$PYTHON"
build
"$PYTHON" -B "$ROOT/scripts/random_programs.py" "$ROOT/target/release/z80-trace" "${@:2}"
