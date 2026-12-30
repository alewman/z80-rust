#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Rung 3: ZEXALL (and ZEXDOC) diffed in lockstep against the reference.
#
# Place zexall.com / zexdoc.com in conformance/zex/ first. PyPy is 5-15x
# faster than CPython for the reference side.
#
# The reference side runs at a few tens of thousands of records per second
# and ZEXALL is billions of records, so by default the run is split into
# segments: z80-trace writes a checkpoint manifest every SEGMENT records
# (full memory image plus every CpuState field), and JOBS segments are diffed
# in parallel. Every segment starts from the state the previous one ended
# in, so the concatenation of the segment diffs is the diff of the whole run
# and a divergence anywhere is reported by the segment holding it.
# JOBS=1 SEGMENT=0 runs the single unsegmented pipe instead.
#
# Usage: scripts/rung3.sh [zexall|zexdoc] [python]
#   env: JOBS (default: nproc), SEGMENT (records per segment, default 50000000)
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
PROGRAM=${1:-zexall}
PYTHON=${2:-"$ROOT/external/z80-python/.venv/bin/python"}
JOBS=${JOBS:-$(nproc)}
SEGMENT=${SEGMENT:-50000000}
. "$ROOT/scripts/not_run.sh"
need_reference "rung 3" "$PYTHON"
case $PROGRAM in # as conformance/README.md gives them
    zexall) SHA256=6e2da55147a04f28d303d5da6a1e6b771557ac244653590a0f24a2d39c8537e8 ;;
    zexdoc) SHA256=34923a7ed82285d3038b2d54bd64899e12173eebb61f9d07b4fc72e78af2ae8f ;;
    *) echo "usage: scripts/rung3.sh [zexall|zexdoc] [python]" >&2; exit 2 ;;
esac
echo "$SHA256  $ROOT/conformance/zex/$PROGRAM.com" | sha256sum -c --status 2> /dev/null \
    || not_run "rung 3" "conformance/zex/$PROGRAM.com is missing or another file; see conformance/README.md"
cargo build --release -q --manifest-path "$ROOT/Cargo.toml"
TRACE="$ROOT/target/release/z80-trace"
manifest="$ROOT/conformance/zex/$PROGRAM.json"

if [ "$SEGMENT" = 0 ]; then
    "$TRACE" "$manifest" | "$PYTHON" -m z80_python.conformance diff "$manifest" -
    exit
fi

DIR="$ROOT/external/checkpoints/$PROGRAM"
if [ -d "$DIR" ]; then rm -r -- "$DIR"; fi
mkdir -p "$DIR"
echo "writing checkpoints every $SEGMENT records into $DIR"
"$TRACE" "$manifest" --no-trace --checkpoint-every "$SEGMENT" --checkpoint-dir "$DIR" 2>&1 \
    | tee "$DIR/run.log"
if ! grep -q "stopped on cpm_exit" "$DIR/run.log"; then
    echo "$PROGRAM: did not run to its end" >&2
    exit 1
fi

echo "diffing $(ls "$DIR"/*.json | wc -l) segments, $JOBS at a time"
export TRACE PYTHON
# pipefail: a trace program that crashes after its last record has not passed either.
ls "$DIR"/*.json | sort | xargs -P "$JOBS" -I{} bash -o pipefail -c \
    '"$TRACE" "{}" 2>/dev/null | "$PYTHON" -m z80_python.conformance diff "{}" - > "{}.result" 2>&1; echo $? > "{}.status"'

status=0
for segment in "$DIR"/*.json; do
    cat "$segment.result" || true
    [ "$(cat "$segment.status")" = 0 ] || status=1
done
if [ $status = 0 ]; then
    echo "$PROGRAM: every segment identical"
else
    echo "$PROGRAM: DIVERGENCE (see above)"
fi
exit $status
