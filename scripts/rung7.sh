#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Rung 7: instruction_timing answers as the reference's does, for every form of
# instruction (scripts/timing_reference.py lists them).
# Usage: scripts/rung7.sh [python]
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
PYTHON=${1:-"$ROOT/external/z80-python/.venv/bin/python"}
. "$ROOT/scripts/not_run.sh"
need_reference "rung 7" "$PYTHON"
cargo build --release -q --manifest-path "$ROOT/Cargo.toml"
WORK=$(mktemp -d)
trap 'rm -r "$WORK"' EXIT
"$PYTHON" -I "$ROOT/scripts/timing_reference.py" inputs > "$WORK/inputs"
"$PYTHON" -I "$ROOT/scripts/timing_reference.py" answers < "$WORK/inputs" > "$WORK/reference"
"$ROOT/target/release/z80-timing" < "$WORK/inputs" > "$WORK/port"
[ -s "$WORK/inputs" ] || not_run "rung 7" "the reference listed no forms"
for side in reference port; do
    if [ "$(wc -l < "$WORK/$side")" != "$(wc -l < "$WORK/inputs")" ]; then
        echo "rung 7: the $side did not answer every form" >&2
        exit 1
    fi
done
if cmp -s "$WORK/reference" "$WORK/port"; then
    echo "instruction_timing: $(wc -l < "$WORK/inputs") forms, every answer identical"
else
    diff "$WORK/reference" "$WORK/port" | head -20
    exit 1
fi
