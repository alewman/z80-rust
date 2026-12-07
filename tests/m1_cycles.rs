// SPDX-License-Identifier: MIT
//! The optional `read_m1(address, kind)` hook: every M1 cycle, and only M1 cycles.
//!
//! Transcribed from z80-python's `tests/test_m1_cycles.py` at `5434349` (branch
//! `m1-fetch-hook-rebased`). Each test runs a short program on a host whose `read_m1`
//! logs `M1(kind, address)` into the same list as its memory and port accesses, so a test
//! reads the whole bus story of a step in order. The Python tests of the debugger's access
//! tracking and of the constructor's validation have no counterpart here (z80-rust has no
//! debugger module, and a trait method cannot be passed wrongly).

use std::collections::HashMap;

use z80_rust::{Bus, M1Cycle, Z80};

const FETCH: M1Cycle = M1Cycle::Fetch;
const HALT: M1Cycle = M1Cycle::Halt;
const NMI: M1Cycle = M1Cycle::Nmi;
const ACKNOWLEDGE: M1Cycle = M1Cycle::Acknowledge;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Entry {
    R(u16, u8),
    W(u16, u8),
    In(u16, u8),
    Out(u16, u8),
    M1(M1Cycle, u16),
}

/// The reference's `LoggingCPU` (without a hook) and `M1Host` (with one).
struct Host {
    memory: Vec<u8>,
    log: Vec<Entry>,
    hooked: bool,
}

impl Bus for Host {
    fn read_byte(&mut self, addr: u16) -> u8 {
        let value = self.memory[usize::from(addr)];
        self.log.push(Entry::R(addr, value));
        value
    }
    fn write_byte(&mut self, addr: u16, value: u8) {
        self.memory[usize::from(addr)] = value;
        self.log.push(Entry::W(addr, value));
    }
    fn read_port(&mut self, addr: u16) -> u8 {
        let value = 0xFF;
        self.log.push(Entry::In(addr, value));
        value
    }
    fn write_port(&mut self, addr: u16, value: u8) {
        self.log.push(Entry::Out(addr, value));
    }
    fn has_read_m1(&self) -> bool {
        self.hooked
    }
    fn read_m1(&mut self, addr: u16, kind: M1Cycle) -> u8 {
        self.log.push(Entry::M1(kind, addr));
        self.memory[usize::from(addr)]
    }
}

fn hex(text: &str) -> Vec<u8> {
    let digits: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(&pair.iter().collect::<String>(), 16).unwrap())
        .collect()
}

fn m1_host(program: &[u8], origin: u16) -> Z80<Host> {
    let mut memory = vec![0; 0x10000];
    memory[usize::from(origin)..usize::from(origin) + program.len()].copy_from_slice(program);
    let mut cpu = Z80::new(Host {
        memory,
        log: Vec::new(),
        hooked: true,
    });
    cpu.pc = origin;
    cpu.sp = 0xF000;
    cpu
}

fn plain_host(program: &[u8]) -> Z80<Host> {
    let mut cpu = m1_host(program, 0);
    cpu.bus.hooked = false;
    cpu.pc = 0;
    cpu.sp = 0;
    cpu
}

fn m1_cycles(cpu: &Z80<Host>) -> Vec<(M1Cycle, u16)> {
    cpu.bus
        .log
        .iter()
        .filter_map(|entry| match entry {
            Entry::M1(kind, address) => Some((*kind, *address)),
            _ => None,
        })
        .collect()
}

fn reads(cpu: &Z80<Host>) -> Vec<u16> {
    cpu.bus
        .log
        .iter()
        .filter_map(|entry| match entry {
            Entry::R(address, _) => Some(*address),
            _ => None,
        })
        .collect()
}

#[test]
fn each_opcode_and_prefix_byte_is_one_fetch_and_operands_are_reads() {
    let cases: [(&str, &[u16], &[u16]); 9] = [
        ("00", &[0], &[]),                   // NOP: one opcode fetch
        ("3e42", &[0], &[1]),                // LD A,n: the operand is a data read
        ("cb00", &[0, 1], &[]),              // RLC B: CB prefix and opcode
        ("ed44", &[0, 1], &[]),              // NEG: ED prefix and opcode
        ("dd210010", &[0, 1], &[2, 3]),      // LD IX,nn: DD prefix and opcode, two operands
        ("fd210010", &[0, 1], &[2, 3]),      // LD IY,nn
        ("fddd210010", &[0, 1, 2], &[3, 4]), // a stray FD is its own M1 (Young 3.7)
        ("dded44", &[0, 1, 2], &[]),         // DD before ED is a stray prefix
        ("dd7e05", &[0, 1], &[2, 0x1005]),   // LD A,(IX+5): displacement is a data read
    ];
    for (program, fetches, data) in cases {
        let mut cpu = m1_host(&hex(program), 0);
        cpu.ix = 0x1000;
        cpu.step().unwrap();
        let want: Vec<(M1Cycle, u16)> = fetches.iter().map(|a| (FETCH, *a)).collect();
        assert_eq!(m1_cycles(&cpu), want, "{program}");
        assert_eq!(reads(&cpu), data, "{program}");
    }
}

