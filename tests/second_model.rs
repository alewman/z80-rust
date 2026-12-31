// SPDX-License-Identifier: MIT
//! A second, smaller Z80 beside the crate, on random programs with every request a host can make.
//!
//! The model shares no code with `src/` and is written another way: the ALU is a chain of full
//! adders, so C, H and overflow are carries that are seen and not worked out afterwards;
//! subtraction adds the complement; an instruction is the list of its machine cycles, so its
//! T-states and the place of each access in it are sums; DD and FD are a register the next
//! opcode uses for HL. Its rules are those of z80-python's pages (`docs/start-here.md`,
//! `undocumented-behavior.md`, `interrupt-lifecycle.md`, `issues/0001-m1-cycle-signal.md`) and of
//! the sections of Zilog's UM0080 and Young's "The Undocumented Z80 Documented" they name. Those
//! two were not open when it was written: the machine cycles are UM0080's as the writer knows
//! them.
//!
//! It cannot show that those rules are the chip's, only that the crate and a second reading of
//! them agree: on every field of `CpuState`, the T-states, and every access in its order.
//!
//! What the pages leave open is not judged: the model takes it over from the crate and goes on
//! ([`Open`]). A run of prefixes without an end is kept out of the streams.

use z80_rust::timing::{instruction_timing, AccessKind};
use z80_rust::{Bus, CpuState, Fault, M1Cycle, Z80};

const A: usize = 7; // the r table: B C D E H L (HL) A
const HL: u8 = 2; // the rp table: BC DE HL SP

/// A bus access: the four of a plain host, and the M1 cycles of one that asked for them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cycle {
    Read(u16),
    Write(u16, u8),
    In(u16),
    Out(u16, u8),
    M1(M1Cycle, u16),
}

/// The world outside: memory, ports whose value is a rule, and, for a hooked host, an opcode
/// image that differs from the memory data reads see (as a Kabuki's does).
#[derive(Clone)]
struct World {
    memory: Vec<u8>,
    hooked: bool,
    log: Vec<Cycle>,
}

impl World {
    fn opcode_at(&self, at: u16) -> u8 {
        let key = if self.hooked { (at >> 4) as u8 & 1 } else { 0 };
        self.memory[usize::from(at)] ^ key
    }
}

impl Bus for World {
    fn read_byte(&mut self, at: u16) -> u8 {
        self.log.push(Cycle::Read(at));
        self.memory[usize::from(at)]
    }
    fn write_byte(&mut self, at: u16, value: u8) {
        self.log.push(Cycle::Write(at, value));
        self.memory[usize::from(at)] = value;
    }
    fn read_port(&mut self, at: u16) -> u8 {
        self.log.push(Cycle::In(at));
        (at ^ (at >> 7)).wrapping_mul(0x9D) as u8
    }
    fn write_port(&mut self, at: u16, value: u8) {
        self.log.push(Cycle::Out(at, value));
    }
    fn has_read_m1(&self) -> bool {
        self.hooked
    }
    fn read_m1(&mut self, at: u16, kind: M1Cycle) -> u8 {
        self.log.push(Cycle::M1(kind, at));
        match kind {
            M1Cycle::Fetch => self.opcode_at(at),
            _ => 0xA5, // ignored, the page says
        }
    }
}

/// `bits` full adders in a row: the sum, and the carry out of each bit as that bit.
fn add_bits(x: u16, y: u16, mut carry: bool, bits: u32) -> (u16, u16) {
    let (mut sum, mut carries) = (0, 0);
    for bit in 0..bits {
        let (p, q) = (x >> bit & 1 == 1, y >> bit & 1 == 1);
        sum |= u16::from((p != q) != carry) << bit;
        carry = (p && q) || (p && carry) || (q && carry);
        carries |= u16::from(carry) << bit;
    }
    (sum, carries)
}

fn even_parity(value: u8) -> bool {
    (0..8).fold(true, |even, bit| even != (value >> bit & 1 == 1))
}

/// The eight flags as eight flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct F {
    s: bool,
    z: bool,
    y: bool,
    h: bool,
    x: bool,
    pv: bool,
    n: bool,
    c: bool,
}

impl F {
    fn new(byte: u8) -> F {
        let [c, n, pv, x, h, y, z, s] = [0, 1, 2, 3, 4, 5, 6, 7].map(|bit| byte >> bit & 1 == 1);
        #[rustfmt::skip]
        return F { s, z, y, h, x, pv, n, c };
    }
    fn byte(self) -> u8 {
        [
            self.s, self.z, self.y, self.h, self.x, self.pv, self.n, self.c,
        ]
        .into_iter()
        .fold(0, |byte, flag| byte << 1 | u8::from(flag))
    }
    fn xy(&mut self, bus: u8) {
        self.x = bus & 8 != 0;
        self.y = bus & 32 != 0;
    }
    fn szxy(&mut self, value: u8) {
        self.s = value >= 128;
        self.z = value == 0;
        self.xy(value);
    }
}

/// What the pages do not say about the step just made. The model takes these from the crate.
#[derive(Clone, Copy, Debug, Default)]
struct Open {
    /// WZ after an accepted NMI or maskable interrupt.
    wz: bool,
    /// Q after RESET.
    q: bool,
    /// Whether an EI's delay outlives an NMI accepted in it.
    ei_delay: bool,
    /// H and PV of an INIR, INDR, OTIR or OTDR that repeats: "corrected from B", not how.
    h_pv: bool,
}

struct Model {
    world: World,
    r: [u8; 8], // r[6] is never used
    f: F,
    index: [u16; 2], // IX, IY
    sp: u16,
    pc: u16,
    wz: u16,
    i: u8,
    refresh: u8,
    iff1: bool,
    iff2: bool,
    im: u8,
    other: [u16; 4], // AF' BC' DE' HL'
    q: u8,
    halted: bool,
    after_ei: bool,
    after_ir: bool, // LD A,I or LD A,R was the step before
    reset: bool,
    int: Option<u8>,
    nmi: bool,
    cmos: bool,
    erratum: bool,
    // of the step being made
    t: u32,
    places: Vec<u32>,
    bytes: Vec<u8>,
    prefix: Option<usize>,
    wrote_flags: bool,
    open: Open,
}

impl Model {
    fn new(world: World, cmos: bool, erratum: bool) -> Model {
        Model {
            world,
            r: [0; 8],
            f: F::default(),
            index: [0; 2],
            sp: 0,
            pc: 0,
            wz: 0,
            i: 0,
            refresh: 0,
            iff1: false,
            iff2: false,
            im: 0,
            other: [0; 4],
            q: 0,
            halted: false,
            after_ei: false,
            after_ir: false,
            reset: false,
            int: None,
            nmi: false,
            cmos,
            erratum,
            t: 0,
            places: Vec::new(),
            bytes: Vec::new(),
            prefix: None,
            wrote_flags: false,
            open: Open::default(),
        }
    }

    // ----- machine cycles: M1 is 4 T-states, memory 3, a port 4, and some last longer (`idle`)

