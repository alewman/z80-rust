<!-- SPDX-License-Identifier: MIT -->
# For a board that moves its pin past `after_ld_a_ir`

`CpuState` has one more field, `after_ld_a_ir: bool`: the last step was `LD A,I` or `LD A,R`, and
a maskable interrupt accepted now clears P/V. The rule and its evidence are in z80-python's
`docs/interrupt-lifecycle.md`, "After LD A,I and LD A,R". Nothing else a board calls has changed.

What to change in the board, only where it names the fields of `CpuState` itself:

1. **Write it** wherever the board writes `ei_delay` (a save state, a snapshot, a trace, a
   hash). Next to `ei_delay` is a good place. `ei_delay` is still 0 or 1.
2. **Read it** where the board builds a `CpuState`. A struct written out field by field no longer
   compiles until it is there; one that ends in `..CpuState::default()` compiles and loses it.
3. **An older state has no such field: read it as `false`.** In a format with names, make it
   optional with that default. A format of bytes without names cannot tell: put it last or raise
   the format's version.
4. Test it: save straight after `LD A,I` with IFF2 set, load, request an interrupt, and compare F
   with the run that was not saved. The two differ in P/V when the field is lost.

A state that lost the field is wrong only if an interrupt is accepted at that very boundary.
A board whose reference is a Python board needs the same field there first, or their states and
traces differ after every `LD A,I`.

This crate has no byte format of its own. Its JSON (`CpuState::write_json`, `state_from_json`)
writes the field only where it is true and reads its absence as false.
