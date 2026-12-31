<!-- SPDX-License-Identifier: MIT -->
# Status

Written 2026-12-22 against `main` at `ecf8054` (2026-12-13). This repository is the Rust
transcription of z80-python. It follows z80-python commit `ba08ba6` (`scripts/fetch_z80python.sh`).

Every count below is fidelity: this core against the reference, or against the test programs
the reference passes. The hardware evidence is the reference's, and "matches the Python" is
not "matches the hardware". What each rung compares, and the record of each earlier pin, is in
[transcription.md](transcription.md).

## Rungs

| Rung | Command | Count | Commit, date |
| --- | --- | --- | --- |
| Tests | `cargo test --release` | 22 passed, 0 failed (6 unit, 1 `cmos_out_c_zero`, 12 `m1_cycles`, 3 `rung1`) | `ecf8054`, 2026-12-22 |
| 1. The reference's three example manifests, both cores side by side | `scripts/rung1.sh` | 3 of 3 `traces are identical` | `ecf8054`, 2026-12-22 |
| 2. SingleStepTests z80, revision `ebe1875`, 1,604 files | `scripts/rung2.sh` | `TOTAL: 1604000 passed, 0 failed, 0 not implemented / 1604000 cases` (70.9 s) | `ecf8054`, 2026-12-22 |
| 3. ZEXALL and ZEXDOC side by side with the reference, 116 segments of 50,000,000 records each | `JOBS=30 scripts/rung3.sh zexall <pypy3>`, then `zexdoc` | every segment identical, 5,764,169,474 records and 46,734,975,782 T-states each (6 h 55 min and 7 h 30 min) | `56030d0`, 2026-10-10, against z80-python `b59c80b` (recorded as `b62891b`) |
| 4. z80test 1.2a in Rust alone | `scripts/rung4.sh <directory of .tap files>` | `z80full`, `z80ccf`, `z80memptr`: `Result: all tests passed.` | `ecf8054`, 2026-12-22 |
| 5. Thirteen interrupt, reset and `EI` manifests, both cores side by side | `scripts/rung5.sh` | 13 of 13 `traces are identical` | `ecf8054`, 2026-12-22 |
| 6. FUSE 1.6.0, 1,356 cases | `scripts/rung6.sh <folder of FUSE's two files>`, or `FUSE_TESTS` | `1350 agree, 6 expected divergences, 0 unexpected` | `ecf8054`, 2026-12-22 |
| 7. `instruction_timing` against the reference's | `scripts/rung7.sh` | `instruction_timing: 6180 forms, every answer identical` | `ecf8054`, 2026-12-22 |
| Continuous integration: format, lints, tests, rungs 1, 2, 5, 6, 7 (6 no longer, since 2026-12-30) | `.github/workflows/ci.yml` | succeeded | `ecf8054`, 2026-12-13 |

On 2026-12-30, on top of `0cb91a1` with `src/` unchanged (rustc 1.100.1; the reference at
`4eb77a6` under CPython 3.13.18):

