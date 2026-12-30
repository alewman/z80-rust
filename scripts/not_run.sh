# SPDX-License-Identifier: MIT
# Sourced by the rung scripts. A rung whose inputs are missing says so by name
# and exits 2: it did not pass, and it did not find a difference either.
not_run() { # NAME REASON
    echo "$1: NOT RUN: $2" >&2
    exit 2
}
need_reference() { # NAME PYTHON
    command -v "$2" > /dev/null || not_run "$1" "no $2; run scripts/fetch_z80python.sh"
    local reason
    reason=$("$2" "$(dirname "${BASH_SOURCE[0]}")/check_reference.py" 2>&1) || not_run "$1" "$reason"
}