    /// A memory access shows from its cycle's second T-state and a port's from its third. These two
    /// numbers are the only ones fitted to the table of access times; the rest of it are sums.
    fn place(&mut self, late: u32, length: u32) {
        self.places.push(self.t + 1 + late);
        self.t += length;
    }
    fn idle(&mut self, t_states: u32) {
        self.t += t_states;
    }
    fn fetch(&mut self) -> u8 {
        self.place(0, 4);
        self.count_m1();
        let value = if self.world.hooked {
            self.world.read_m1(self.pc, M1Cycle::Fetch)
        } else {
            self.world.read_byte(self.pc)
        };
        self.pc = self.pc.wrapping_add(1);
        self.bytes.push(value);
        value
    }
    /// R: seven bits that count M1 cycles, and an eighth that only LD R,A writes.
    fn count_m1(&mut self) {
        self.refresh = self.refresh / 128 * 128 + (self.refresh % 128 + 1) % 128;
    }
    fn read(&mut self, at: u16) -> u8 {
        self.place(0, 3);
        self.world.read_byte(at)
    }
    fn write(&mut self, at: u16, value: u8) {
        self.place(0, 3);
        self.world.write_byte(at, value);
    }
    fn port_in(&mut self, at: u16) -> u8 {
        self.place(1, 4);
        self.world.read_port(at)
    }
    fn port_out(&mut self, at: u16, value: u8) {
        self.place(1, 4);
        self.world.write_port(at, value);
    }
    fn next(&mut self) -> u8 {
        let value = self.read(self.pc);
        self.pc = self.pc.wrapping_add(1);
        self.bytes.push(value);
        value
    }
    fn next_word(&mut self) -> u16 {
        let low = self.next();
        u16::from_le_bytes([low, self.next()])
    }
    fn read_word(&mut self, at: u16) -> u16 {
        let low = self.read(at);
        u16::from_le_bytes([low, self.read(at.wrapping_add(1))])
    }
    fn write_word(&mut self, at: u16, value: u16) {
        let [low, high] = value.to_le_bytes();
        self.write(at, low);
        self.write(at.wrapping_add(1), high);
    }
    fn push(&mut self, value: u16) {
        for byte in value.to_be_bytes() {
            self.sp = self.sp.wrapping_sub(1);
            self.write(self.sp, byte);
        }
    }
    fn pop(&mut self) -> u16 {
        let value = self.read_word(self.sp);
        self.sp = self.sp.wrapping_add(2);
        value
    }

    // ----- registers

    fn plain_pair(&self, rp: u8) -> u16 {
        let at = usize::from(rp) * 2;
        u16::from_be_bytes([self.r[at], self.r[at + 1]])
    }
    fn set_plain_pair(&mut self, rp: u8, value: u16) {
        let at = usize::from(rp) * 2;
        [self.r[at], self.r[at + 1]] = value.to_be_bytes();
    }
    /// A pair as the instruction names it: after DD or FD, HL is IX or IY.
    fn pair(&self, rp: u8) -> u16 {
        match (rp, self.prefix) {
            (3, _) => self.sp,
            (HL, Some(which)) => self.index[which],
            _ => self.plain_pair(rp),
        }
    }
    fn set_pair(&mut self, rp: u8, value: u16) {
        match (rp, self.prefix) {
            (3, _) => self.sp = value,
            (HL, Some(which)) => self.index[which] = value,
            _ => self.set_plain_pair(rp, value),
        }
    }
    fn af(&self) -> u16 {
        u16::from_be_bytes([self.r[A], self.f.byte()])
    }
    fn set_af(&mut self, value: u16) {
        let [a, f] = value.to_be_bytes();
        self.r[A] = a;
        self.f = F::new(f);
    }
    /// A register that is not (HL); H and L are the index register's halves after a prefix.
    fn reg(&self, code: u8) -> u8 {
        match (code, self.prefix) {
            (4 | 5, Some(which)) => self.index[which].to_be_bytes()[usize::from(code - 4)],
            _ => self.r[usize::from(code)],
        }
    }
    fn set_reg(&mut self, code: u8, value: u8) {
        match (code, self.prefix) {
            (4 | 5, Some(which)) => {
                let mut halves = self.index[which].to_be_bytes();
                halves[usize::from(code - 4)] = value;
                self.index[which] = u16::from_be_bytes(halves);
            }
            _ => self.r[usize::from(code)] = value,
        }
    }
    /// The address of the (HL) operand: HL, or IX+d after a cycle for d and five T-states.
    fn operand_address(&mut self) -> u16 {
        if self.prefix.is_none() {
            return self.plain_pair(HL);
        }
        let d = self.next();
        self.idle(5);
        self.displaced(d)
    }
    fn displaced(&mut self, d: u8) -> u16 {
        let base = self.pair(HL);
        self.wz = if d < 128 {
            base.wrapping_add(u16::from(d))
        } else {
            base.wrapping_sub(256 - u16::from(d))
        };
        self.wz
    }
    fn operand(&mut self, code: u8) -> u8 {
        if code == 6 {
            let at = self.operand_address();
            self.read(at)
        } else {
            self.reg(code)
        }
    }

    // ----- the ALU

