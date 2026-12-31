#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Write tests/digests.txt: what z80-python does, as one 64-bit digest a line, so that
``cargo test`` compares this crate with the reference with nothing fetched (tests/digests.rs).

    external/z80-python/.venv/bin/python scripts/make_digests.py            # write it
    external/z80-python/.venv/bin/python scripts/make_digests.py --check    # is it current?

It refuses a reference that is not at the commit scripts/fetch_z80python.sh names.

A line is a name and a digest. ``3e``, ``cb00``, ``ed44``, ``dd7e``, ``fdcb46``: seeded cases of
that opcode, two steps each. ``im0`` to ``halt``: cases that begin with that request pending.
``new``: the state of a new processor. ``runs``: DD and FD in any number before any opcode.
``manifest NAME``: the whole trace of a manifest of this repository. Every case begins from a restored state and records each bus access
in order, the state and T-states after each step, the bytes of each instruction and the answer
of ``instruction_timing`` for them; half have the ``read_m1`` hook; the host makes a request
between some steps. The digests are computed from the reference's answers and hold nobody's
program or data. A digest says that something differs, not what: the rungs say that.
"""

from __future__ import annotations

import argparse
import json
import struct
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import check_reference
from z80_python import CPUState
from z80_python.conformance import load_manifest, manifest_from_dict, trace_manifest
from z80_python.cpu import M1Cycle, Z80CPU
from z80_python.debug import BoundaryKind, next_boundary
from z80_python.disasm import disassemble
from z80_python.timing import instruction_timing
from z80_python.trace import step_record_to_dict

ROOT = Path(__file__).resolve().parents[1]
DIGESTS = ROOT / "tests" / "digests.txt"
REJECTED = ROOT / "tests" / "data" / "rejected-manifests.json"
MANIFESTS = ("tests/data", "conformance/interrupts", "conformance/host")
M64 = (1 << 64) - 1
START = 0xCBF29CE484222325
ACCESSES = ("read", "write", "in", "out")
M1_CYCLES = (M1Cycle.FETCH, M1Cycle.HALT, M1Cycle.NMI, M1Cycle.ACKNOWLEDGE)
BOUNDARIES = tuple(BoundaryKind)
PENDING = ("im0", "im1", "im2", "nmi", "reset", "halt")


def mix(value: int) -> int:
    """splitmix64's output function: 64 well-mixed bits of ``value``."""
    value = (value + 0x9E3779B97F4A7C15) & M64
    value = ((value ^ (value >> 30)) * 0xBF58476D1CE4E5B9) & M64
    value = ((value ^ (value >> 27)) * 0x94D049BB133111EB) & M64
    return value ^ (value >> 31)


def fold(data: bytes | bytearray, digest: int) -> int:
    """``data``, padded with zeros to eight bytes, into ``digest``, a 64-bit word at a time."""
    data = bytes(data) + bytes(-len(data) % 8)
    for (word,) in struct.iter_unpack("<Q", data):
        digest = ((digest ^ word) * 0x100000001B3) & M64
        digest ^= digest >> 32
    return digest


def names() -> list[str]:
    prefixes = (0xCB, 0xDD, 0xED, 0xFD)
    out = [f"{op:02x}" for op in range(256) if op not in prefixes]
    out += [f"{page}{op:02x}" for page in ("cb", "ed") for op in range(256)]
    out += [f"{page}{op:02x}" for page in ("dd", "fd") for op in range(256) if op not in prefixes]
    out += [f"{page}{op:02x}" for page in ("ddcb", "fdcb") for op in range(256)]
    return [*out, *PENDING, "runs"]


def cases(name: str) -> int:
    if name == "27":
        return 2048  # DAA: every A with every C, N and H
    return 1000 if len(name) == 2 or name[:2] == "ed" or name in (*PENDING, "runs") else 200


class Host:
    """Memory that is a function of the seed and the address until it is written."""

    def __init__(self, seed: int) -> None:
        self.seed = seed
        self.written: dict[int, int] = {}
        self.log = bytearray()

    def peek(self, address: int) -> int:
        if address in self.written:
            return self.written[address]
        return mix(self.seed ^ (address << 40)) & 0xFF

    def access(self, kind: int, address: int, value: int) -> int:
        self.log += bytes((kind, address & 0xFF, address >> 8, value))
        return value

    def read(self, address: int) -> int:
        return self.access(0, address, self.peek(address))

    def write(self, address: int, value: int) -> None:
        self.access(1, address, value)
        self.written[address] = value

    def read_port(self, port: int) -> int:
        return self.access(2, port, mix(self.seed ^ (port << 40) ^ 1 << 60) & 0xFF)

    def write_port(self, port: int, value: int) -> None:
        self.access(3, port, value)

    def read_m1(self, address: int, kind: M1Cycle) -> int:
        return self.access(4 + M1_CYCLES.index(kind), address, self.peek(address))


