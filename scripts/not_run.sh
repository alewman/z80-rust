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
# The rungs run what is in target/release. The caller's CARGO_TARGET_DIR or CARGO_BUILD_TARGET
# would send the build elsewhere and leave an old program there to be judged.
build() {
    (unset CARGO_BUILD_TARGET && cargo build --release -q --manifest-path "$ROOT/Cargo.toml" --target-dir "$ROOT/target")
}
