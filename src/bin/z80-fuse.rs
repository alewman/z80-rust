// SPDX-License-Identifier: MIT
//! Runner for FUSE's Z80 core test set: rung 6 of the ladder.
//!
//! Usage: `z80-fuse <dir holding tests.in and tests.expected>`
//!
//! A transcription of z80-python's `validation/fuse_runner.py` as rewritten on
//! 2026-12-02 from `docs/fuse-test-format.md` (a description in words of the
//! two data files' format), same names and order. Neither that runner nor this
//! one was written with FUSE's code (`coretest.c`, its Z80 core) open. The
//! machine the numbers assume is checked against the expected file's own
//! events (the format page's DATA facts): a port read returns the high byte of
//! the port address, and no case reads memory it did not set, so the fill of
//! unset memory (`DE AD BE EF` here) changes no result.
//!
//! Each case runs on a fresh machine: flat 64 KiB of memory filled with that
//! pattern, the case's bytes stored over it, port writes discarded. Whole
//! instructions run until at least the case's T-state count has elapsed. The
//! comparison covers the thirteen register pairs (MEMPTR is this core's WZ),
//! I, R, IFF1, IFF2, IM, the halted flag, the final T-state total and every
//! byte the expected file lists. Bus events are parsed and kept but not
//! compared (see the format page's last section).
//!
//! FUSE's expectations are emulator-derived. Six cases disagree with the
//! hardware-derived oracles the reference follows (see
//! `tests/test_fuse_suite.py` in z80-python for the reasons); they are
//! expected to diverge here too, strictly: the run fails if any other case
//! diverges, or if one of the six stops diverging.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use z80_rust::{Bus, CpuState, Z80};

const KNOWN_DIVERGENCES: [(&str, &str); 6] = [
    (
        "76",
        "FUSE keeps PC on the HALT opcode; SingleStepTests 76.json advances it",
    ),
    (
        "edb2_1",
        "interrupted INIR: FUSE 1.6.0 predates the MEMPTR = PC+1 and flag findings",
    ),
    (
        "edb3_1",
        "interrupted OTIR: FUSE 1.6.0 predates the MEMPTR = PC+1 and flag findings",
    ),
    (
        "edb9_2",
        "interrupted CPDR: FUSE 1.6.0 does not take X/Y from the rewound PC",
    ),
    (
        "edba_1",
        "interrupted INDR: FUSE 1.6.0 predates the MEMPTR = PC+1 and flag findings",
    ),
    (
        "edbb_1",
        "interrupted OTDR: FUSE 1.6.0 predates the MEMPTR = PC+1 and flag findings",
    ),
];
const EXPECTED_CASES: usize = 1356;

/// The thirteen 16-bit values of the register line, in file order (DOC).
const REGISTER_NAMES: [&str; 13] = [
    "AF", "BC", "DE", "HL", "AF'", "BC'", "DE'", "HL'", "IX", "IY", "SP", "PC", "MEMPTR",
];

/// Memory not set by a case holds this pattern, by address mod 4. No case reads
/// such memory (DATA), so the choice changes no result.
const FILL_PATTERN: [u8; 4] = [0xDE, 0xAD, 0xBE, 0xEF];

const END: &str = "-1";
const EVENT_TYPES: [&str; 6] = ["MR", "MW", "MC", "PR", "PW", "PC"];
const CONTENTION_TYPES: [&str; 2] = ["MC", "PC"];

/// Bytes stored at `address` and the addresses after it.
struct MemoryBlock {
    address: u16,
    data: Vec<u8>,
}

/// One bus event of an expected result: time, type, address or port, byte.
#[allow(dead_code)] // parsed and kept, not compared
struct FuseEvent {
    time: u64,
    kind: String,
    address: u16,
    value: Option<u8>, // None for the contention types, MC and PC
}

/// The register line and the seven-value line shared by both files.
struct MachineState {
    registers: [u16; 13], // thirteen values, in REGISTER_NAMES order
    i: u8,
    r: u8,
    iff1: u8,
    iff2: u8,
    im: u8,
    halted: u8,
    t_states: u64, // tests.in: the count to run; tests.expected: the count run
}

/// One case of `tests.in`: the machine before the run.
struct FuseCase {
    name: String,
    state: MachineState,
    memory: Vec<MemoryBlock>,
}