def state_bytes(s: CPUState) -> bytes:
    vector = s.maskable_interrupt_vector
    return struct.pack(
        "<8B9H10B2H", s.a, s.f, s.b, s.c, s.d, s.e, s.h, s.l, s.ix, s.iy, s.sp, s.pc, s.wz,
        s.af_alt, s.bc_alt, s.de_alt, s.hl_alt, s.i, s.r, s.iff1, s.iff2, s.im, s.q, s.halted,
        s.ei_delay, s.reset_pending, s.non_maskable_interrupt_pending,
        0x100 if vector is None else vector, s.after_ld_a_ir,
    )  # fmt: skip


def words(value: int) -> list[int]:
    return [value >> n & 0xFFFF for n in (0, 16, 32, 48)]


def begin(name: str, case: int, seed: int) -> tuple[Z80CPU, Host, int]:
    """One case's machine, and the random word that says what the host does between steps."""
    r = [mix(seed ^ n) for n in range(6)]
    host = Host(seed)
    a, f, b, c, d, e, h, l = r[0].to_bytes(8, "little")  # noqa: E741 - a register
    ix, iy, sp, pc = words(r[1])
    wz, af_, bc_, de_ = words(r[2])
    hl_, ir, qm, bits = words(r[3])

    def edge(n: int) -> bool:  # one case in eight each: values chance alone seldom draws
        return r[4] >> 3 * n & 7 == 0

    few = r[5] >> 60
    if edge(0):
        b, c = 0, 1
    if edge(1):
        b = 1
    if edge(2):
        b, c = 0, 0
    if edge(3):
        a = 0
    if edge(4):
        sp = (few & 3) - 2 & 0xFFFF
    if edge(5):
        pc = 0xFFFC + (few & 3)
    if edge(6):
        h, l = 0xFF, 0xFF
    if edge(7):
        d, e = 0xFF, 0xFF
    if edge(8):  # HL + BC is zero
        h, l = divmod(-(b << 8 | c) & 0xFFFF, 256)
    if edge(9):
        ix = iy = a << 8 | a
    if name == "27":
        a, f = case & 0xFF, f & 0xEC | case >> 8 & 3 | case >> 6 & 0x10

    pending = edge(10) or name in PENDING
    vector = qm >> 8 | (0xC7 if bits & 0x700 else 0)  # an RST opcode mostly, for mode 0
    state = dict(
        iff1=bits & 1 == 1, iff2=bits & 2 == 2, im=bits % 3,
        halted=pending and bits & 0x18 == 0, ei_delay=int(pending and bits & 0x60 == 0),
        reset_pending=pending and bits & 0x1800 == 0,
        maskable_interrupt_vector=vector if pending and bits & 0x2000 else None,
        non_maskable_interrupt_pending=pending and bits & 0xC000 == 0,
    )  # fmt: skip
    if name in PENDING:
        state["reset_pending"] = name == "reset"
        state["non_maskable_interrupt_pending"] = name == "nmi" or name == "reset" and few < 4
    if name[:2] == "im":
        state.update(im=int(name[2]), iff1=few > 0, maskable_interrupt_vector=vector)
    if name == "halt":
        state.update(halted=True, iff1=few < 8)

    # The instruction's bytes at PC; the rest of it is whatever memory holds.
    if name == "runs":
        prefixes = [0xDD if r[5] >> n & 1 else 0xFD for n in range(1 + (r[5] >> 8) % 6)]
        last = 0xED if edge(11) else r[5] >> 16 & 0xFF
        program = [*prefixes, last]
    elif len(name) == 6:
        program = [int(name[:2], 16), 0xCB, r[5] >> 16 & 0xFF, int(name[4:], 16)]
    else:
        program = [] if name in PENDING else list(bytes.fromhex(name))
    if edge(12):
        host.written[h << 8 | l] = a  # CPI and CP (HL) find A
    if edge(13):
        program.append(a)  # CP n finds A
    for offset, byte in enumerate(program):
        host.written[pc + offset & 0xFFFF] = byte

    cpu = Z80CPU(
        host.read, host.write, read_port=host.read_port, write_port=host.write_port,
        read_m1=host.read_m1 if bits & 4 else None,
    )  # fmt: skip
    cpu.ei_nmi_iff2_erratum = edge(14)
    cpu.cmos_out_c_zero = edge(15)
    cpu.restore_state(CPUState(
        a=a, f=f, b=b, c=c, d=d, e=e, h=h, l=l, ix=ix, iy=iy, sp=sp, pc=pc, wz=wz, i=ir >> 8,
        r=ir & 0xFF | (0x7F if edge(16) else 0), af_alt=af_, bc_alt=bc_, de_alt=de_, hl_alt=hl_,
        q=f if edge(17) else qm & 0xFF, **state,
    ))  # fmt: skip
    host.log += state_bytes(cpu.capture_state())
    return cpu, host, r[5]