    fn sum8(&mut self, x: u8, y: u8, carry: bool) -> u8 {
        let (sum, carries) = add_bits(x.into(), y.into(), carry, 8);
        self.f.szxy(sum as u8);
        self.f.h = carries & 0x08 != 0;
        self.f.pv = (carries & 0x40 != 0) != (carries & 0x80 != 0);
        self.f.c = carries & 0x80 != 0;
        self.f.n = false;
        self.wrote_flags = true;
        sum as u8
    }
    /// x + NOT y + NOT borrow; H and C are borrows, the carries' opposites.
    fn difference8(&mut self, x: u8, y: u8, borrow: bool) -> u8 {
        let result = self.sum8(x, !y, !borrow);
        self.f.h = !self.f.h;
        self.f.c = !self.f.c;
        self.f.n = true;
        result
    }
    fn alu(&mut self, operation: u8, value: u8) {
        let (a, carry) = (self.r[A], self.f.c);
        self.r[A] = match operation {
            0 => self.sum8(a, value, false),
            1 => self.sum8(a, value, carry),
            2 => self.difference8(a, value, false),
            3 => self.difference8(a, value, carry),
            7 => {
                self.difference8(a, value, false);
                self.f.xy(value); // the operand is what stays on the bus
                a
            }
            _ => {
                let result = match operation {
                    4 => a & value,
                    5 => a ^ value,
                    _ => a | value,
                };
                self.parity_result(result);
                self.f.h = operation == 4;
                self.f.c = false;
                result
            }
        }
    }
    /// S, Z, Y, X and even parity of a result, H and N clear, C kept.
    fn parity_result(&mut self, value: u8) {
        self.f.szxy(value);
        self.f.pv = even_parity(value);
        self.f.h = false;
        self.f.n = false;
        self.wrote_flags = true;
    }
    fn step_by_one(&mut self, value: u8, down: bool) -> u8 {
        let carry = self.f.c;
        let result = if down {
            self.difference8(value, 1, false)
        } else {
            self.sum8(value, 1, false)
        };
        self.f.c = carry;
        result
    }
    fn sum16(&mut self, x: u16, y: u16, carry: bool) -> u16 {
        let (sum, carries) = add_bits(x, y, carry, 16);
        self.f.xy((sum >> 8) as u8);
        self.f.h = carries & 0x0800 != 0;
        self.f.c = carries & 0x8000 != 0;
        self.f.n = false;
        self.wrote_flags = true;
        sum
    }
    /// ADC and SBC HL: the same adders, and S, Z and overflow as well.
    fn long_sum16(&mut self, y: u16, subtract: bool) {
        let x = self.plain_pair(HL);
        let (y, carry) = if subtract {
            (!y, !self.f.c)
        } else {
            (y, self.f.c)
        };
        let sum = self.sum16(x, y, carry);
        self.f.s = sum >= 0x8000;
        self.f.z = sum == 0;
        // overflow: two operands of one sign and a sum of the other
        self.f.pv = (x >= 0x8000) == (y >= 0x8000) && (x >= 0x8000) != (sum >= 0x8000);
        if subtract {
            self.f.h = !self.f.h;
            self.f.c = !self.f.c;
            self.f.n = true;
        }
        self.wz = x.wrapping_add(1);
        self.set_plain_pair(HL, sum);
    }
    /// 6 for a low digit above 9 or H, 60h for a value above 99h or C, added or taken away.
    fn daa(&mut self) {
        let (a, was) = (self.r[A], self.f);
        let low = if a % 16 > 9 || was.h { 0x06 } else { 0 };
        let high = if a > 0x99 || was.c { 0x60 } else { 0 };
        let result = if was.n {
            self.difference8(a, low | high, false)
        } else {
            self.sum8(a, low | high, false)
        };
        self.f.pv = even_parity(result);
        self.f.c = high != 0;
        self.f.n = was.n;
        self.r[A] = result;
    }
    /// The eight of the rot table: the bit that leaves is C, and the kind says what comes in.
    fn shifted(&mut self, kind: u8, value: u8) -> u8 {
        let left = kind % 2 == 0;
        let out = if left { value >= 128 } else { value % 2 == 1 };
        let enters = match kind {
            0 | 1 => out,
            2 | 3 => self.f.c,
            5 => value >= 128, // SRA keeps the sign
            6 => true,         // SLL sets bit 0
            _ => false,
        };
        self.f.c = out;
        if left {
            value % 128 * 2 + u8::from(enters)
        } else {
            value / 2 + u8::from(enters) * 128
        }
    }
    /// CB's four quarters on a value; None where nothing is written back. `leak` is what BIT
    /// copies X and Y from.
    fn bit_operation(&mut self, op: u8, value: u8, leak: u8) -> Option<u8> {
        let (kind, mask) = (op >> 3 & 7, 1 << (op >> 3 & 7));
        match op >> 6 {
            0 => {
                let result = self.shifted(kind, value);
                self.parity_result(result);
                Some(result)
            }
            1 => {
                let set = value & mask != 0;
                self.f.s = set && kind == 7;
                self.f.z = !set;
                self.f.pv = !set;
                self.f.h = true;
                self.f.n = false;
                self.f.xy(leak);
                self.wrote_flags = true;
                None
            }
            2 => Some(value & !mask),
            _ => Some(value | mask),
        }
    }

    // ----- instructions

    fn condition(&self, code: u8) -> bool {
        let flag = [self.f.z, self.f.c, self.f.pv, self.f.s][usize::from(code / 2)];
        flag == (code % 2 == 1)
    }
    fn go(&mut self, target: u16) {
        self.wz = target;
        self.pc = target;
    }
    fn relative(&mut self, taken: bool) {
        let d = self.next();
        if taken {
            self.idle(5);
            let ahead = self.pc.wrapping_add(u16::from(d));
            self.go(if d < 128 {
                ahead
            } else {
                ahead.wrapping_sub(256)
            });
        }
    }
    /// WZ after a store of A: A above, the address's low byte plus one below.
    fn latch_a(&mut self, address: u16) {
        self.wz = u16::from_le_bytes([(address as u8).wrapping_add(1), self.r[A]]);
    }

    /// One instruction, its prefixes included.
    fn instruction(&mut self) {
        self.prefix = None;
        let mut op = self.fetch();
        while op == 0xDD || op == 0xFD {
            self.prefix = Some(usize::from(op == 0xFD));
            self.q = 0; // the prefix was an M1 cycle that wrote no flags
            op = self.fetch();
        }
        match op {
            0xED => {
                self.prefix = None;
                let op = self.fetch();
                self.ed(op);
            }
            0xCB if self.prefix.is_some() => {
                // d and the opcode are ordinary reads, the second with two T-states more
                let d = self.next();
                let op = self.next();
                self.idle(2);
                let at = self.displaced(d);
                let value = self.read(at);
                self.idle(1);
                if let Some(result) = self.bit_operation(op, value, (at >> 8) as u8) {
                    self.write(at, result);
                    if op % 8 != 6 {
                        self.r[usize::from(op % 8)] = result; // H and L themselves
                    }
                }
            }
            0xCB => {
                let op = self.fetch();
                if op % 8 == 6 {
                    let at = self.plain_pair(HL);
                    let value = self.read(at);
                    self.idle(1);
                    if let Some(result) = self.bit_operation(op, value, (self.wz >> 8) as u8) {
                        self.write(at, result);
                    }
                } else {
                    let value = self.reg(op % 8);
                    if let Some(result) = self.bit_operation(op, value, value) {
                        self.set_reg(op % 8, result);
                    }
                }
            }
            _ => {
                let (y, z) = (op >> 3 & 7, op & 7);
                match op >> 6 {
                    0 => self.quarter_0(op, y, z),
                    1 => self.load(op, y, z),
                    2 => {
                        let value = self.operand(z);
                        self.alu(y, value);
                    }
                    _ => self.quarter_3(op, y, z),
                }
            }
        }
        self.q = if self.wrote_flags { self.f.byte() } else { 0 };
    }

    fn load(&mut self, op: u8, y: u8, z: u8) {
        if op == 0x76 {
            self.halted = true;
        } else if y == 6 {
            let at = self.operand_address();
            self.write(at, self.r[usize::from(z)]); // beside (IX+d), H and L are themselves
        } else if z == 6 {
            self.r[usize::from(y)] = self.operand(6);
        } else {
            self.set_reg(y, self.reg(z));
        }
    }