/// One result of `tests.expected`: the machine after the run, and its events.
#[allow(dead_code)] // name and events are kept, not compared
struct FuseExpected {
    name: String,
    events: Vec<FuseEvent>,
    state: MachineState,
    memory: Vec<MemoryBlock>,
}

fn hex(field: &str) -> Result<u32, String> {
    u32::from_str_radix(field, 16).map_err(|_| format!("bad hex value {field:?}"))
}

fn decimal(field: &str) -> Result<u64, String> {
    field
        .parse::<u64>()
        .map_err(|_| format!("bad decimal value {field:?}"))
}

fn parse_registers(line: &str) -> Result<[u16; 13], String> {
    let fields: Vec<&str> = line.split_whitespace().collect();
    if fields.len() != REGISTER_NAMES.len() {
        return Err(format!(
            "expected {} register values, got {line:?}",
            REGISTER_NAMES.len()
        ));
    }
    let mut registers = [0u16; 13];
    for (register, field) in registers.iter_mut().zip(fields) {
        *register = hex(field)? as u16;
    }
    Ok(registers)
}

fn parse_state(register_line: &str, state_line: &str) -> Result<MachineState, String> {
    let fields: Vec<&str> = state_line.split_whitespace().collect();
    if fields.len() != 7 {
        return Err(format!(
            "expected seven values (I R IFF1 IFF2 IM halted T), got {state_line:?}"
        ));
    }
    Ok(MachineState {
        registers: parse_registers(register_line)?,
        i: hex(fields[0])? as u8,
        r: hex(fields[1])? as u8,
        iff1: decimal(fields[2])? as u8,
        iff2: decimal(fields[3])? as u8,
        im: decimal(fields[4])? as u8,
        halted: decimal(fields[5])? as u8,
        t_states: decimal(fields[6])?,
    })
}

fn parse_memory_line(line: &str) -> Result<MemoryBlock, String> {
    let fields: Vec<&str> = line.split_whitespace().collect();
    if fields.len() < 2 || fields[fields.len() - 1] != END {
        return Err(format!(
            "a memory line is an address, bytes, then -1: {line:?}"
        ));
    }
    let data = fields[1..fields.len() - 1]
        .iter()
        .map(|field| hex(field).map(|value| value as u8))
        .collect::<Result<_, _>>()?;
    Ok(MemoryBlock {
        address: hex(fields[0])? as u16,
        data,
    })
}

fn parse_event(line: &str) -> Result<FuseEvent, String> {
    let fields: Vec<&str> = line.split_whitespace().collect();
    if fields.len() < 3 || !EVENT_TYPES.contains(&fields[1]) {
        return Err(format!("unrecognised event line: {line:?}"));
    }
    let (time, kind, address) = (decimal(fields[0])?, fields[1], hex(fields[2])? as u16);
    let expected_fields = if CONTENTION_TYPES.contains(&kind) {
        3
    } else {
        4
    };
    if fields.len() != expected_fields {
        return Err(format!(
            "event {kind} takes {expected_fields} fields: {line:?}"
        ));
    }
    let value = if expected_fields == 4 {
        Some(hex(fields[3])? as u8)
    } else {
        None
    };
    Ok(FuseEvent {
        time,
        kind: kind.to_string(),
        address,
        value,
    })
}

/// Parse the text of `tests.in` into its cases, in file order.
fn parse_tests_in(text: &str) -> Result<Vec<FuseCase>, String> {
    let mut lines = text.lines();
    let mut cases = Vec::new();
    while let Some(line) = lines.next() {
        let name = line.trim();
        if name.is_empty() {
            continue; // blank lines may come between cases
        }
        let ends_inside = || format!("tests.in ends inside case {name:?}");
        let register_line = lines.next().ok_or_else(ends_inside)?;
        let state_line = lines.next().ok_or_else(ends_inside)?;
        let mut memory = Vec::new();
        loop {
            let memory_line = lines.next().ok_or_else(ends_inside)?;
            if memory_line.trim() == END {
                break;
            }
            memory.push(parse_memory_line(memory_line)?);
        }
        cases.push(FuseCase {
            name: name.to_string(),
            state: parse_state(register_line, state_line)?,
            memory,
        });
    }
    Ok(cases)
}

