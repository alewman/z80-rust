#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Rung 2: all 1,604 SingleStepTests files, registers + RAM + ports + T-states.
# Usage: scripts/rung2.sh [corpus v1 directory]
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
CORPUS=${1:-"$ROOT/external/z80_test_vectors/v1"}
. "$ROOT/scripts/not_run.sh"
[ -d "$CORPUS" ] || not_run "rung 2" "no $CORPUS; run scripts/fetch_test_vectors.sh"
cargo build --release -q --manifest-path "$ROOT/Cargo.toml"
output=$("$ROOT/target/release/z80-vectors" "$CORPUS") || {
    status=$?
    echo "$output"
    exit "$status"
}
echo "$output"
# A part of the corpus has no failures either.
if ! grep -qx "TOTAL: 1604000 passed, 0 failed, 0 not implemented / 1604000 cases" <<< "$output"; then
    echo "rung 2: that is not the whole corpus of 1,604,000 cases" >&2
    exit 1
fi