    fn quarter_0(&mut self, op: u8, y: u8, z: u8) {
        let rp = y / 2;
        match z {
            0 => match y {
                0 => {}
                1 => {
                    let af = self.af();
                    self.set_af(self.other[0]);
                    self.other[0] = af;
                }
                2 => {
                    self.idle(1);
                    self.r[0] = self.r[0].wrapping_sub(1);
                    self.relative(self.r[0] != 0);
                }
                3 => self.relative(true),
                _ => self.relative(self.condition(y - 4)),
            },
            1 if y % 2 == 0 => {
                let value = self.next_word();
                self.set_pair(rp, value);
            }
            1 => {
                let base = self.pair(HL);
                self.idle(7);
                let sum = self.sum16(base, self.pair(rp), false);
                self.set_pair(HL, sum);
                self.wz = base.wrapping_add(1);
            }
            2 => match op {
                0x02 | 0x12 => {
                    let at = self.plain_pair(rp);
                    self.write(at, self.r[A]);
                    self.latch_a(at);
                }
                0x0A | 0x1A => {
                    let at = self.plain_pair(rp);
                    self.r[A] = self.read(at);
                    self.wz = at.wrapping_add(1);
                }
                0x32 => {
                    let at = self.next_word();
                    self.write(at, self.r[A]);
                    self.latch_a(at);
                }
                0x3A => {
                    let at = self.next_word();
                    self.r[A] = self.read(at);
                    self.wz = at.wrapping_add(1);
                }
                0x22 => self.store_pair(HL),
                _ => self.load_pair(HL),
            },
            3 => {
                self.idle(2);
                let by = if y % 2 == 0 { 1 } else { 0xFFFF };
                self.set_pair(rp, self.pair(rp).wrapping_add(by));
            }
            4 | 5 if y == 6 => {
                let at = self.operand_address();
                let value = self.read(at);
                self.idle(1);
                let result = self.step_by_one(value, z == 5);
                self.write(at, result);
            }
            4 | 5 => {
                let result = self.step_by_one(self.reg(y), z == 5);
                self.set_reg(y, result);
            }
            6 if y == 6 && self.prefix.is_some() => {
                let d = self.next(); // n is read while IX+d is added: five T-states, not eight
                let n = self.next();
                self.idle(2);
                let at = self.displaced(d);
                self.write(at, n);
            }
            6 => {
                let n = self.next();
                if y == 6 {
                    self.write(self.plain_pair(HL), n);
                } else {
                    self.set_reg(y, n);
                }
            }
            _ => self.accumulator(y),
        }
    }

    /// RLCA RRCA RLA RRA DAA CPL SCF CCF.
    fn accumulator(&mut self, y: u8) {
        self.wrote_flags = true;
        match y {
            0..=3 => {
                self.r[A] = self.shifted(y, self.r[A]);
                self.f.xy(self.r[A]);
                self.f.h = false;
                self.f.n = false;
            }
            4 => self.daa(),
            5 => {
                self.r[A] = !self.r[A];
                self.f.xy(self.r[A]);
                self.f.h = true;
                self.f.n = true;
            }
            _ => {
                let latch = if self.q == 0 { self.f.byte() } else { 0 };
                self.f.xy(self.r[A] | latch);
                self.f.h = y == 7 && self.f.c;
                self.f.c = y == 6 || !self.f.c;
                self.f.n = false;
            }
        }
    }

    fn store_pair(&mut self, rp: u8) {
        let at = self.next_word();
        self.write_word(at, self.pair(rp));
        self.wz = at.wrapping_add(1);
    }
    fn load_pair(&mut self, rp: u8) {
        let at = self.next_word();
        let value = self.read_word(at);
        self.set_pair(rp, value);
        self.wz = at.wrapping_add(1);
    }
    fn ret(&mut self) {
        let target = self.pop();
        self.go(target);
    }

    fn quarter_3(&mut self, op: u8, y: u8, z: u8) {
        match (z, op) {
            (0, _) => {
                self.idle(1);
                if self.condition(y) {
                    self.ret();
                }
            }
            (1, 0xC9) => self.ret(),
            (1, 0xD9) => {
                for rp in 0..3 {
                    let value = self.plain_pair(rp);
                    self.set_plain_pair(rp, self.other[usize::from(rp) + 1]);
                    self.other[usize::from(rp) + 1] = value;
                }
            }
            (1, 0xE9) => self.pc = self.pair(HL),
            (1, 0xF9) => {
                self.idle(2);
                self.sp = self.pair(HL);
            }
            (1, 0xF1) => {
                let value = self.pop();
                self.set_af(value);
            }
            (1, _) => {
                let value = self.pop();
                self.set_pair(y / 2, value);
            }
            (2, _) | (3, 0xC3) => {
                let target = self.next_word();
                self.wz = target;
                if z == 3 || self.condition(y) {
                    self.pc = target;
                }
            }
            (3, 0xD3) => {
                let n = self.next();
                let at = u16::from_be_bytes([self.r[A], n]);
                self.port_out(at, self.r[A]);
                self.latch_a(at);
            }
            (3, 0xDB) => {
                let n = self.next();
                let at = u16::from_be_bytes([self.r[A], n]);
                self.r[A] = self.port_in(at);
                self.wz = at.wrapping_add(1);
            }
            (3, 0xE3) => {
                let value = self.read_word(self.sp);
                self.idle(1);
                let [high, low] = self.pair(HL).to_be_bytes();
                self.write(self.sp.wrapping_add(1), high);
                self.write(self.sp, low);
                self.idle(2);
                self.set_pair(HL, value);
                self.wz = value;
            }
            (3, 0xEB) => {
                let de = self.plain_pair(1); // HL itself, prefix or not
                self.set_plain_pair(1, self.plain_pair(HL));
                self.set_plain_pair(HL, de);
            }
            (3, _) => {
                self.iff1 = op == 0xFB;
                self.iff2 = self.iff1;
                self.after_ei = self.iff1;
            }
            (4, _) | (5, 0xCD) => {
                let target = self.next_word();
                self.wz = target;
                if z == 5 || self.condition(y) {
                    self.idle(1);
                    self.push(self.pc);
                    self.pc = target;
                }
            }
            (5, _) => {
                self.idle(1);
                let value = if y == 6 { self.af() } else { self.pair(y / 2) };
                self.push(value);
            }
            (6, _) => {
                let n = self.next();
                self.alu(y, n);
            }
            _ => {
                self.idle(1);
                self.push(self.pc);
                self.go(u16::from(y) * 8);
            }
        }
    }

    fn ed(&mut self, op: u8) {
        let (y, z) = (op >> 3 & 7, op & 7);
        match (op >> 6, z) {
            (1, 0) => {
                let at = self.plain_pair(0);
                let value = self.port_in(at);
                self.parity_result(value);
                if y != 6 {
                    self.r[usize::from(y)] = value;
                }
                self.wz = at.wrapping_add(1);
            }
            (1, 1) => {
                let at = self.plain_pair(0);
                let nothing = if self.cmos { 0xFF } else { 0 };
                let value = if y == 6 {
                    nothing
                } else {
                    self.r[usize::from(y)]
                };
                self.port_out(at, value);
                self.wz = at.wrapping_add(1);
            }
            (1, 2) => {
                self.idle(7);
                self.long_sum16(self.pair(y / 2), y % 2 == 0);
            }
            (1, 3) if y % 2 == 0 => self.store_pair(y / 2),
            (1, 3) => self.load_pair(y / 2),
            (1, 4) => self.r[A] = self.difference8(0, self.r[A], false),
            (1, 5) => {
                self.ret();
                self.iff1 = self.iff2;
            }
            (1, 6) => self.im = [0, 0, 1, 2][usize::from(y % 4)],
            (1, _) => match y {
                0 => {
                    self.idle(1);
                    self.i = self.r[A];
                }
                1 => {
                    self.idle(1);
                    self.refresh = self.r[A];
                }
                2 | 3 => {
                    self.idle(1);
                    let value = if y == 2 { self.i } else { self.refresh };
                    self.parity_result(value);
                    self.f.pv = self.iff2;
                    self.r[A] = value;
                    self.after_ir = true;
                }
                4 | 5 => {
                    let at = self.plain_pair(HL);
                    let (a, m) = (self.r[A], self.read(at));
                    self.idle(4);
                    let (digit, result) = if y == 4 {
                        (m % 16, a % 16 * 16 + m / 16)
                    } else {
                        (m / 16, m % 16 * 16 + a % 16)
                    };
                    self.write(at, result);
                    self.r[A] = a / 16 * 16 + digit;
                    self.parity_result(self.r[A]);
                    self.wz = at.wrapping_add(1);
                }
                _ => {}
            },
            (2, 0..=3) if y >= 4 => self.block(z, y % 2 == 1, y >= 6),
            _ => {} // every other byte is a NOP of two M1 cycles
        }
    }