/// Split `tests.expected` into results, each a run of non-blank lines.
fn split_results(text: &str) -> Vec<Vec<&str>> {
    let mut results = Vec::new();
    let mut current = Vec::new();
    for line in text.lines() {
        if !line.trim().is_empty() {
            current.push(line);
        } else if !current.is_empty() {
            results.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        results.push(current);
    }
    results
}

/// Parse the text of `tests.expected` into its results, keyed by case name.
fn parse_tests_expected(text: &str) -> Result<HashMap<String, FuseExpected>, String> {
    let mut expected = HashMap::new();
    for result in split_results(text) {
        let name = result[0].trim().to_string();
        let rest = &result[1..];
        // Event lines, and only they, begin with a space (DATA).
        let event_count = rest.iter().take_while(|line| line.starts_with(' ')).count();
        let events = rest[..event_count]
            .iter()
            .map(|line| parse_event(line))
            .collect::<Result<_, _>>()?;
        let rest = &rest[event_count..];
        if rest.len() < 2 {
            return Err(format!(
                "tests.expected result {name:?} lacks its register lines"
            ));
        }
        let state = parse_state(rest[0], rest[1])?;
        let memory = rest[2..]
            .iter()
            .map(|line| parse_memory_line(line))
            .collect::<Result<_, _>>()?;
        if expected.contains_key(&name) {
            return Err(format!("tests.expected lists {name:?} twice"));
        }
        expected.insert(
            name.clone(),
            FuseExpected {
                name,
                events,
                state,
                memory,
            },
        );
    }
    Ok(expected)
}

/// Read `tests.in` and `tests.expected` from `directory`, paired by case name.
///
/// The pairs follow `tests.in` order. A case with no result is an error.
fn load_suite(directory: &Path) -> Result<Vec<(FuseCase, FuseExpected)>, String> {
    let read = |name: &str| {
        std::fs::read_to_string(directory.join(name))
            .map_err(|error| format!("{}: {error}", directory.join(name).display()))
    };
    let cases = parse_tests_in(&read("tests.in")?)?;
    let mut results = parse_tests_expected(&read("tests.expected")?)?;
    let missing: Vec<&str> = cases
        .iter()
        .filter(|case| !results.contains_key(&case.name))
        .map(|case| case.name.as_str())
        .collect();
    if let Some(first) = missing.first() {
        return Err(format!(
            "tests.expected lacks {} case(s), first {first:?}",
            missing.len()
        ));
    }
    Ok(cases
        .into_iter()
        .map(|case| {
            let result = results.remove(&case.name).expect("checked above");
            (case, result)
        })
        .collect())
}

/// The machine: flat 64 KiB, and ports that read back their high byte.
struct FuseHost {
    memory: Box<[u8; 0x10000]>,
}

impl Bus for FuseHost {
    fn read_byte(&mut self, addr: u16) -> u8 {
        self.memory[usize::from(addr)]
    }

    fn write_byte(&mut self, addr: u16, value: u8) {
        self.memory[usize::from(addr)] = value;
    }

    /// A port read returns the port address's high byte (DATA).
    fn read_port(&mut self, addr: u16) -> u8 {
        (addr >> 8) as u8
    }

    fn write_port(&mut self, _addr: u16, _value: u8) {}
}

fn fresh_memory(blocks: &[MemoryBlock]) -> Box<[u8; 0x10000]> {
    let mut memory = Box::new([0u8; 0x10000]);
    for (index, byte) in memory.iter_mut().enumerate() {
        *byte = FILL_PATTERN[index % FILL_PATTERN.len()];
    }
    for block in blocks {
        for (offset, &value) in block.data.iter().enumerate() {
            memory[usize::from(block.address.wrapping_add(offset as u16))] = value;
        }
    }
    memory
}

fn cpu_state(state: &MachineState) -> CpuState {
    let [af, bc, de, hl, af_alt, bc_alt, de_alt, hl_alt, ix, iy, sp, pc, memptr] = state.registers;
    CpuState {
        a: (af >> 8) as u8,
        f: af as u8,
        b: (bc >> 8) as u8,
        c: bc as u8,
        d: (de >> 8) as u8,
        e: de as u8,
        h: (hl >> 8) as u8,
        l: hl as u8,
        ix,
        iy,
        sp,
        pc,
        wz: memptr,
        i: state.i,
        r: state.r,
        iff1: state.iff1 != 0,
        iff2: state.iff2 != 0,
        im: state.im,
        af_alt,
        bc_alt,
        de_alt,
        hl_alt,
        halted: state.halted != 0,
        ..CpuState::default()
    }
}

fn registers(state: &CpuState) -> [u16; 13] {
    [
        (u16::from(state.a) << 8) | u16::from(state.f),
        (u16::from(state.b) << 8) | u16::from(state.c),
        (u16::from(state.d) << 8) | u16::from(state.e),
        (u16::from(state.h) << 8) | u16::from(state.l),
        state.af_alt,
        state.bc_alt,
        state.de_alt,
        state.hl_alt,
        state.ix,
        state.iy,
        state.sp,
        state.pc,
        state.wz,
    ]
}

/// Run `case` on a fresh machine and list how it differs from `expected`.
///
/// An empty list means the case passes.
fn run_case(case: &FuseCase, expected: &FuseExpected) -> Result<Vec<String>, String> {
    let mut cpu = Z80::new(FuseHost {
        memory: fresh_memory(&case.memory),
    });
    cpu.restore_state(&cpu_state(&case.state));

    // Whole instructions until at least the requested count has elapsed (DOC).
    let mut t_states: u64 = 0;
    while t_states < case.state.t_states {
        t_states += u64::from(
            cpu.step()
                .map_err(|fault| format!("{}: {fault}", case.name))?,
        );
    }

    let final_state = cpu.capture_state();
    let want = &expected.state;
    let mut differences = Vec::new();
    for ((name, got), wanted) in REGISTER_NAMES
        .iter()
        .zip(registers(&final_state))
        .zip(want.registers)
    {
        if got != wanted {
            differences.push(format!("{name} {got:04x}, expected {wanted:04x}"));
        }
    }
    for (name, got, wanted, width) in [
        ("I", final_state.i, want.i, 2),
        ("R", final_state.r, want.r, 2),
        ("IFF1", u8::from(final_state.iff1), want.iff1, 1),
        ("IFF2", u8::from(final_state.iff2), want.iff2, 1),
        ("IM", final_state.im, want.im, 1),
        ("halted", u8::from(final_state.halted), want.halted, 1),
    ] {
        if got != wanted {
            differences.push(format!("{name} {got:0width$x}, expected {wanted:0width$x}"));
        }
    }
    if t_states != want.t_states {
        differences.push(format!("T-states {t_states}, expected {}", want.t_states));
    }
    for block in &expected.memory {
        for (offset, &wanted) in block.data.iter().enumerate() {
            let address = block.address.wrapping_add(offset as u16);
            let got = cpu.bus.memory[usize::from(address)];
            if got != wanted {
                differences.push(format!(
                    "memory {address:04x} = {got:02x}, expected {wanted:02x}"
                ));
            }
        }
    }
    Ok(differences)
}

fn main() -> ExitCode {
    let Some(dir) = std::env::args().nth(1).map(PathBuf::from) else {
        eprintln!("usage: z80-fuse <dir holding tests.in and tests.expected>");
        return ExitCode::from(2);
    };
    let suite = match load_suite(&dir) {
        Ok(suite) => suite,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::from(2);
        }
    };
    if suite.len() != EXPECTED_CASES {
        eprintln!(
            "error: expected {EXPECTED_CASES} cases (FUSE 1.6.0), found {}",
            suite.len()
        );
        return ExitCode::from(2);
    }
    let started = std::time::Instant::now();
    let (mut agreed, mut expected_divergences, mut unexpected) = (0usize, 0usize, 0usize);
    for (case, expected) in &suite {
        let differences = match run_case(case, expected) {
            Ok(differences) => differences,
            Err(error) => {
                eprintln!("error: {error}");
                return ExitCode::from(2);
            }
        };
        let known = KNOWN_DIVERGENCES
            .iter()
            .find(|(name, _)| *name == case.name);
        match (differences.is_empty(), known) {
            (true, None) => agreed += 1,
            (false, Some((_, reason))) => {
                expected_divergences += 1;
                println!("expected divergence {}: {reason}", case.name);
            }
            (true, Some(_)) => {
                unexpected += 1;
                println!(
                    "UNEXPECTED AGREEMENT {}: FUSE and this core now agree; review the known list",
                    case.name
                );
            }
            (false, None) => {
                unexpected += 1;
                println!("DIVERGENCE {}: {}", case.name, differences.join("; "));
            }
        }
    }
    println!(
        "FUSE 1.6.0: {agreed} agree, {expected_divergences} expected divergences, {unexpected} unexpected, of {} cases ({:.2} s)",
        suite.len(),
        started.elapsed().as_secs_f64()
    );
    if unexpected == 0 && expected_divergences == KNOWN_DIVERGENCES.len() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