| Check | Command | Count |
| --- | --- | --- |
| Tests | `cargo test --release` | 37 passed (6 unit, 1 `cmos_out_c_zero`, 12 `digests`, 12 `m1_cycles`, 3 `manifest_text`, 3 `rung1`) |
| Digests are what the reference gives | `scripts/make_digests.py --check` (in the reference's environment) | 1,814 digests, current |
| The access-timing table is the reference's | `scripts/gen_access_timing.py --check` (the same) | 1,604 entries, current; one value changed: refused |
| The scripts refuse missing, cut and crashed inputs | `scripts/test_scripts.py` | 17 passed (13 before FUSE's data moved outside) |
| Rungs 1, 5 and 7 | `scripts/ladder.sh` | 3 of 3, 23 of 23, 6,180 of 6,180; rungs 2, 4 and 6 NOT RUN, their files were not fetched |
| Named faults, by `cargo test` alone | `scripts/seeded_faults.py` | 15 of 15 caught |
| 300 random one-token faults | `scripts/seeded_faults.py --random 300 --seed 777001` | 277 caught, 6 missed, 17 do not compile |

The tests as they were caught 33 of 188 such faults. The six missed change nothing a
program can see: a mask or operand whose other bits are dropped, `ED 7F` left to the arm for
undefined opcodes, which also does nothing, an error's wording, and a default never used.

On 2026-12-31, at `1f2c69b` with the reference at `ba08ba6` (rustc 1.93.1, CPython 3.14.4):
`scripts/ladder.sh --faults` was green.

The same day `tests/second_model.rs` came: a second, smaller Z80, written from z80-python's
pages and sharing no code with `src/`, which nothing here changed. It agrees with the crate over
1,152,000 random steps with host calls, on every state field, T-state and access. `cargo test`:
61 passed. A list of 200 random faults, drawn before `Flags::y()` had its test, on public
`e041b44`: 190 caught, 6 do not compile, 4 missed.

| Check | Count |
| --- | --- |
| Tests | 49 passed (6 unit, 1 `cmos_out_c_zero`, 12 `digests`, 7 `ld_a_ir_interrupt`, 12 `m1_cycles`, 7 `manifest_text`, 4 `rung1`) |
| Digests | 1,820, current. 21 of the 1,814 for opcodes and interrupts moved, exactly the 21 in whose cases the reference reports `after_ld_a_ir`; so did `prefix-sequences`; six manifests are new |
| Rung 1 | 4 of 4 `traces are identical` |
| Rung 2 | `TOTAL: 1604000 passed, 0 failed, 0 not implemented / 1604000 cases` |
| Rung 4 | the three programs: `Result: all tests passed.` |
| Rung 5 | 18 of 18, and the reference's own copies of the 18 |
| Rung 6 | `1350 agree, 6 expected divergences, 0 unexpected` |
| Rung 7 | 6,180 forms, every answer identical |
| Rung 8, new: 60 random programs of 2,000 steps, seed 20270101 | every trace identical; an interrupt fell straight after `LD A,I` or `LD A,R` 3,465 times, 3,457 of them with P/V 1 |
| Named faults, by `cargo test` alone | 22 of 22 caught, seven of them against the new rule |

Rung 3 was not run. In its place ZEXALL and ZEXDOC were run whole by this core before the change
(`da6dd83`) and after it, 5,764,169,474 instructions each: state and memory at the start and
every 50,000,000 instructions, 116 checkpoints a program, are the same files, and both programs
report no error. That compares the crate with itself, not with the reference, and only at the
checkpoints.

The runs of 2026-12-22 were made by hand in a fresh checkout on a shared Linux machine (rustc
1.93.1; the reference at `4eb77a6` under CPython 3.14.4), one at a time. Rung 5's script also
runs the reference's own copies of the ten interrupt manifests when the reference is checked
out under `external/`; that second pass was not part of this run. The earlier README recorded
rungs 1, 2, 5, 6 and 7 at this pin on 2026-12-13 with the same results.

## What has not been rerun, and what that leaves open

- **Rung 3 was not rerun after the `read_m1` hook was transcribed** (`0489e5e`, 2026-12-07).
  `git diff 56030d0 ecf8054 -- src tests` shows the hook, its tests and licence header lines.
  The hook puts a test of `has_read_m1()` on the path of every opcode fetch; no host in rung 3
  overrides it. Rungs 2 and 4 pass over the same fetch path at `ecf8054`, which is the
  evidence that the unhooked path is unchanged; the seven-hour side-by-side run would be the
  direct check and is owed before a release.
- No faults have been put into the crate to show that the *rungs* can fail; `cargo test` has
  them (above). The record has one observation of that kind for a rung: rung 5's three newest
  manifests
  (`ei-ei-rearms-delay`, `ei-di-leaves-delay-zero`, `reset-clears-i-r`) each differ from the
  reference on the core as it was before that behaviour was transcribed (transcription.md).
- The hooked path (a host that does override `read_m1`) is in half of the digest cases and in
  `tests/m1_cycles.rs`, a transcription of the reference's tests; no side-by-side manifest
  uses the hook.

## Upstream and downstream

Upstream: z80-python `main` is `ba08ba6`, the pin; nothing
is waiting to be transcribed from `main`. z80-python's branch `internal-cycles` is not on its
`main`; this repository's branch of the same name transcribes it (below).

Downstream, read from each dependent's manifest on 2026-12-22:

| Dependent | Revision of this crate | Note |
| --- | --- | --- |
| z80-rust-fast | merged `ecf8054` | its merge `de64021`, 2026-12-13 |
| famicom-rust | `7c61e5a` | before the SPDX headers and the hook |
| megadrive-rust | `0dbafe1` | `src/` as at `7c61e5a` (they differ in the README, the CI file and the fetch script's pin) |
| neogeo-rust, system16-rust, cps2-rust | `dd44514` | before the hook |
| colecovision-rust, sms-rust | a local copy by path | revision not stated in the manifest |
| zxspectrum-rust | `b8a73c7` | the branch `internal-cycles`, not on `main` |

## Branches not on `main`

| Branch | Ahead of `main` | Holds |
| --- | --- | --- |
| `provenance-owed` | 2 | the items [provenance.md](provenance.md) marks as owed: the SingleStepTests notice on the generated table, a FUSE runner rewritten from a description of the file format, SPDX headers |
| `internal-cycles` | 1 | a transcription of z80-python's `internal-cycles` branch (every T-state of a step with its address); zxspectrum-rust depends on it |

## Owed

- Rung 3 at the current pin.
- The dependents' move to a revision with `after_ld_a_ir` ([after-ld-a-ir.md](after-ld-a-ir.md)).
- Merge `provenance-owed` (after z80-python's branch of the same name), then update
  provenance.md's two open verdicts.
- `tests/data/README.md` says the copied manifests are from z80-python `cab1598`; that commit
  is now `73dd7ab` in the reference's rewritten history.
