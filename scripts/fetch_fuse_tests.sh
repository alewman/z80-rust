#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Fetch FUSE 1.6.0's Z80 core test set (z80/tests/tests.in and tests.expected,
# GPL-2.0), the same pinned tarball z80-python's scripts/fetch_fuse_tests.py uses.
set -euo pipefail
URL="https://sourceforge.net/projects/fuse-emulator/files/fuse/1.6.0/fuse-1.6.0.tar.gz/download"
SHA256=3a8fedf2ffe947c571561bac55a59adad4c59338f74e449b7e7a67d9ca047096
DEST=${1:-"$(dirname "$0")/../external/fuse_tests"}
if [ -s "$DEST/tests.in" ] && [ -s "$DEST/tests.expected" ]; then
    echo "FUSE tests already in $DEST"
    exit 0
fi
mkdir -p "$DEST"
# Unpacked aside and moved in whole, so that a stopped fetch is not taken for a done one.
work=$(mktemp -d "$DEST/.fetch.XXXXXX")
trap 'rm -r -- "$work"' EXIT
archive="$work/fuse-1.6.0.tar.gz"
curl -sSL --max-time 300 -o "$archive" "$URL"
echo "$SHA256  $archive" | sha256sum -c - >/dev/null
tar -xzf "$archive" -C "$work" --strip-components=3 fuse-1.6.0/z80/tests/tests.in fuse-1.6.0/z80/tests/tests.expected
tar -xzf "$archive" -C "$work" --strip-components=1 fuse-1.6.0/COPYING
mv "$work/COPYING" "$work/tests.in" "$work/tests.expected" "$DEST/"
echo "Fetched FUSE 1.6.0 z80/tests into $DEST"
