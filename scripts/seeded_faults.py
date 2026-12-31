#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""A gate that cannot fail proves nothing: put one fault at a time into a copy of the crate
and see whether ``cargo test`` alone, with nothing fetched, catches it.

    scripts/seeded_faults.py                       # the faults named below
    scripts/seeded_faults.py --only ei-no-delay    # one of them (or several)
    scripts/seeded_faults.py --random 200 --seed 1 # one-token changes drawn from src/*.rs

First the unchanged copy, and one with only a comment added, must pass, or nothing is judged.
Then each fault is one of:

    caught      the tests ran to the end and a test, which is named, failed
    MISSED      every test passed
    BREAKS      it does not compile, so it says nothing about the tests
    NOT JUDGED  the tests hung, were killed or ended without naming a failure

Exit 0 only when nothing was MISSED or NOT JUDGED and at least one fault was caught (and,
for the named faults, nothing BREAKS). The generated ``access_timing.rs`` is left out of
the draw, since it would be a quarter of it; ``--file access_timing.rs`` draws from it.
"""

from __future__ import annotations

import argparse
import collections
import os
import queue
import random
import re
import resource
import shutil
import signal
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SOURCES = ("src", "tests", "conformance", "Cargo.toml", "Cargo.lock")
# cargo's own defaults: a faster build of the same code, whatever [profile.release] says.
PROFILE = {"CARGO_PROFILE_RELEASE_LTO": "false", "CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16",
           "CARGO_PROFILE_RELEASE_DEBUG": "0"}  # fmt: skip

# name: (file, exact text, which must occur once, replacement)
FAULTS = {
    "ei-no-delay": (
        "control.rs",
        "self.ei_delay = if enabled { 1 } else { 0 };",
        "self.ei_delay = 0;",
    ),
    "int-after-ld-a-i-keeps-pv": ("core.rs", "            self.f.set_pv(0);\n", ""),
    "nmi-keeps-the-ld-a-i-mark": ("core.rs", "        self.ei_delay &= EI_DELAY;\n        if self.bus", "        if self.bus"),
    "entry-point-keeps-the-ld-a-i-mark": ("dispatch.rs", "        self.ei_delay &= EI_DELAY;", ""),
    "ld-a-i-leaves-no-mark": ("loads.rs", "        self.f.set_z(if value == 0 { 1 } else { 0 });\n        // A maskable interrupt accepted before the next instruction clears that PV.\n        self.ei_delay |= AFTER_LD_A_IR;\n        self.update_q(true);\n        9\n    }\n\n    /// LD A,R", "        self.f.set_z(if value == 0 { 1 } else { 0 });\n        self.update_q(true);\n        9\n    }\n\n    /// LD A,R"),
    "ld-a-r-leaves-no-mark": ("loads.rs", "        self.ei_delay |= AFTER_LD_A_IR;\n        self.update_q(true);\n        9\n    }\n\n    /// LD (nn),HL", "        self.update_q(true);\n        9\n    }\n\n    /// LD (nn),HL"),
    "restore-drops-the-ld-a-i-mark": ("cpu.rs", "if state.after_ld_a_ir {\n", "if false {\n"),
    "capture-hides-the-ld-a-i-mark": ("cpu.rs", "self.ei_delay & AFTER_LD_A_IR != 0", "false"),
    "nmi-keeps-iff1": ("core.rs", "            self.iff2 = self.iff1;\n        }\n        self.iff1 = false;", "            self.iff2 = self.iff1;\n        }"),
    "nmi-loses-iff2": ("core.rs", "            self.iff2 = self.iff1;\n", "            self.iff2 = false;\n"),
    "im2-vector-made-even": ("core.rs", "| u16::from(vector_byte);", "| u16::from(vector_byte & 0xFE);"),
    "acknowledge-not-an-m1": ("core.rs", "M1Cycle::Acknowledge);\n        }\n        self.inc_r();", "M1Cycle::Acknowledge);\n        }"),
    "reset-keeps-r": ("core.rs", "        self.r = 0;\n        self.iff1", "        self.iff1"),
    "r-counts-eight-bits": ("core.rs", "(self.r & 0x80) | (self.r.wrapping_add(1) & 0x7F)", "self.r.wrapping_add(1)"),
    "q-never-cleared": ("core.rs", "self.q = if flags_modified { self.f.byte() } else { 0 };", "if flags_modified { self.q = self.f.byte(); }"),
    "halt-fetches-at-pc": ("cpu.rs", "self.pc.wrapping_sub(1), M1Cycle::Halt", "self.pc, M1Cycle::Halt"),
    "retn-keeps-iff1": ("control.rs", "        self.iff1 = self.iff2;\n", ""),
    "jr-not-taken-latches-wz": ("control.rs", "        if !taken {\n", "        if !taken {\n            self.wz = self.pc.wrapping_add(displacement as i16 as u16);\n"),
    "ex-sp-hl-writes-low-first": ("control.rs", "        self.bus\n            .write_byte(self.sp.wrapping_add(1), (hl >> 8) as u8);\n        self.bus.write_byte(self.sp, hl as u8);", "        self.bus.write_byte(self.sp, hl as u8);\n        self.bus\n            .write_byte(self.sp.wrapping_add(1), (hl >> 8) as u8);"),
    "first-prefix-wins": ("index_dispatch.rs", "            prefix = sub_opcode;\n", ""),
    "prefix-before-ed-is-free": ("index_dispatch.rs", "stray_t_states + 4 + self.execute_ed", "stray_t_states + self.execute_ed"),
    "restore-drops-the-nmi": ("cpu.rs", "        self.non_maskable_interrupt_pending = state.non_maskable_interrupt_pending;\n", ""),
}  # fmt: skip

SWAPS = {
    "==": "!=", "!=": "==", "<=": "<", ">=": ">", " < ": " <= ", " > ": " >= ", " + ": " - ",
    " - ": " + ", " & ": " | ", " | ": " & ", " ^ ": " | ", " << ": " >> ", " >> ": " << ",
    " && ": " || ", " || ": " && ", " += ": " -= ", " |= ": " &= ", " &= ": " |= ",
    "wrapping_add": "wrapping_sub", "wrapping_sub": "wrapping_add", "true": "false",
    "false": "true", ".is_some()": ".is_none()", ".is_none()": ".is_some()",
}  # fmt: skip
TOKEN = re.compile(
    "|".join(re.escape(swap) for swap in sorted(SWAPS, key=len, reverse=True))
    + r"|(?<![\w.#])(?:0x[0-9A-Fa-f_]+|\d+)(?=(?:u8|u16|u32|u64|usize)?\b)"
)


def candidates(folder: Path, only: str | None) -> list[tuple[str, int, int, str]]:
    """Every one-token change outside comments and unit tests: file, start, end, new text."""
    out = []
    for path in sorted(folder.glob("*.rs")):
        if path.name != (only or path.name) or (path.name == "access_timing.rs" and not only):
            continue
        position = 0
        for line in path.read_text().splitlines(keepends=True):
            code = re.sub(r"/\*.*?\*/", lambda m: " " * len(m[0]), line.split("//")[0])
            if "#[cfg(test)]" in code:
                break
            bare = code.strip()
            if bare and not bare.startswith(("use ", "pub use ", "#")):
                for match in TOKEN.finditer(code):
                    if match[0] in SWAPS:
                        new = [SWAPS[match[0]]]
                    else:
                        text = match[0].replace("_", "")
                        number = int(text, 16 if text.startswith("0x") else 10)
                        new = [str(number + 1)] + ([str(number - 1)] if number else [])
                    out += [(path.name, position + match.start(), position + match.end(), n) for n in new]
                if re.match(r"self\.[^{}]*;$", bare) and bare.count("(") == bare.count(")"):
                    start = position + code.index(bare)
                    out.append((path.name, start, start + len(bare), ""))
            position += len(line)
    return out


def limit_memory() -> None:
    """In the child: a fault that allocates for ever must not take the machine with it."""
    try:
        resource.setrlimit(resource.RLIMIT_AS, (4 << 30, 4 << 30))
    except (OSError, ValueError):
        pass  # a system without this limit


def cargo(tree: Path, target: Path, *arguments: str, limit: float) -> tuple[int | None, str]:
    """Exit status (None: stopped at the limit) and output of one cargo run."""
    command = ["cargo", "test", "--release", "--manifest-path", str(tree / "Cargo.toml"),
               "--target-dir", str(target), *arguments]  # fmt: skip
    process = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                               text=True, errors="replace", start_new_session=True,
                               env={**os.environ, **PROFILE},
                               preexec_fn=None if arguments else limit_memory)  # fmt: skip
    try:
        output = process.communicate(timeout=limit)[0]
    except subprocess.TimeoutExpired:
        os.killpg(process.pid, signal.SIGKILL)
        process.communicate()
        return None, ""
    return process.returncode, output


def judge(tree: Path, target: Path, limit: float) -> tuple[str, str]:
    status, output = cargo(tree, target, "--no-run", limit=900)
    if status is None or status < 0:
        return "NOT JUDGED", "the build was stopped"
    if status:
        error = re.search(r"^error.*", output, re.M)
        return "BREAKS", error[0] if error else f"exit {status}"
    status, output = cargo(tree, target, limit=limit)
    if status is None:
        return "NOT JUDGED", f"no answer in {limit:.0f} s"
    if status == 0:
        ran = sum(int(n) for n in re.findall(r"^test result: ok\. (\d+) passed", output, re.M))
        return ("MISSED", f"{ran} tests passed") if ran else ("NOT JUDGED", "no test ran")
    # cargo's exit is 101 for a failed test and for a killed one: only the harness's own words tell.
    failed = re.findall(r"^test (.+?) \.\.\. FAILED$", output, re.M)
    if status == 101 and failed and "test result: FAILED" in output:
        more = f" and {len(failed) - 1} more" if failed[1:] else ""
        return "caught", failed[0] + more
    return "NOT JUDGED", f"exit {status}, no failed test named"


def copy(work: Path, slot: int) -> tuple[Path, Path]:
    tree = work / f"tree{slot}"
    tree.mkdir()
    for name in SOURCES:
        source = ROOT / name
        # New file times on purpose (shutil.copyfile): cargo rebuilds what is newer.
        if source.is_dir():
            shutil.copytree(source, tree / name, copy_function=shutil.copyfile,
                            ignore=shutil.ignore_patterns("*.com"))  # fmt: skip
        else:
            shutil.copyfile(source, tree / name)
    return tree, work / f"target{slot}"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--only", nargs="+", metavar="NAME", help="judge only these named faults")
    parser.add_argument("--random", type=int, metavar="N", help="draw N one-token changes instead")
    parser.add_argument("--seed", type=int, default=1, help="the draw's seed")
    parser.add_argument("--file", help="draw from this file of src/ only")
    parser.add_argument("--jobs", type=int, default=min(4, os.cpu_count() or 1))
    parser.add_argument("--limit", type=float, default=120, help="seconds a test run may take")
    args = parser.parse_args()
    unknown = [name for name in args.only or [] if name not in FAULTS]
    if unknown:
        parser.error(f"no such fault: {', '.join(unknown)}; there are: {', '.join(FAULTS)}")
    if args.random is not None and (args.random < 1 or args.only):
        parser.error("--random takes a positive number, and no --only")
    if args.file and args.random is None:
        parser.error("--file goes with --random")

    faults = []  # what to call it, file, start, end, new text
    if args.random is None:
        for name in args.only or FAULTS:
            file, old, new = FAULTS[name]
            text = (ROOT / "src" / file).read_text()
            if text.count(old) != 1:
                print(f"{name}: its text is not in {file} exactly once", file=sys.stderr)
                return 2
            at = text.index(old)
            faults.append((name, file, at, at + len(old), new))
    else:
        every = candidates(ROOT / "src", args.file)
        if not every:
            parser.error(f"nothing to change in {args.file or 'src'}")
        for file, start, end, new in random.Random(args.seed).sample(every, min(args.random, len(every))):
            text = (ROOT / "src" / file).read_text()
            line = text.count("\n", 0, start) + 1
            faults.append((f"{file}:{line} {text[start:end].strip()!r} -> {new.strip()!r}", file, start, end, new))
        print(f"{len(faults)} drawn of {len(every)} possible, seed {args.seed}")

    with tempfile.TemporaryDirectory(prefix="seeded-faults-") as folder:
        jobs = max(1, min(args.jobs, len(faults)))
        slots = [copy(Path(folder), slot) for slot in range(jobs)]
        tree, target = slots[0]
        library = tree / "src" / "lib.rs"
        for control in ("unchanged", "comment only"):
            verdict, why = judge(tree, target, args.limit)
            print(f"control, {control}: {verdict} ({why})", flush=True)
            if verdict != "MISSED":
                print("the tests do not pass without a fault, so no fault can be judged", file=sys.stderr)
                return 2
            library.write_text(library.read_text() + "// a comment changes nothing\n")
        free: queue.Queue = queue.Queue()
        for slot in slots:
            free.put(slot)

        def one(fault: tuple[str, str, int, int, str]) -> str:
            name, file, start, end, new = fault
            source = ROOT / "src" / file
            text = source.read_text()
            slot = free.get()
            try:
                changed = slot[0] / "src" / file
                changed.write_text(text[:start] + new + text[end:])
                verdict, why = judge(*slot, args.limit)
                changed.write_text(text)
            finally:
                free.put(slot)
            print(f"{verdict}: {name} ({why})", flush=True)
            return verdict

        with ThreadPoolExecutor(jobs) as pool:
            verdicts = collections.Counter(pool.map(one, faults))
    print(", ".join(f"{verdicts[v]} {v}" for v in ("caught", "MISSED", "BREAKS", "NOT JUDGED")))
    bad = verdicts["MISSED"] + verdicts["NOT JUDGED"] + (verdicts["BREAKS"] if args.random is None else 0)
    return 1 if bad or not verdicts["caught"] else 0


if __name__ == "__main__":
    sys.exit(main())
