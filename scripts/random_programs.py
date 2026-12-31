#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Random programs for rung 8, run in lockstep with the reference.

    <the reference's python> scripts/random_programs.py TRACE [--programs N] [--steps N] [--seed N]

TRACE is this crate's z80-trace. Memory is filled with random pieces: the interrupt
instructions, EI before LD A,I and LD A,R (whose P/V an interrupt accepted straight after them
clears), what moves the state they save, prefixes, block instructions, and random bytes. Before
every boundary the host does something: mostly a maskable request, else an NMI, a request
withdrawn, or RESET asserted and released. z80_python.conformance's own comparison judges each
trace. What the programs met is counted, and a run that did not meet every kind of boundary, or
no cleared P/V, does not pass.
"""

from __future__ import annotations

import argparse
import json
import random
import subprocess
import sys
import tempfile
from collections import Counter
from pathlib import Path

from z80_python.conformance import load_manifest, trace_manifest
from z80_python.trace import first_trace_divergence, read_trace

PIECES = [
    b"\xfb", b"\xfb", b"\xf3", b"\x76", b"\xed\x46", b"\xed\x56", b"\xed\x5e", b"\xed\x45",
    b"\xed\x4d", b"\xed\x57", b"\xed\x5f", b"\xed\x47", b"\xed\x4f", b"\x37", b"\x3f", b"\xc9",
    b"\xe5", b"\xe1", b"\xf5", b"\xf1", b"\xff", b"\x3c", b"\x00", b"\xdd", b"\xfd",
    b"\xdd\xe5", b"\xfd\xe1", b"\xdd\xfb", b"\xed\xb0", b"\xed\xb1", b"\xed\xb2", b"\xed\xb3",
    b"\x10\x01", b"\xcb\x46", b"\xd9", b"\x08", b"\xed\x00", b"\xfb\xed\x57", b"\xfb\xed\x5f",
    b"\xfb\xed\x57", b"\xfb\xed\x5f", b"\xfb\xdd\xed\x57", b"\xfb\xfd\xed\x5f",
]  # fmt: skip
WORDS = ("ix", "iy", "sp", "pc", "wz", "af_alt", "bc_alt", "de_alt", "hl_alt")


def program(rng: random.Random, steps: int) -> dict:
    memory = bytearray()
    while len(memory) < 0x10000:
        memory += rng.choice(PIECES) if rng.random() < 0.85 else rng.randbytes(rng.randint(1, 3))
    initial = {name: rng.randrange(256) for name in "afbcdehlirq"}
    initial |= {name: rng.randrange(0x10000) for name in WORDS}
    initial |= {"im": rng.randrange(3), "iff1": True, "iff2": True}
    initial |= {"after_ld_a_ir": rng.random() < 0.5, "ei_delay": rng.randrange(2)}
    events = []
    for step in range(steps):
        kind = rng.choices(("int", "nmi", "int_clear", "reset"), (90, 5, 4, 1))[0]
        event = {"at_step": step, "kind": kind}
        if kind == "int":  # an RST, the one kind of byte mode 0 takes
            event["vector"] = rng.randrange(256) | 0xC7
        if events and events[-1]["kind"] == "reset":
            events.append({"at_step": step, "kind": "reset_clear"})
        events.append(event)
    return {
        "version": 1, "name": "random", "initial": initial, "events": events,
        "memory": [{"address": 0, "data": bytes(memory[:0x10000]).hex()}],
        "stop": {"max_steps": steps, "on_halt": False},
    }  # fmt: skip


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("trace", type=Path)
    parser.add_argument("--programs", type=int, default=60)
    parser.add_argument("--steps", type=int, default=2000)
    parser.add_argument("--seed", type=int, default=20270101)
    args = parser.parse_args()
    met: Counter[str] = Counter()

    def count(records):
        for record in records:
            met[record.kind.value] += 1
            if record.kind.value == "maskable_interrupt" and record.before.after_ld_a_ir:
                met["straight after LD A,I or LD A,R"] += 1
                met["P/V cleared"] += record.before.f & 4 != 0
            yield record

    with tempfile.TemporaryDirectory(prefix="random-programs-") as folder:
        path, out = Path(folder, "manifest.json"), Path(folder, "trace.jsonl")
        for number in range(args.programs):
            rng = random.Random(f"{args.seed}/{number}")
            path.write_text(json.dumps(program(rng, args.steps)))
            subprocess.run(
                [args.trace, path, "--out", out], check=True, stderr=subprocess.DEVNULL
            )
            with out.open(encoding="utf-8") as stream:
                reference = count(trace_manifest(load_manifest(path)))
                divergence = first_trace_divergence(reference, read_trace(stream))
            if divergence is not None:
                print(f"program {number} of seed {args.seed}: {json.dumps(divergence.as_dict())}")
                return 1
    kinds = ", ".join(f"{count:,} {name}" for name, count in sorted(met.items()))
    print(f"{args.programs} random programs of {args.steps} steps, seed {args.seed}: {kinds}")
    wanted = {"instruction", "maskable_interrupt", "non_maskable_interrupt", "reset", "halt_idle"}
    if missing := sorted((wanted | {"P/V cleared"}) - {name for name in met if met[name]}):
        print(f"the programs never met: {', '.join(missing)}")
        return 1
    print("every trace is identical")
    return 0


if __name__ == "__main__":
    sys.exit(main())
