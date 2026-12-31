#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Every check of this repository in order. A step that fails before the rungs stops it; the
# rungs all run, and one that fails or says NOT RUN makes the ladder red. Exit 0 only when
# every step passed.
#
#   cargo fmt, clippy, test; scripts/test_scripts.py; make_digests.py and gen_access_timing.py
#   with --check; rungs 1, 2, 4, 5, 6, 7 and 8. --zex adds rung 3 for ZEXALL and ZEXDOC (hours);
#   --faults adds scripts/seeded_faults.py (minutes).
#
# env, by default what the fetch scripts leave in external/ (Z80TEST: in the reference):
#   PYTHON (the reference's interpreter), VECTORS (.../v1), Z80TEST (the .tap files)
# and with no default, because nothing here fetches them: FUSE_TESTS, the folder of FUSE's two
#   test files, or EMU_TOOLS_GPL2 (scripts/rung6.sh). Without either, rung 6 is NOT RUN: red.
# Usage: scripts/ladder.sh [--zex] [--faults]
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
ZEX=0 FAULTS=0
for arg in "$@"; do
    case $arg in
        --zex) ZEX=1 ;;
        --faults) FAULTS=1 ;;
        *) echo "usage: scripts/ladder.sh [--zex] [--faults]" >&2; exit 2 ;;
    esac
done
PYTHON=${PYTHON:-"$ROOT/external/z80-python/.venv/bin/python"}
VECTORS=${VECTORS:-"$ROOT/external/z80_test_vectors/v1"}
Z80TEST=${Z80TEST:-"$ROOT/external/z80-python/validation/z80test_data"}
. "$ROOT/scripts/not_run.sh"
cd "$ROOT"

red=()
step() { # NAME COMMAND...
    local name=$1 status=0
    shift
    echo "== $name"
    "$@" || status=$?
    [ "$status" = 0 ] || red+=("$name (exit $status)")
    return "$status"
}
finish() {
    if [ ${#red[@]} = 0 ]; then
        [ "$ZEX" = 1 ] || echo "not asked for: rung 3 (--zex)"
        echo "LADDER GREEN"
        exit 0
    fi
    echo "LADDER RED:$(printf ' %s;' "${red[@]}")"
    exit 1
}

echo "commit $(git rev-parse --short HEAD 2> /dev/null || echo unknown)$([ -z "$(git status --porcelain 2> /dev/null)" ] || echo ' (changed)'), $(rustc --version)"
step "cargo fmt" cargo fmt --check || finish
step "cargo clippy" cargo clippy -q --release --all-targets -- -D warnings || finish
step "cargo test" cargo test -q --release || finish
step "test_scripts.py" python3 -B scripts/test_scripts.py || finish
made_file() { (need_reference "$1" "$PYTHON") && "$PYTHON" -B "scripts/$1" --check; }
step "digests are the reference's" made_file make_digests.py || true
step "access timing is the reference's" made_file gen_access_timing.py || true
step "rung 1" scripts/rung1.sh external/z80-python "$PYTHON" || true
step "rung 2" scripts/rung2.sh "$VECTORS" || true
if [ "$ZEX" = 1 ]; then
    step "rung 3, ZEXALL" scripts/rung3.sh zexall "$PYTHON" || true
    step "rung 3, ZEXDOC" scripts/rung3.sh zexdoc "$PYTHON" || true
fi
step "rung 4" scripts/rung4.sh "$Z80TEST" || true
step "rung 5" scripts/rung5.sh "$PYTHON" || true
step "rung 6" scripts/rung6.sh || true
step "rung 7" scripts/rung7.sh "$PYTHON" || true
step "rung 8" scripts/rung8.sh "$PYTHON" || true
if [ "$FAULTS" = 1 ]; then
    step "seeded faults" python3 -B scripts/seeded_faults.py || true
fi
finish