    /// LD, CP, IN and OUT, up or down, once or until done.
    fn block(&mut self, what: u8, down: bool, repeating: bool) {
        let by: u16 = if down { 0xFFFF } else { 1 };
        let hl = self.plain_pair(HL);
        self.set_plain_pair(HL, hl.wrapping_add(by));
        self.wrote_flags = true;
        let again = if what < 2 {
            let count = self.plain_pair(0).wrapping_sub(1);
            self.set_plain_pair(0, count);
            let value = self.read(hl);
            let on_the_bus;
            if what == 0 {
                let de = self.plain_pair(1);
                self.write(de, value);
                self.set_plain_pair(1, de.wrapping_add(by));
                self.idle(2);
                on_the_bus = self.r[A].wrapping_add(value);
                self.f.h = false;
                self.f.n = false;
            } else {
                self.idle(5);
                let carry = self.f.c;
                let result = self.difference8(self.r[A], value, false);
                self.f.c = carry;
                on_the_bus = result.wrapping_sub(u8::from(self.f.h));
                self.wz = self.wz.wrapping_add(by);
            }
            self.f.x = on_the_bus & 8 != 0;
            self.f.y = on_the_bus & 2 != 0;
            self.f.pv = count != 0;
            count != 0 && (what == 0 || !self.f.z)
        } else {
            self.idle(1);
            let port = self.plain_pair(0);
            let count = self.r[0].wrapping_sub(1);
            let (value, beside);
            if what == 2 {
                value = self.port_in(port);
                self.write(hl, value);
                self.wz = port.wrapping_add(by);
                beside = self.r[1].wrapping_add(by as u8);
                self.r[0] = count;
            } else {
                value = self.read(hl);
                self.r[0] = count; // B is counted before it is driven
                let port = self.plain_pair(0);
                self.port_out(port, value);
                self.wz = port.wrapping_add(by);
                beside = self.r[5];
            }
            let (sum, carries) = add_bits(value.into(), beside.into(), false, 8);
            self.f.szxy(count);
            self.f.h = carries & 0x80 != 0;
            self.f.c = self.f.h;
            self.f.n = value >= 128;
            self.f.pv = even_parity((sum as u8 % 8) ^ count);
            count != 0
        };
        if repeating && again {
            self.idle(5);
            self.pc = self.pc.wrapping_sub(2);
            self.wz = self.pc.wrapping_add(1);
            self.f.xy((self.pc >> 8) as u8);
            self.open.h_pv = what >= 2;
        }
    }

    // ----- between instructions

    /// The step's T-states, or the byte mode 0 cannot take.
    fn step(&mut self) -> Result<u32, u8> {
        self.t = 0;
        self.wrote_flags = false;
        self.open = Open::default();
        self.world.log.clear();
        self.places.clear();
        self.bytes.clear();
        if self.reset {
            self.pc = 0;
            (self.i, self.refresh, self.im) = (0, 0, 0);
            (self.iff1, self.iff2) = (false, false);
            (self.halted, self.after_ei, self.after_ir) = (false, false, false);
            self.open.q = true;
            return Ok(3);
        }
        if self.nmi {
            self.nmi = false;
            self.special_m1(M1Cycle::Nmi, self.pc);
            self.push(self.pc);
            self.iff2 = self.iff1 && !(self.erratum && self.after_ei);
            self.iff1 = false;
            self.halted = false;
            self.after_ir = false; // an NMI leaves P/V alone
            self.pc = 0x0066;
            self.open.wz = true;
            self.open.ei_delay = self.after_ei;
            return Ok(11);
        }
        if let (Some(vector), true, false) = (self.int, self.iff1, self.after_ei) {
            if self.im == 0 && vector & 0xC7 != 0xC7 {
                return Err(vector);
            }
            self.int = None;
            (self.iff1, self.iff2, self.halted) = (false, false, false);
            if std::mem::take(&mut self.after_ir) {
                self.f.pv = false; // "the Parity flag contains a 0", and so does the F pushed
            }
            self.special_m1(M1Cycle::Acknowledge, self.pc);
            self.push(self.pc);
            self.open.wz = true;
            self.pc = match self.im {
                0 => u16::from(vector & 0x38),
                1 => 0x0038,
                _ => self.read_word(u16::from_be_bytes([self.i, vector])),
            };
            return Ok(if self.im == 2 { 19 } else { 13 });
        }
        self.after_ei = false;
        self.after_ir = false;
        if self.halted {
            self.special_m1(M1Cycle::Halt, self.pc.wrapping_sub(1));
            return Ok(4);
        }
        self.instruction();
        Ok(self.t)
    }
    /// An M1 cycle that fetches nothing: R counts it, it writes no flags, a hooked host hears.
    fn special_m1(&mut self, kind: M1Cycle, at: u16) {
        self.count_m1();
        self.q = 0;
        if self.world.hooked {
            self.world.read_m1(at, kind);
        }
    }

    fn state(&self) -> CpuState {
        let [b, c, d, e, h, l, _, a] = self.r;
        let [af_alt, bc_alt, de_alt, hl_alt] = self.other;
        CpuState {
            a,
            f: self.f.byte(),
            b,
            c,
            d,
            e,
            h,
            l,
            ix: self.index[0],
            iy: self.index[1],
            sp: self.sp,
            pc: self.pc,
            wz: self.wz,
            i: self.i,
            r: self.refresh,
            iff1: self.iff1,
            iff2: self.iff2,
            im: self.im,
            af_alt,
            bc_alt,
            de_alt,
            hl_alt,
            q: self.q,
            halted: self.halted,
            ei_delay: self.after_ei.into(),
            after_ld_a_ir: self.after_ir,
            reset_pending: self.reset,
            maskable_interrupt_vector: self.int,
            non_maskable_interrupt_pending: self.nmi,
        }
    }
    fn load_state(&mut self, s: &CpuState) {
        self.r = [s.b, s.c, s.d, s.e, s.h, s.l, 0, s.a];
        self.f = F::new(s.f);
        self.index = [s.ix, s.iy];
        (self.sp, self.pc, self.wz) = (s.sp, s.pc, s.wz);
        (self.i, self.refresh, self.im) = (s.i, s.r, s.im);
        (self.iff1, self.iff2, self.q) = (s.iff1, s.iff2, s.q);
        self.other = [s.af_alt, s.bc_alt, s.de_alt, s.hl_alt];
        (self.halted, self.after_ei) = (s.halted, s.ei_delay != 0);
        self.after_ir = s.after_ld_a_ir;
        self.reset = s.reset_pending;
        self.int = s.maskable_interrupt_vector;
        self.nmi = s.non_maskable_interrupt_pending;
    }
}

