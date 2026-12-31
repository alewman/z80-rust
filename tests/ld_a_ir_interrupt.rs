// SPDX-License-Identifier: MIT
//! LD A,I and LD A,R with an interrupt accepted straight after them.
//!
//! Transcribed from z80-python's `tests/test_ld_a_ir_interrupt.py`. Zilog UM0080
//! (UM008011-0816), p. 94 and 95: "If an interrupt occurs during execution of this instruction,
//! the Parity flag contains a 0." What an NMI does is the reference's choice
//! (`docs/interrupt-lifecycle.md` there).

use z80_rust::conformance::state_from_json;
use z80_rust::{Bus, CpuState, Z80};

const PV: u8 = 0x04;
const LD_A_I: &[u8] = &[0xED, 0x57];
/// S, Y and X of A9h; P/V; C kept.
const F_AFTER: u8 = 0xA8 | PV | 0x01;

struct Flat(Vec<u8>);

impl Bus for Flat {
    fn read_byte(&mut self, addr: u16) -> u8 {
        self.0[usize::from(addr)]
    }
    fn write_byte(&mut self, addr: u16, value: u8) {
        self.0[usize::from(addr)] = value;
    }
    fn read_port(&mut self, _addr: u16) -> u8 {
        0xFF
    }
    fn write_port(&mut self, _addr: u16, _value: u8) {}
}

/// IFF2 set, so that P/V reads 1; I, and R where LD A,R reads it, A9h.
fn start() -> CpuState {
    CpuState {
        sp: 0x8000,
        i: 0xA9,
        r: 0xA7,
        f: 0x01,
        iff1: true,
        iff2: true,
        im: 1,
        ..CpuState::default()
    }
}

fn machine(program: &[u8], state: &CpuState) -> Z80<Flat> {
    let mut memory = vec![0; 0x10000];
    memory[..program.len()].copy_from_slice(program);
    memory[0x38] = 0xF5; // PUSH AF: the handler saves the F it sees
    memory[0xA9FF] = 0x38;
    let mut cpu = Z80::new(Flat(memory));
    cpu.restore_state(state);
    cpu
}

fn accept(cpu: &mut Z80<Flat>) -> u32 {
    cpu.request_maskable_interrupt(0xFF);
    let t_states = cpu.step().unwrap();
    assert_eq!(cpu.pc, 0x38);
    t_states
}

#[test]
fn an_interrupt_straight_after_clears_pv_and_no_more() {
    let programs: [&[u8]; 4] = [
        LD_A_I,
        &[0xED, 0x5F],
        &[0xFD, 0xED, 0x57],
        &[0xDD, 0xDD, 0xED, 0x5F],
    ];
    for program in programs {
        for (im, t_states) in [(0, 13), (1, 13), (2, 19)] {
            let r = 0xA7 - program.len() as u8 + 2; // LD A,R reads R after its own fetches
            let mut cpu = machine(program, &CpuState { im, r, ..start() });
            cpu.step().unwrap();
            let before = cpu.capture_state();
            assert_eq!(
                (before.a, before.f, before.after_ld_a_ir, before.ei_delay),
                (0xA9, F_AFTER, true, 0)
            );
            assert_eq!(accept(&mut cpu), t_states);
            let after = cpu.capture_state();
            assert_eq!(
                (after.a, after.f, after.after_ld_a_ir),
                (0xA9, F_AFTER & !PV, false)
            );
            cpu.step().unwrap();
            assert_eq!(cpu.bus.0[usize::from(cpu.sp)], F_AFTER & !PV);
        }
    }
}

#[test]
fn one_instruction_later_pv_stays() {
    let between: [&[u8]; 5] = [&[0], &[0xDD, 0], &[0xFB, 0], &[0x18, 0], &[0xED, 0x47]];
    for between in between {
        let mut cpu = machine(&[LD_A_I, between].concat(), &start());
        cpu.step().unwrap();
        while usize::from(cpu.pc) < 2 + between.len() {
            cpu.step().unwrap();
            assert!(!cpu.capture_state().after_ld_a_ir);
        }
        accept(&mut cpu);
        assert_eq!(cpu.capture_state().f, F_AFTER);
    }
}

#[test]
fn an_nmi_leaves_pv_and_ends_the_boundary() {
    let mut cpu = machine(LD_A_I, &start());
    cpu.step().unwrap();
    cpu.request_non_maskable_interrupt();
    cpu.request_maskable_interrupt(0xFF);
    assert_eq!(cpu.step(), Ok(11));
    let after = cpu.capture_state();
    assert_eq!(
        (after.pc, after.f, after.iff2, after.after_ld_a_ir),
        (0x66, F_AFTER, true, false)
    );
}

#[test]
fn reset_and_halt_end_the_boundary() {
    let mut cpu = machine(LD_A_I, &start());
    cpu.step().unwrap();
    cpu.request_reset();
    cpu.step().unwrap();
    assert!(!cpu.capture_state().after_ld_a_ir);
    cpu.clear_reset();
    cpu.restore_state(&CpuState {
        halted: true,
        after_ld_a_ir: true,
        ..start()
    });
    cpu.step().unwrap();
    assert!(!cpu.capture_state().after_ld_a_ir);
}

#[test]
fn a_state_holds_the_delay_and_the_boundary_apart() {
    for (ei_delay, after_ld_a_ir) in [(0, false), (0, true), (1, false), (1, true)] {
        let state = CpuState {
            ei_delay,
            after_ld_a_ir,
            f: PV,
            ..start()
        };
        let mut cpu = machine(LD_A_I, &start()); // over a boundary of the other kind
        cpu.step().unwrap();
        cpu.bus.0[0] = 0;
        cpu.restore_state(&state);
        assert_eq!(cpu.capture_state(), state);
        cpu.request_maskable_interrupt(0xFF);
        assert_eq!(cpu.step(), Ok(if ei_delay == 1 { 4 } else { 13 }));
        let cleared = after_ld_a_ir && ei_delay == 0;
        assert_eq!(cpu.capture_state().f, if cleared { 0 } else { PV });
    }
}

#[test]
fn the_instruction_only_entry_point_ends_the_boundary_too() {
    let mut cpu = machine(&[0xED, 0x57, 0], &start());
    cpu.decode_and_execute().unwrap();
    assert!(cpu.capture_state().after_ld_a_ir);
    cpu.decode_and_execute().unwrap();
    accept(&mut cpu);
    assert_eq!(cpu.capture_state().f, F_AFTER);
}

/// JSON written before the field reads as false, and a state without the mark writes none.
#[test]
fn json_names_it_only_where_it_is_set() {
    for after_ld_a_ir in [false, true] {
        let state = CpuState {
            after_ld_a_ir,
            ..start()
        };
        let mut text = String::new();
        state.write_json(&mut text);
        assert_eq!(text.contains("after_ld_a_ir"), after_ld_a_ir);
        let value = serde_json::from_str(&text).unwrap();
        assert_eq!(state_from_json(&value, "state", false), Ok(state));
    }
    let partial = serde_json::json!({ "a": 1 });
    assert!(state_from_json(&partial, "state", false).is_err());
    let read = state_from_json(&partial, "state", true).unwrap();
    assert!(!read.after_ld_a_ir);
}