#[test]
fn index_cb_fourth_byte_is_read_outside_m1() {
    // DD CB d op: two M1 cycles; d and op are ordinary reads (UM0080 p. 217's
    // 23 (4, 4, 3, 5, 4, 3); Young 6.1: R advances by 2).
    for prefix in ["dd", "fd"] {
        let mut cpu = m1_host(&hex(&format!("{prefix}cb0506")), 0); // RLC (IX+5)
        cpu.ix = 0x1000;
        cpu.iy = 0x1000;
        cpu.step().unwrap();
        assert_eq!(
            cpu.bus.log,
            [
                Entry::M1(FETCH, 0),
                Entry::M1(FETCH, 1),
                Entry::R(2, 0x05),
                Entry::R(3, 0x06),
                Entry::R(0x1005, 0),
                Entry::W(0x1005, 0),
            ]
        );
        assert_eq!(cpu.r, 2);
    }
}

#[test]
fn repeating_block_instruction_fetches_both_bytes_on_every_repeat() {
    let mut cpu = m1_host(&hex("edb0"), 0); // LDIR, BC=2
    cpu.b = 0;
    cpu.c = 2;
    cpu.h = 0x20;
    cpu.l = 0;
    cpu.d = 0x30;
    cpu.e = 0;
    cpu.step().unwrap();
    cpu.step().unwrap();
    assert_eq!(
        m1_cycles(&cpu),
        [(FETCH, 0), (FETCH, 1), (FETCH, 0), (FETCH, 1)]
    );
}

#[test]
fn halt_fetches_once_then_reports_one_halt_cycle_per_idle_step() {
    let mut cpu = m1_host(&hex("76"), 0x0100);
    assert_eq!(cpu.step(), Ok(4)); // HALT itself: an ordinary opcode fetch
    assert_eq!((cpu.halted, cpu.pc), (true, 0x0101));
    for _ in 0..3 {
        assert_eq!(cpu.step(), Ok(4));
    }
    // Each idle cycle re-fetches the HALT opcode, data ignored (UM0080 p. 14).
    assert_eq!(
        m1_cycles(&cpu),
        [
            (FETCH, 0x0100),
            (HALT, 0x0100),
            (HALT, 0x0100),
            (HALT, 0x0100)
        ]
    );
    assert!(cpu.bus.log.iter().all(|e| matches!(e, Entry::M1(..))));
    assert_eq!(cpu.r, 4);
}

#[test]
fn nmi_response_is_one_nmi_cycle_at_pc_before_the_push() {
    let mut cpu = m1_host(&hex("00"), 0x1234);
    cpu.request_non_maskable_interrupt();
    assert_eq!(cpu.step(), Ok(11));
    assert_eq!(
        cpu.bus.log,
        [
            Entry::M1(NMI, 0x1234),
            Entry::W(0xEFFF, 0x12),
            Entry::W(0xEFFE, 0x34)
        ]
    );
    cpu.step().unwrap();
    assert_eq!(cpu.bus.log.last(), Some(&Entry::M1(FETCH, 0x0066)));
}

#[test]
fn nmi_waking_halt_reports_the_nmi_cycle_and_no_halt_cycle() {
    let mut cpu = m1_host(&hex("76"), 0x0200);
    cpu.step().unwrap();
    cpu.step().unwrap(); // one idle cycle
    cpu.request_non_maskable_interrupt();
    assert_eq!(cpu.step(), Ok(11));
    assert_eq!(
        m1_cycles(&cpu),
        [(FETCH, 0x0200), (HALT, 0x0200), (NMI, 0x0201)]
    );
}