/// The crate and the model, each with its own copy of one world, stepped together.
struct Pair {
    cpu: Z80<World>,
    model: Model,
}

/// What a host can do between two steps.
#[derive(Clone, Copy, Debug)]
enum Call {
    Int(u8),
    ClearInt,
    Nmi,
    ClearNmi,
    Reset,
    ClearReset,
}

impl Pair {
    fn new(memory: Vec<u8>, hooked: bool, cmos: bool, erratum: bool) -> Pair {
        let world = World {
            memory,
            hooked,
            log: Vec::new(),
        };
        let mut cpu = Z80::new(world.clone());
        cpu.cmos_out_c_zero = cmos;
        cpu.ei_nmi_iff2_erratum = erratum;
        let model = Model::new(world, cmos, erratum);
        Pair { cpu, model }
    }
    fn load(&mut self, state: &CpuState) {
        self.cpu.restore_state(state);
        self.model.load_state(state);
    }
    fn poke(&mut self, at: u16, bytes: &[u8]) {
        let mut at = usize::from(at);
        for byte in bytes {
            self.cpu.bus.memory[at] = *byte;
            self.model.world.memory[at] = *byte;
            at = (at + 1) % 0x10000;
        }
    }
    /// A new CPU goes on from here. What the host set on the old one, the host sets again.
    fn move_to_a_new_cpu(&mut self) {
        let state = self.cpu.capture_state();
        self.cpu.bus.log.clear();
        let world = std::mem::replace(
            &mut self.cpu.bus,
            World {
                memory: Vec::new(),
                hooked: false,
                log: Vec::new(),
            },
        );
        let mut cpu = Z80::new(world);
        cpu.cmos_out_c_zero = self.cpu.cmos_out_c_zero;
        cpu.ei_nmi_iff2_erratum = self.cpu.ei_nmi_iff2_erratum;
        cpu.restore_state(&state);
        assert!(cpu.bus.log.is_empty(), "restoring a state used the bus");
        assert_eq!(cpu.capture_state(), state);
        self.cpu = cpu;
    }
    fn call(&mut self, call: Call) {
        match call {
            Call::Int(vector) => {
                self.cpu.request_maskable_interrupt(vector);
                self.model.int = Some(vector);
            }
            Call::ClearInt => {
                self.cpu.clear_maskable_interrupt();
                self.model.int = None;
            }
            Call::Nmi => {
                self.cpu.request_non_maskable_interrupt();
                self.model.nmi = true;
            }
            Call::ClearNmi => {
                self.cpu.clear_non_maskable_interrupt();
                self.model.nmi = false;
            }
            Call::Reset => {
                self.cpu.request_reset();
                self.model.reset = true;
            }
            Call::ClearReset => {
                self.cpu.clear_reset();
                self.model.reset = false;
            }
        }
        assert_eq!(self.cpu.reset_pending(), self.model.reset);
        assert_eq!(self.cpu.non_maskable_interrupt_pending(), self.model.nmi);
        let int = self.cpu.maskable_interrupt_pending();
        assert_eq!(int, self.model.int.is_some());
    }

    /// One step of both; false where both refuse a mode 0 byte, and nothing has changed.
    fn step(&mut self) -> bool {
        let before = self.model.state();
        self.cpu.bus.log.clear();
        let theirs = self.cpu.step();
        let ours = self.model.step();
        let model = &mut self.model;
        let bytes = &model.bytes;
        assert_eq!(
            theirs,
            ours.map_err(Fault::Im0NonRstVector),
            "{bytes:02X?} from {before:?}"
        );
        assert_eq!(
            self.cpu.bus.log, model.world.log,
            "{bytes:02X?} from {before:?}"
        );
        let after = self.cpu.capture_state();
        if model.open.wz {
            model.wz = after.wz;
        }
        if model.open.q {
            model.q = after.q;
        }
        if model.open.ei_delay {
            model.after_ei = after.ei_delay != 0;
        }
        if model.open.h_pv {
            let theirs = F::new(after.f);
            (model.f.h, model.f.pv) = (theirs.h, theirs.pv);
            model.q = model.f.byte();
        }
        assert_eq!(after, model.state(), "{:02X?} from {before:?}", model.bytes);
        if !model.bytes.is_empty() {
            assert_eq!(self.cpu.last_instruction_bytes(), model.bytes);
            self.check_places();
        }
        ours.is_ok()
    }

    /// The crate's table of access times against the sums of the model's machine cycles.
    fn check_places(&self) {
        let model = &self.model;
        let timing = instruction_timing(&model.bytes);
        let made = model.places.len();
        assert!(
            timing.shapes.contains(&(model.t, made)),
            "{:02X?}",
            model.bytes
        );
        for ((cycle, t), access) in model
            .world
            .log
            .iter()
            .zip(&model.places)
            .zip(timing.accesses)
        {
            let kind = match cycle {
                Cycle::Read(_) | Cycle::M1(..) => AccessKind::Read,
                Cycle::Write(..) => AccessKind::Write,
                Cycle::In(_) => AccessKind::In,
                Cycle::Out(..) => AccessKind::Out,
            };
            assert_eq!((access.kind, access.t), (kind, *t), "{:02X?}", model.bytes);
        }
    }
}

