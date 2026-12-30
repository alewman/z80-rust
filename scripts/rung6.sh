#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Rung 6: FUSE 1.6.0's Z80 core test set, 1,356 emulator-derived cases with
# six strict expected divergences (see z80-python's tests/test_fuse_suite.py).
#
# The two data files are GPL-2.0, so this repository neither keeps nor fetches them. They are
# read from the folder given, else from $FUSE_TESTS, else from the fuse-tests tool of the
# emu-tools-gpl2 checkout $EMU_TOOLS_GPL2 names.
# Usage: scripts/rung6.sh [directory holding tests.in and tests.expected]
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
DIR=${1:-${FUSE_TESTS:-${EMU_TOOLS_GPL2:+$EMU_TOOLS_GPL2/tools/fuse-tests/build}}}
. "$ROOT/scripts/not_run.sh"
[ -n "$DIR" ] || not_run "rung 6" "name the folder of FUSE's tests.in and tests.expected in FUSE_TESTS"
for name in tests.in tests.expected; do
    [ -s "$DIR/$name" ] || not_run "rung 6" "no $DIR/$name; FUSE_TESTS names the folder of FUSE's two files"
done
cargo build --release -q --manifest-path "$ROOT/Cargo.toml"
exec "$ROOT/target/release/z80-fuse" "$DIR"
