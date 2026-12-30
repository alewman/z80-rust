#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Is the z80-python this interpreter imports the commit the crate transcribes, unchanged?

The rung scripts run it with the reference's interpreter and stop when it says no: a
comparison with another commit proves nothing about this one. The pin is the one line
``COMMIT=`` of scripts/fetch_z80python.sh. Exit 0 when it is, 2 when it is not.
"""

import re
import subprocess
import sys
from pathlib import Path


def pin() -> str:
    script = Path(__file__).with_name("fetch_z80python.sh").read_text()
    return re.search(r"^COMMIT=(\w+)$", script, re.M)[1]


def problem() -> str | None:
    try:
        import z80_python
    except ImportError:
        return f"{sys.executable} has no z80-python; run scripts/fetch_z80python.sh"
    source = str(Path(z80_python.__file__).parent)

    def git(*arguments: str) -> str | None:
        run = subprocess.run(["git", "-C", source, *arguments], capture_output=True, text=True)
        return None if run.returncode else run.stdout.strip()

    # A copy outside git, such as an installed wheel, cannot say which commit it is.
    tracked = git("ls-files", "--error-unmatch", "__init__.py")
    head = git("rev-parse", "HEAD") if tracked else None
    if head is None or not head.startswith(pin()):
        return f"{source} is at {(head or 'no known commit')[:15]}, not at the pin {pin()}; run scripts/fetch_z80python.sh"
    if git("status", "--porcelain", ".") != "":
        return f"{source} has changes beside the pin {pin()}"
    return None


if __name__ == "__main__":
    reason = problem()
    if reason:
        print(reason, file=sys.stderr)
        sys.exit(2)
