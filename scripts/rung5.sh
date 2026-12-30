#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Rung 5: the thirteen interrupt scenarios as manifests, diffed against the reference.
# Usage: scripts/rung5.sh [python]
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
PYTHON=${1:-"$ROOT/external/z80-python/.venv/bin/python"}
. "$ROOT/scripts/not_run.sh"
need_reference "rung 5" "$PYTHON"
found=$(find "$ROOT/conformance/interrupts" -name '*.json' 2> /dev/null | wc -l) || true
[ "$found" = 13 ] || not_run "rung 5" "$found of the thirteen manifests are in conformance/interrupts"
cargo build --release -q --manifest-path "$ROOT/Cargo.toml"
status=0
for manifest in "$ROOT"/conformance/interrupts/*.json "$ROOT"/external/z80-python/examples/conformance/interrupts/*.json; do
    [ -f "$manifest" ] || continue # the reference may be elsewhere
    "$ROOT/target/release/z80-trace" "$manifest" 2>/dev/null \
        | "$PYTHON" -m z80_python.conformance diff "$manifest" - || status=1
done
exit $status