#[test]
fn interrupt_acknowledge_is_one_cycle_in_every_mode() {
    for (mode, vector, t_states, target) in [
        (0u8, 0xCFu8, 13u32, 0x0008u16),
        (1, 0xFF, 13, 0x0038),
        (2, 0x40, 19, 0x3456),
    ] {
        let mut cpu = m1_host(&hex("00"), 0x0A50);
        cpu.bus.memory[0x2040] = 0x56; // IM 2 table entry at I:vector
        cpu.bus.memory[0x2041] = 0x34;
        cpu.i = 0x20;
        cpu.im = mode;
        cpu.iff1 = true;
        cpu.iff2 = true;
        cpu.request_maskable_interrupt(vector);
        assert_eq!(cpu.step(), Ok(t_states));
        assert_eq!(cpu.pc, target);
        // The acknowledge comes first, PC on the address bus (UM0080 Figure 9);
        // the IM 2 table is read through read_byte, as before.
        let mut want = vec![
            Entry::M1(ACKNOWLEDGE, 0x0A50),
            Entry::W(0xEFFF, 0x0A),
            Entry::W(0xEFFE, 0x50),
        ];
        if mode == 2 {
            want.push(Entry::R(0x2040, 0x56));
            want.push(Entry::R(0x2041, 0x34));
        }
        assert_eq!(cpu.bus.log, want, "IM {mode}");
    }
}

#[test]
fn reset_makes_no_m1_call() {
    let mut cpu = m1_host(&hex("00"), 0);
    cpu.request_reset();
    assert_eq!(cpu.step(), Ok(3));
    assert_eq!(cpu.bus.log, []);
}

#[test]
fn a_host_without_the_hook_sees_every_fetch_through_read_byte_as_before() {
    // Fetches, operands, HALT and the lifecycle cycles: the same read_byte
    // accesses, order, T-states and state as at 0.4.0.
    let program = hex("dd210010 ddcb0506 ed44 fb 76");
    let mut plain = plain_host(&program);
    plain.sp = 0xF000;
    plain.im = 1;
    let mut t_states: Vec<u32> = (0..6).map(|_| plain.step().unwrap()).collect(); // ... EI, HALT, one idle cycle
    plain.request_maskable_interrupt(0xFF);
    t_states.push(plain.step().unwrap());

    assert_eq!(t_states, [14, 23, 8, 4, 4, 4, 13]);
    let reads: Vec<Entry> = plain
        .bus
        .log
        .iter()
        .filter(|e| matches!(e, Entry::R(..)))
        .cloned()
        .collect();
    assert_eq!(
        reads,
        [
            Entry::R(0, 0xDD),
            Entry::R(1, 0x21),
            Entry::R(2, 0x00),
            Entry::R(3, 0x10),
            Entry::R(4, 0xDD),
            Entry::R(5, 0xCB),
            Entry::R(6, 0x05),
            Entry::R(7, 0x06),
            Entry::R(0x1005, 0x00),
            Entry::R(8, 0xED),
            Entry::R(9, 0x44),
            Entry::R(10, 0xFB),
            Entry::R(11, 0x76),
        ]
    );
    assert_eq!(plain.pc, 0x0038);
}

#[test]
fn a_hook_that_fetches_from_the_same_memory_changes_nothing_else() {
    let program = hex("dd210010 ddcb0506 ed44 cb11 fb 76 00");
    let mut machines = Vec::new();
    for hooked in [false, true] {
        let mut cpu = m1_host(&program, 0);
        cpu.bus.hooked = hooked;
        cpu.im = 1;
        let mut t_states: Vec<u32> = (0..7).map(|_| cpu.step().unwrap()).collect();
        cpu.request_maskable_interrupt(0xFF);
        t_states.push(cpu.step().unwrap());
        machines.push((cpu.capture_state(), t_states, cpu.bus.log.clone()));
    }
    let (plain_state, plain_t, plain_log) = &machines[0];
    let (hooked_state, hooked_t, hooked_log) = &machines[1];
    assert_eq!(hooked_state, plain_state);
    assert_eq!(hooked_t, plain_t);
    // Replace each FETCH by the read it stands for and drop the cycles that
    // read nothing: the result is the unhooked host's log exactly.
    let as_reads: Vec<Entry> = hooked_log
        .iter()
        .filter(|e| !matches!(e, Entry::M1(kind, _) if *kind != FETCH))
        .map(|e| match e {
            Entry::M1(_, address) => Entry::R(
                *address,
                program.get(usize::from(*address)).copied().unwrap_or(0),
            ),
            other => other.clone(),
        })
        .collect();
    assert_eq!(&as_reads, plain_log);
}

/// Opcode fetches and data reads of one address return different bytes, as on the
/// QSound Z80, which decodes the two with different keys.
struct KabukiStyleHost {
    opcodes: Vec<u8>,
    data: Vec<u8>,
}

impl Bus for KabukiStyleHost {
    fn read_byte(&mut self, addr: u16) -> u8 {
        self.data[usize::from(addr)]
    }
    fn write_byte(&mut self, addr: u16, value: u8) {
        self.data[usize::from(addr)] = value;
    }
    fn read_port(&mut self, _addr: u16) -> u8 {
        0xFF
    }
    fn write_port(&mut self, _addr: u16, _value: u8) {}
    fn has_read_m1(&self) -> bool {
        true
    }
    fn read_m1(&mut self, addr: u16, _kind: M1Cycle) -> u8 {
        self.opcodes[usize::from(addr)]
    }
}

