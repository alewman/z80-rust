# Conformance manifests

Manifests in the format `docs/conformance.md` in z80-python defines. Each one
pins down a complete machine so the reference core and this core can be run
in lockstep:

```text
z80-trace <manifest.json> | python -m z80_python.conformance diff <manifest.json> -
```

- `zex/` -- `zexall.json` and `zexdoc.json` for rung 3. The GPL-2.0 ZEX
  binaries are not bundled: place or symlink `zexall.com` and `zexdoc.com`
  (https://github.com/agn453/ZEXALL) beside the manifests. SHA-256:

  ```text
  6e2da55147a04f28d303d5da6a1e6b771557ac244653590a0f24a2d39c8537e8  zexall.com
  34923a7ed82285d3038b2d54bd64899e12173eebb61f9d07b4fc72e78af2ae8f  zexdoc.com
  ```

  Load address 0x0100, SP 0xF000, word 0x00F0 at address 6, the
  `cpm-minimal` host, exactly as `validation/zex.py` sets the machine up.
- `interrupts/` -- rung 5: ten scenarios of `validation/interrupt_crosscheck.py`,
  plus eight more that z80-python ships too, as manifests with `events`. Each of the ten
  keeps the cross-check's default initial state (SP 0xFFF0, IFF1 = IFF2 = 1,
  IM 1) unless the scenario overrides it, and `max_steps` is the exact number
  of `step()` calls the Python side of the cross-check makes, so the last
  record's `after` state is the state the cross-check compares.
- `host/` -- what the host does and the other manifests do not: the CP/M print calls and
  exits, `at_pc`, `port_read_value`, a HALT that is not the end, requests withdrawn, an
  interrupt mode 0 vector that is refused, every `initial` field. `cargo test` compares them
  with the reference by the digests in `tests/digests.txt`; no rung runs them.