def between(cpu: Z80CPU, call: int, vector: int) -> None:
    """The host's call between two steps: one of six, or none."""
    if call == 0:
        cpu.request_maskable_interrupt(vector)
    elif call == 1:
        cpu.clear_maskable_interrupt()
    elif call == 2:
        cpu.request_non_maskable_interrupt()
    elif call == 3:
        cpu.clear_non_maskable_interrupt()
    elif call == 4:
        cpu.request_reset()
    elif call == 5:
        cpu.clear_reset()


def step(cpu: Z80CPU, host: Host) -> bool:
    """One step into the log; False when the core refuses (mode 0, not an RST)."""
    kind = next_boundary(cpu.capture_state())
    data = b""
    if kind is BoundaryKind.INSTRUCTION:
        data = disassemble(host.peek, cpu.pc).data
    try:
        t_states = cpu.step()
    except NotImplementedError:
        t_states = 0
    host.log += bytes((BOUNDARIES.index(kind), t_states, len(data))) + data
    if data:
        timing = instruction_timing(data)
        for access in timing.accesses:
            host.log += bytes((ACCESSES.index(access.kind), access.t))
        for shape in timing.shapes:
            host.log += bytes(shape)
    host.log += state_bytes(cpu.capture_state())
    host.log += bytes((
        cpu.reset_pending, cpu.maskable_interrupt_pending, cpu.non_maskable_interrupt_pending,
    ))  # fmt: skip
    return t_states != 0


def cases_digest(name: str) -> int:
    digest = START
    page = fold(name.encode(), START)
    for case in range(cases(name)):
        cpu, host, calls = begin(name, case, mix(page ^ case))
        if step(cpu, host):
            between(cpu, calls >> 24 & 15, calls >> 32 & 0xFF)
            step(cpu, host)
        digest = fold(host.log, digest)
    return digest


def new_digest() -> int:
    host = Host(0)
    return fold(state_bytes(Z80CPU(host.read, host.write).capture_state()), START)


def manifest_digest(path: Path) -> int:
    """Its records as the crate writes them, then the run's totals, why it stopped and its print."""
    digest, result, reason = START, [], "fault"
    steps = t_states = 0
    try:
        for record in trace_manifest(load_manifest(path), result=result):
            steps, t_states = steps + 1, t_states + record.t_states
            value = step_record_to_dict(record)
            if value["instruction"] is not None:  # the text is the reference's own
                del value["instruction"]["mnemonic"], value["instruction"]["operands"]
            digest = fold(json.dumps(value, separators=(",", ":"), sort_keys=True).encode(), digest)
        assert (result[0].steps, result[0].t_states) == (steps, t_states)
        reason = result[0].reason
    except NotImplementedError:
        pass
    output = result[0].output if result else b""
    digest = fold(struct.pack("<2Q", steps, t_states), digest)
    return fold(output, fold(reason.encode(), digest))


def line(job: str | Path) -> str:
    if isinstance(job, Path):
        return f"manifest {job.relative_to(ROOT).as_posix()} {manifest_digest(job):016x}\n"
    return f"{job} {new_digest() if job == 'new' else cases_digest(job):016x}\n"


def check_rejected() -> None:
    """tests/digests.rs expects the crate to refuse these; so must the reference."""
    for why, manifest in json.loads(REJECTED.read_text()).items():
        try:
            manifest_from_dict(manifest)
        except (OSError, ValueError):
            continue
        sys.exit(f"{REJECTED.name}: the reference accepts {why!r}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--check", action="store_true", help="exit 1 if the file is not current")
    args = parser.parse_args()
    if reason := check_reference.problem():
        print(f"make_digests: NOT RUN: {reason}", file=sys.stderr)
        return 2
    check_rejected()
    manifests = [path for folder in MANIFESTS for path in sorted((ROOT / folder).glob("*.json"))]
    jobs = [*names(), "new", *(path for path in manifests if path != REJECTED)]
    with ProcessPoolExecutor() as pool:
        text = "".join(pool.map(line, jobs, chunksize=8))
    if args.check:
        current = DIGESTS.read_text() == text
        print(f"{DIGESTS.relative_to(ROOT)} is {'current' if current else 'NOT current'}")
        return 0 if current else 1
    DIGESTS.write_text(text)
    print(f"wrote {len(jobs)} digests to {DIGESTS.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