#[test]
fn opcode_fetch_and_data_read_of_one_address_can_differ() {
    // Instructions at 0 (LD A,n), 2 (LD B,(IX+d)), 5 (LD A,(nn)), 8 (DD CB d op).
    // Every byte the CPU executes is in `opcodes`; every operand is in `data`.
    let mut opcodes = vec![0; 0x10000];
    let mut data = vec![0; 0x10000];
    let o = hex("3e00 dd4600 3a0000 ddcb0000");
    let d = hex("aa55 7711ff cc0000 eeee0346");
    opcodes[..o.len()].copy_from_slice(&o);
    data[..d.len()].copy_from_slice(&d);
    let mut cpu = Z80::new(KabukiStyleHost { opcodes, data });
    cpu.ix = 0x0003;

    cpu.step().unwrap(); // opcode 3E from `opcodes`, its operand data[1]
    assert_eq!(cpu.a, 0x55);
    cpu.step().unwrap(); // d = data[4] = 0xFF (-1), so B = data[IX - 1] = data[2]
    assert_eq!(cpu.b, 0x77);
    cpu.step().unwrap(); // nn = data[6..7] = 0000h, and A = data[0000h]
    assert_eq!(cpu.a, 0xAA);
    // DD CB from `opcodes`; d = data[10] = 3 and op = data[11] = 46h, BIT 0,(IX+3).
    // Had op come from `opcodes` (00h, RLC (IX+d)) it would have written memory.
    let data_before = cpu.bus.data.clone();
    cpu.step().unwrap();
    assert_eq!(cpu.pc, 12);
    assert_eq!(cpu.f.byte() & 0x40, 0x40); // Z: bit 0 of data[6] = 00h is clear
    assert_eq!(cpu.bus.data, data_before);
}

/// A board that counts M1 cycles of each kind (the ColecoVision's use).
struct Counting {
    memory: Vec<u8>,
    counts: HashMap<M1Cycle, u32>,
}

impl Bus for Counting {
    fn read_byte(&mut self, addr: u16) -> u8 {
        self.memory[usize::from(addr)]
    }
    fn write_byte(&mut self, addr: u16, value: u8) {
        self.memory[usize::from(addr)] = value;
    }
    fn read_port(&mut self, _addr: u16) -> u8 {
        0xFF
    }
    fn write_port(&mut self, _addr: u16, _value: u8) {}
    fn has_read_m1(&self) -> bool {
        true
    }
    fn read_m1(&mut self, addr: u16, kind: M1Cycle) -> u8 {
        *self.counts.entry(kind).or_insert(0) += 1;
        self.memory[usize::from(addr)]
    }
}

#[test]
fn a_board_counts_m1_cycles_of_each_kind_per_step() {
    // The ColecoVision's use: one wait state per M1 cycle, the acknowledges
    // counted apart so the board can choose (its C11).
    let mut memory = vec![0; 0x10000];
    memory[..6].copy_from_slice(&hex("dd2a0000 fb 76")); // LD IX,(nn); EI; HALT
    let mut cpu = Z80::new(Counting {
        memory,
        counts: HashMap::new(),
    });
    cpu.sp = 0xF000;
    cpu.im = 1;
    let mut per_step = Vec::new();
    for request in [None, None, None, None, Some("int"), Some("nmi")] {
        match request {
            Some("int") => cpu.request_maskable_interrupt(0xFF),
            Some("nmi") => cpu.request_non_maskable_interrupt(),
            _ => {}
        }
        let before = cpu.bus.counts.clone();
        cpu.step().unwrap();
        let mut made: Vec<(&str, u32)> = [FETCH, HALT, NMI, ACKNOWLEDGE]
            .iter()
            .map(|k| {
                (
                    k.name(),
                    cpu.bus.counts.get(k).copied().unwrap_or(0)
                        - before.get(k).copied().unwrap_or(0),
                )
            })
            .filter(|(_, n)| *n > 0)
            .collect();
        made.sort();
        per_step.push(made);
    }
    assert_eq!(
        per_step,
        [
            vec![("fetch", 2)],       // DD 2A
            vec![("fetch", 1)],       // EI
            vec![("fetch", 1)],       // HALT
            vec![("halt", 1)],        // idle
            vec![("acknowledge", 1)], // IM 1
            vec![("nmi", 1)],         // NMI at 0038h's first boundary
        ]
    );
}