/// splitmix64.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut v = self.0;
        v = (v ^ (v >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        v = (v ^ (v >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        v ^ (v >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        (self.next() >> 8) % n
    }
    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
    fn byte(&mut self) -> u8 {
        self.next() as u8
    }
    /// A word, one time in three within four of a wrap of 16 or of 8 bits.
    fn word(&mut self) -> u16 {
        let near = (self.below(9) as u16).wrapping_sub(4);
        match self.below(6) {
            0 => near,
            1 => near.wrapping_add((self.byte() as u16) << 8),
            _ => self.next() as u16,
        }
    }
    fn memory(&mut self) -> Vec<u8> {
        (0..0x2000)
            .flat_map(|_| self.next().to_le_bytes())
            .collect()
    }
    fn state(&mut self) -> CpuState {
        let ([b, c], [d, e]) = (self.word().to_be_bytes(), self.word().to_be_bytes());
        let [h, l] = self.word().to_be_bytes();
        let f = self.byte();
        CpuState {
            a: self.byte(),
            f,
            b: if self.one_in(6) { 1 } else { b },
            c,
            d,
            e,
            h,
            l,
            ix: self.word(),
            iy: self.word(),
            sp: self.word(),
            pc: self.word(),
            wz: self.word(),
            i: self.byte(),
            r: self.byte(),
            iff1: self.one_in(2),
            iff2: self.one_in(2),
            im: self.below(3) as u8,
            af_alt: self.word(),
            bc_alt: self.word(),
            de_alt: self.word(),
            hl_alt: self.word(),
            q: if self.one_in(2) { f } else { 0 }, // the two values the page gives it
            halted: self.one_in(12),
            ei_delay: self.one_in(8).into(),
            after_ld_a_ir: self.one_in(8),
            reset_pending: false,
            maskable_interrupt_vector: None,
            non_maskable_interrupt_pending: false,
        }
    }
    /// Bytes that run as a program, with more of what random bytes hold too little of.
    fn program(&mut self, length: usize) -> Vec<u8> {
        let mut out = Vec::new();
        while out.len() < length {
            for _ in 0..[0, 0, 0, 1, 1, 2, 5][self.below(7) as usize] {
                out.push(if self.one_in(2) { 0xDD } else { 0xFD });
            }
            match self.below(12) {
                0 | 1 => out.extend([0xED, 0x40 | self.byte() & 0x3F]),
                2 => out.extend([0xED, 0xA0 | self.byte() & 0x1B]),
                3 => out.extend([0xED, self.byte()]),
                4 | 5 => out.extend([0xCB, self.byte(), self.byte()]),
                6 => out.push([0xFB, 0xFB, 0xF3, 0x76][self.below(4) as usize]),
                7 => out.push([0x37, 0x3F, 0x27, 0x2F, 0xF1, 0x08][self.below(6) as usize]),
                _ => out.push(self.byte()),
            }
        }
        out
    }
    fn vector(&mut self) -> u8 {
        let byte = self.byte();
        if self.one_in(3) {
            byte
        } else {
            byte | 0xC7
        }
    }
    fn call(&mut self) -> Call {
        match self.below(16) {
            0..=6 => Call::Int(self.vector()),
            7 | 8 => Call::ClearInt,
            9..=11 => Call::Nmi,
            12 => Call::ClearNmi,
            13 => Call::Reset,
            _ => Call::ClearReset,
        }
    }
}

/// Runs of 60 steps from random states, with none, one or up to three host calls before each step
/// and the state moved to a new CPU before one in eight.
fn random_programs(seed: u64) {
    let mut rng = Random(seed);
    // Which of the counted things happened: the run must reach what it is for.
    let mut seen = [0u32; 10];
    for which in 0..8 {
        let (hooked, cmos, erratum) = (which & 1 != 0, which & 2 != 0, which & 4 != 0);
        let mut pair = Pair::new(rng.memory(), hooked, cmos, erratum);
        for _ in 0..600 {
            let state = rng.state();
            pair.load(&state);
            let program = rng.program(120);
            pair.poke(state.pc, &program);
            for _ in 0..60 {
                if pair.model.reset && !rng.one_in(3) {
                    pair.call(Call::ClearReset);
                }
                if rng.one_in(if pair.model.after_ir { 2 } else { 6 }) {
                    for _ in 0..=rng.below(3) {
                        let call = rng.call();
                        pair.call(call);
                    }
                }
                if rng.one_in(8) {
                    pair.move_to_a_new_cpu();
                }
                let was = pair.model.state();
                let went = pair.step();
                let taken =
                    went && was.maskable_interrupt_vector.is_some() && pair.model.int.is_none();
                let nmi = was.non_maskable_interrupt_pending && !pair.model.nmi;
                let repeated = pair.model.bytes.ends_with(&[0xED, 0xB0]) && pair.model.pc == was.pc;
                for (count, happened) in seen.iter_mut().zip([
                    taken && was.im == 0,
                    taken && was.im == 1,
                    taken && was.im == 2,
                    taken && was.halted,
                    nmi && was.ei_delay == 1 && was.iff1,
                    was.reset_pending && (was.halted || was.non_maskable_interrupt_pending),
                    repeated,
                    !went,
                    taken && was.after_ld_a_ir && was.f & 4 != 0,
                    nmi && was.after_ld_a_ir && was.f & 4 != 0,
                ]) {
                    *count += u32::from(happened);
                }
                if !went {
                    pair.call(if rng.one_in(2) {
                        Call::ClearInt
                    } else {
                        Call::Int(0xFF)
                    });
                }
            }
        }
        assert!(pair.cpu.bus.memory == pair.model.world.memory);
    }
    assert!(seen.iter().all(|&count| count >= 5), "{seen:?}");
}

#[test]
fn random_programs_1() {
    random_programs(1);
}

#[test]
fn random_programs_2() {
    random_programs(2);
}

#[test]
fn random_programs_3() {
    random_programs(3);
}

#[test]
fn random_programs_4() {
    random_programs(4);
}

/// Each byte behind each prefix and behind chains of them, from random states, on both kinds of
/// host and both kinds of part.
#[test]
fn every_opcode_behind_every_prefix() {
    let mut rng = Random(5);
    let pages: [&[u8]; 12] = [
        &[],
        &[0xCB],
        &[0xED],
        &[0xDD],
        &[0xFD],
        &[0xDD, 0xFD],
        &[0xFD, 0xDD],
        &[0xFD, 0xFD, 0xED],
        &[0xDD, 0xED],
        &[0xDD, 0xCB, 0x7F],
        &[0xFD, 0xCB, 0x80],
        &[0xDD, 0xDD, 0xFD, 0xCB, 0xFF],
    ];
    for which in 0..4 {
        let mut pair = Pair::new(rng.memory(), which & 1 != 0, which & 2 != 0, false);
        for page in pages {
            for op in 0..=255 {
                for _ in 0..16 {
                    let mut state = rng.state();
                    (state.halted, state.ei_delay) = (false, 0);
                    pair.load(&state);
                    // The image a hooked host shows for a fetch is undone, so that the bytes meant
                    // are the bytes fetched.
                    let data = page.contains(&0xCB) && page.len() > 2;
                    for (n, byte) in page.iter().chain([&op]).enumerate() {
                        let at = state.pc.wrapping_add(n as u16);
                        let key = pair.model.world.memory[usize::from(at)]
                            ^ pair.model.world.opcode_at(at);
                        let fetched = !data || n < page.len() - 1;
                        pair.poke(at, &[if fetched { byte ^ key } else { *byte }]);
                    }
                    pair.step();
                    let whole: Vec<u8> = page.iter().copied().chain([op]).collect();
                    assert!(pair.model.bytes.starts_with(&whole) || matches!(op, 0xDD | 0xFD));
                }
            }
        }
    }
}

/// ADD to CP: every A with every operand, with C and H clear and set. DAA: every A and every F
/// that steers it. The rest of what works on A or one register: every value and every F.
#[test]
fn the_alu_over_all_its_inputs() {
    let mut pair = Pair::new(vec![0; 0x10000], false, false, false);
    let mut state = CpuState::default();
    for operation in 0..8 {
        pair.poke(0, &[0x80 | operation << 3]); // with B
        for input in 0..=0xFFFF_u16 {
            [state.a, state.b] = input.to_be_bytes();
            for f in [0x00, 0x13] {
                state.f = f;
                pair.load(&state);
                pair.step();
            }
        }
    }
    #[rustfmt::skip]
    let ones: [&[u8]; 17] = [
        &[0x27], &[0x2F], &[0x37], &[0x3F], &[0x07], &[0x0F], &[0x17], &[0x1F], &[0x3C], &[0x3D],
        &[0xED, 0x44], &[0xCB, 0x07], &[0xCB, 0x1F], &[0xCB, 0x2F], &[0xCB, 0x37], &[0xCB, 0x3F],
        &[0xCB, 0x7F],
    ];
    state.b = 0;
    for code in ones {
        pair.poke(0, code);
        for input in 0..=0xFFFF_u16 {
            [state.a, state.f] = input.to_be_bytes();
            for q in [0, state.f] {
                state.q = q;
                pair.load(&state);
                pair.step();
            }
        }
    }
}

/// Every block instruction at the wraps of its counters, pointers and PC, with an interrupt or an
/// NMI between repeats, whose handler returns to it.
#[test]
fn block_instructions_interrupted_between_repeats_and_at_the_wraps() {
    let mut rng = Random(6);
    let mut pair = Pair::new(rng.memory(), false, false, false);
    let mut returned = 0;
    for op in (0xA0..=0xBB).filter(|op| op & 7 < 4) {
        for round in 0..400 {
            let mut state = rng.state();
            (state.halted, state.ei_delay, state.iff1) = (false, 0, true);
            let near = |rng: &mut Random, middle: u16| {
                middle.wrapping_add(rng.below(5) as u16).wrapping_sub(2)
            };
            // BC: 0 (65,536 of them), 1, 2; the low byte's wrap; the high one's (B is the counter of I/O)
            let bc = [0u16, 1, 2, 3, 0x0100, 0x0101, 0x0200, 0xFFFF][round % 8];
            [state.b, state.c] = bc.to_be_bytes();
            [state.d, state.e] = near(&mut rng, 0).to_be_bytes();
            [state.h, state.l] =
                near(&mut rng, if round % 3 == 0 { 0x0100 } else { 0 }).to_be_bytes();
            state.pc = [0xFFFE, 0xFFFF, 0x7FFF, 0x2800][round / 8 % 4];
            state.sp = 0x9000;
            state.i = 0xA0;
            pair.load(&state);
            pair.poke(state.pc, &[0xED, op]);
            // EI; RETI at 38h and at the end of mode 2's table entry, RETN at 66h
            pair.poke(0x0038, &[0xFB, 0xED, 0x4D]);
            pair.poke(0x0066, &[0xED, 0x45]);
            pair.poke(0xA0FF, &[0x38, 0x00]);
            for _ in 0..24 {
                match rng.below(5) {
                    0 => pair.call(Call::Int(0xFF)),
                    1 => pair.call(Call::Nmi),
                    _ => {}
                }
                pair.step();
                returned +=
                    u32::from(pair.model.bytes.ends_with(&[0x4D]) && pair.model.pc == state.pc);
            }
        }
    }
    assert!(returned > 500, "{returned}");
}

/// BC = 0 is 65,536 (UM0080, CPIR): 21 T-states for each but the last, which takes 16.
#[test]
fn a_count_of_zero_is_the_longest() {
    let mut pair = Pair::new(vec![0; 0x10000], false, false, false);
    pair.poke(0x1234, &[0xED, 0xB1]);
    pair.load(&CpuState {
        a: 0x55, // nowhere in memory
        h: 0x80,
        pc: 0x1234,
        ..CpuState::default()
    });
    let (mut steps, mut t_states) = (0, 0);
    while pair.model.pc == 0x1234 {
        pair.step();
        steps += 1;
        t_states += pair.model.t;
    }
    assert_eq!((steps, t_states), (65_536, 65_535 * 21 + 16));
    assert_eq!(
        (pair.cpu.b, pair.cpu.c, pair.cpu.h, pair.cpu.l),
        (0, 0, 0x80, 0)
    );
}

/// Every two calls at one moment, in either order, in every state that decides what they do.
#[test]
fn two_host_calls_at_one_moment() {
    let calls = [
        Call::Int(0xCF),
        Call::Int(0xF7),
        Call::Int(0x00),
        Call::ClearInt,
        Call::Nmi,
        Call::ClearNmi,
        Call::Reset,
        Call::ClearReset,
    ];
    for bits in 0..64 {
        for im in 0..3 {
            let bit = |n: u32| bits >> n & 1 == 1;
            let mut pair = Pair::new(vec![0xFB; 0x10000], bit(0), false, bit(1)); // EI everywhere
            for first in calls {
                for second in calls {
                    pair.load(&CpuState {
                        pc: 0x4000,
                        sp: 0x8000,
                        iff1: bit(2),
                        iff2: bit(3),
                        halted: bit(4),
                        ei_delay: bit(5).into(),
                        im,
                        ..CpuState::default()
                    });
                    pair.call(first);
                    pair.call(second);
                    for _ in 0..4 {
                        pair.step();
                        pair.call(Call::ClearReset);
                    }
                }
            }
        }
    }
}

/// Each flag as the crate's `Flags` reads it out of F, for every F.
#[test]
fn the_flags_read_one_by_one() {
    for byte in 0..=255 {
        let mut flags = z80_rust::Flags::default();
        flags.set_byte(byte);
        let f = F::new(byte);
        assert_eq!(
            [flags.s(), flags.z(), flags.y(), flags.h()],
            [f.s, f.z, f.y, f.h].map(u8::from)
        );
        assert_eq!(
            [flags.x(), flags.pv(), flags.n(), flags.c()],
            [f.x, f.pv, f.n, f.c].map(u8::from)
        );
    }
}

/// A new processor: every field zero, and both departures from the NMOS part off.
#[test]
fn the_defaults_of_a_new_processor() {
    let cpu = Pair::new(vec![0; 0x10000], false, false, false).cpu;
    assert_eq!(
        Z80::new(cpu.bus.clone()).capture_state(),
        CpuState::default()
    );
    let new = Z80::new(cpu.bus);
    assert_eq!(
        (new.cmos_out_c_zero, new.ei_nmi_iff2_erratum),
        (false, false)
    );
    assert!(new.last_instruction_bytes().is_empty());
    assert!(!new.reset_pending() && !new.maskable_interrupt_pending());
    assert!(!new.non_maskable_interrupt_pending());
}

/// RESET makes PC, I, R, IM, both flip-flops, HALT and the EI delay a new processor's, and leaves
/// the rest (interrupt-lifecycle.md, "RESET"). Q is in neither list there.
#[test]
fn reset_on_a_used_processor_against_a_new_one() {
    let used = CpuState {
        a: 1,
        f: 2,
        b: 3,
        c: 4,
        d: 5,
        e: 6,
        h: 7,
        l: 8,
        ix: 9,
        iy: 10,
        sp: 11,
        pc: 12,
        wz: 13,
        i: 14,
        r: 15,
        iff1: true,
        iff2: true,
        im: 2,
        af_alt: 16,
        bc_alt: 17,
        de_alt: 18,
        hl_alt: 19,
        q: 2,
        halted: true,
        ei_delay: 1,
        after_ld_a_ir: true,
        reset_pending: true,
        maskable_interrupt_vector: Some(20),
        non_maskable_interrupt_pending: true,
    };
    let mut pair = Pair::new(vec![0; 0x10000], true, false, false);
    pair.load(&used);
    assert_eq!(pair.cpu.step(), Ok(3));
    assert!(pair.cpu.bus.log.is_empty());
    let after = pair.cpu.capture_state();
    let new = CpuState::default();
    let expected = CpuState {
        pc: new.pc,
        i: new.i,
        r: new.r,
        im: new.im,
        iff1: new.iff1,
        iff2: new.iff2,
        halted: new.halted,
        ei_delay: new.ei_delay,
        after_ld_a_ir: new.after_ld_a_ir,
        q: after.q,
        ..used
    };
    assert_eq!(after, expected);
}
