<!-- SPDX-License-Identifier: MIT -->
# Status

Written 2026-12-22 against `main` at `ecf8054` (2026-12-13). This repository is the Rust
transcription of z80-python. It follows z80-python commit `4eb77a6` (`scripts/fetch_z80python.sh`).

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
| 6. FUSE 1.6.0, 1,356 cases | `scripts/rung6.sh` | `1350 agree, 6 expected divergences, 0 unexpected` | `ecf8054`, 2026-12-22 |
| 7. `instruction_timing` against the reference's | `scripts/rung7.sh` | `instruction_timing: 6180 forms, every answer identical` | `ecf8054`, 2026-12-22 |
| Continuous integration: format, lints, tests, rungs 1, 2, 5, 6, 7 | `.github/workflows/ci.yml` | succeeded | `ecf8054`, 2026-12-13 |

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
- **No faults have been put into this crate on purpose** to show the rungs can fail. The
  record has one observation of that kind: rung 5's three newest manifests
  (`ei-ei-rearms-delay`, `ei-di-leaves-delay-zero`, `reset-clears-i-r`) each differ from the
  reference on the core as it was before that behaviour was transcribed (transcription.md).
- The hooked path (a host that does override `read_m1`) is compared with nothing but
  `tests/m1_cycles.rs`, a transcription of the reference's tests; no side-by-side manifest
  uses the hook.

## Upstream and downstream

Upstream: z80-python `main` is `71e886b`, one README commit after the pin `4eb77a6`; nothing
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
- Merge `provenance-owed` (after z80-python's branch of the same name), then update
  provenance.md's two open verdicts.
- This repository has no single script that runs every rung, and no fault run. The family's
  newer Rust transcriptions have both (`scripts/ladder.sh`, `scripts/seeded_faults.py`).
- `tests/data/README.md` says the copied manifests are from z80-python `cab1598`; that commit
  is now `73dd7ab` in the reference's rewritten history.
