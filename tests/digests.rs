// SPDX-License-Identifier: MIT
//! Every opcode behind every prefix, every interrupt and every manifest against
//! z80-python, with nothing fetched.
//!
//! `digests.txt` holds digests of what the reference does, written by
//! `scripts/make_digests.py`, whose docstring says what a case is; the cases
//! are made here from the same seeds and must give the same digests. Both
//! files state one recipe, so a change to one is a change to both. A digest
//! says which opcode differs, not how: the rungs say that.

use std::collections::HashMap;
use std::path::Path;

use z80_rust::conformance::{
    load_manifest, manifest_from_json, trace_manifest, trace_manifest_with, write_checkpoint,
};
use z80_rust::timing::{instruction_timing, AccessKind};
use z80_rust::trace::{boundary_kind, BoundaryKind};
use z80_rust::{Bus, CpuState, M1Cycle, Z80};

const DIGESTS: &str = include_str!("digests.txt");
const REJECTED: &str = include_str!("data/rejected-manifests.json");
const START: u64 = 0xCBF2_9CE4_8422_2325;
const PENDING: [&str; 6] = ["im0", "im1", "im2", "nmi", "reset", "halt"];

/// splitmix64's output function.
fn mix(value: u64) -> u64 {
    let mut v = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    v = (v ^ (v >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    v = (v ^ (v >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    v ^ (v >> 31)
}

/// `data`, padded with zeros to eight bytes, into `digest`, a word at a time.
fn fold(data: &[u8], mut digest: u64) -> u64 {
    for chunk in data.chunks(8) {
        let mut word = [0; 8];
        word[..chunk.len()].copy_from_slice(chunk);
        digest = (digest ^ u64::from_le_bytes(word)).wrapping_mul(0x100_0000_01B3);
        digest ^= digest >> 32;
    }
    digest
}

/// Memory that is a function of the seed and the address until it is written.
struct Host {
    seed: u64,
    written: HashMap<u16, u8>,
    log: Vec<u8>,
    hooked: bool,
}

impl Host {
    fn peek(&self, addr: u16) -> u8 {
        match self.written.get(&addr) {
            Some(value) => *value,
            None => mix(self.seed ^ (u64::from(addr) << 40)) as u8,
        }
    }
    fn access(&mut self, kind: u8, addr: u16, value: u8) -> u8 {
        let [low, high] = addr.to_le_bytes();
        self.log.extend([kind, low, high, value]);
        value
    }
}

impl Bus for Host {
    fn read_byte(&mut self, addr: u16) -> u8 {
        self.access(0, addr, self.peek(addr))
    }
    fn write_byte(&mut self, addr: u16, value: u8) {
        self.access(1, addr, value);
        self.written.insert(addr, value);
    }
    fn read_port(&mut self, addr: u16) -> u8 {
        let value = mix(self.seed ^ (u64::from(addr) << 40) ^ (1 << 60));
        self.access(2, addr, value as u8)
    }
    fn write_port(&mut self, addr: u16, value: u8) {
        self.access(3, addr, value);
    }
    fn has_read_m1(&self) -> bool {
        self.hooked
    }
    fn read_m1(&mut self, addr: u16, kind: M1Cycle) -> u8 {
        let kind = match kind {
            M1Cycle::Fetch => 4,
            M1Cycle::Halt => 5,
            M1Cycle::Nmi => 6,
            M1Cycle::Acknowledge => 7,
        };
        self.access(kind, addr, self.peek(addr))
    }
}

fn log_state(cpu: &mut Z80<Host>) {
    let s = cpu.capture_state();
    let log = &mut cpu.bus.log;
    log.extend([s.a, s.f, s.b, s.c, s.d, s.e, s.h, s.l]);
    let pairs = [s.ix, s.iy, s.sp, s.pc, s.wz];
    for pair in pairs
        .into_iter()
        .chain([s.af_alt, s.bc_alt, s.de_alt, s.hl_alt])
    {
        log.extend(pair.to_le_bytes());
    }
    log.extend([s.i, s.r, s.iff1.into(), s.iff2.into(), s.im, s.q]);
    log.extend([s.halted.into(), s.ei_delay, s.reset_pending.into()]);
    log.push(s.non_maskable_interrupt_pending.into());
    let vector = s.maskable_interrupt_vector.map_or(0x100, u16::from);
    log.extend(vector.to_le_bytes());
    log.extend(u16::from(s.after_ld_a_ir).to_le_bytes());
}

fn words(value: u64) -> [u16; 4] {
    [0, 16, 32, 48].map(|shift| (value >> shift) as u16)
}

/// One case's machine, and the random word that says what the host does between steps.
fn begin(name: &str, case: u64, seed: u64) -> (Z80<Host>, u64) {
    let r: Vec<u64> = (0..6).map(|n| mix(seed ^ n)).collect();
    let mut written = HashMap::new();
    let [mut a, mut f, mut b, mut c, mut d, mut e, mut h, mut l] = r[0].to_le_bytes();
    let [mut ix, mut iy, mut sp, mut pc] = words(r[1]);
    let [wz, af_alt, bc_alt, de_alt] = words(r[2]);
    let [hl_alt, ir, qm, bits] = words(r[3]);
    let edge = |n: u32| (r[4] >> (3 * n)) & 7 == 0;
    let few = (r[5] >> 60) as u16;
    if edge(0) {
        (b, c) = (0, 1);
    }
    if edge(1) {
        b = 1;
    }
    if edge(2) {
        (b, c) = (0, 0);
    }
    if edge(3) {
        a = 0;
    }
    if edge(4) {
        sp = (few & 3).wrapping_sub(2);
    }
    if edge(5) {
        pc = 0xFFFC + (few & 3);
    }
    if edge(6) {
        (h, l) = (0xFF, 0xFF);
    }
    if edge(7) {
        (d, e) = (0xFF, 0xFF);
    }
    if edge(8) {
        [h, l] = u16::from_be_bytes([b, c]).wrapping_neg().to_be_bytes();
    }
    if edge(9) {
        ix = u16::from_be_bytes([a, a]);
        iy = ix;
    }
    if name == "27" {
        a = case as u8;
        f = (f & 0xEC) | ((case >> 8) as u8 & 3) | ((case >> 6) as u8 & 0x10);
    }

    let pending = edge(10) || PENDING.contains(&name);
    let vector = (qm >> 8) as u8 | if bits & 0x700 != 0 { 0xC7 } else { 0 };
    let mut state = CpuState {
        iff1: bits & 1 != 0,
        iff2: bits & 2 != 0,
        im: (bits % 3) as u8,
        halted: pending && bits & 0x18 == 0,
        ei_delay: (pending && bits & 0x60 == 0).into(),
        reset_pending: pending && bits & 0x1800 == 0,
        maskable_interrupt_vector: (pending && bits & 0x2000 != 0).then_some(vector),
        non_maskable_interrupt_pending: pending && bits & 0xC000 == 0,
        ..CpuState::default()
    };
    if PENDING.contains(&name) {
        state.reset_pending = name == "reset";
        state.non_maskable_interrupt_pending = name == "nmi" || (name == "reset" && few < 4);
    }
    if let Some(mode) = name.strip_prefix("im") {
        state.im = mode.parse().unwrap();
        state.iff1 = few > 0;
        state.maskable_interrupt_vector = Some(vector);
    }
    if name == "halt" {
        state.halted = true;
        state.iff1 = few < 8;
    }

    let byte = |at: usize| u8::from_str_radix(&name[at..at + 2], 16).unwrap();
    let mut program: Vec<u8> = Vec::new();
    if name == "runs" {
        for n in 0..1 + (r[5] >> 8) % 6 {
            program.push(if (r[5] >> n) & 1 != 0 { 0xDD } else { 0xFD });
        }
        program.push(if edge(11) { 0xED } else { (r[5] >> 16) as u8 });
    } else if name.len() == 6 {
        program.extend([byte(0), 0xCB, (r[5] >> 16) as u8, byte(4)]);
    } else if !PENDING.contains(&name) {
        program.extend((0..name.len()).step_by(2).map(byte));
    }
    if edge(12) {
        written.insert(u16::from_be_bytes([h, l]), a);
    }
    if edge(13) {
        program.push(a);
    }
    for (offset, byte) in program.iter().enumerate() {
        written.insert(pc.wrapping_add(offset as u16), *byte);
    }

    let mut cpu = Z80::new(Host {
        seed,
        written,
        log: Vec::new(),
        hooked: bits & 4 != 0,
    });
    cpu.ei_nmi_iff2_erratum = edge(14);
    cpu.cmos_out_c_zero = edge(15);
    cpu.restore_state(&CpuState {
        a,
        f,
        b,
        c,
        d,
        e,
        h,
        l,
        ix,
        iy,
        sp,
        pc,
        wz,
        i: (ir >> 8) as u8,
        r: ir as u8 | if edge(16) { 0x7F } else { 0 },
        af_alt,
        bc_alt,
        de_alt,
        hl_alt,
        q: if edge(17) { f } else { qm as u8 },
        ..state
    });
    log_state(&mut cpu);
    (cpu, r[5])
}

/// The host's call between two steps: one of six, or none.
fn between(cpu: &mut Z80<Host>, call: u64, vector: u8) {
    match call {
        0 => cpu.request_maskable_interrupt(vector),
        1 => cpu.clear_maskable_interrupt(),
        2 => cpu.request_non_maskable_interrupt(),
        3 => cpu.clear_non_maskable_interrupt(),
        4 => cpu.request_reset(),
        5 => cpu.clear_reset(),
        _ => {}
    }
}

/// One step into the log; false when the core refuses (mode 0, not an RST).
fn step(cpu: &mut Z80<Host>) -> bool {
    let kind = boundary_kind(&cpu.capture_state());
    let t_states = cpu.step().unwrap_or(0);
    let mut data: &[u8] = &[];
    if kind == BoundaryKind::Instruction {
        data = cpu.last_instruction_bytes();
    }
    let mut entry = vec![
        match kind {
            BoundaryKind::Instruction => 0,
            BoundaryKind::HaltIdle => 1,
            BoundaryKind::Reset => 2,
            BoundaryKind::NonMaskableInterrupt => 3,
            BoundaryKind::MaskableInterrupt => 4,
        },
        t_states as u8,
        data.len() as u8,
    ];
    entry.extend(data);
    if !data.is_empty() {
        let timing = instruction_timing(data);
        for access in timing.accesses {
            let kind = match access.kind {
                AccessKind::Read => 0,
                AccessKind::Write => 1,
                AccessKind::In => 2,
                AccessKind::Out => 3,
            };
            entry.extend([kind, access.t as u8]);
        }
        for (t_states, made) in timing.shapes {
            entry.extend([t_states as u8, made as u8]);
        }
    }
    cpu.bus.log.extend(entry);
    log_state(cpu);
    let pending = [
        cpu.reset_pending(),
        cpu.maskable_interrupt_pending(),
        cpu.non_maskable_interrupt_pending(),
    ];
    cpu.bus.log.extend(pending.map(u8::from));
    t_states != 0
}

fn cases(name: &str) -> u64 {
    match name {
        "27" => 2048, // DAA: every A with every C, N and H
        _ if name.len() == 2 || name.starts_with("ed") || name == "runs" => 1000,
        _ if PENDING.contains(&name) => 1000,
        _ => 200,
    }
}

fn cases_digest(name: &str) -> u64 {
    let page = fold(name.as_bytes(), START);
    (0..cases(name)).fold(START, |digest, case| {
        let (mut cpu, calls) = begin(name, case, mix(page ^ case));
        if step(&mut cpu) {
            between(&mut cpu, (calls >> 24) & 15, (calls >> 32) as u8);
            step(&mut cpu);
        }
        fold(&cpu.bus.log, digest)
    })
}

/// The lines of `digests.txt` that `wanted` picks by name must number `count` and all agree.
fn check(count: usize, wanted: impl Fn(&str) -> bool, digest: impl Fn(&str) -> u64) {
    let mut wrong = Vec::new();
    let mut seen = 0;
    for line in DIGESTS.lines() {
        let (name, expected) = line.rsplit_once(' ').unwrap();
        if wanted(name) {
            seen += 1;
            if digest(name) != u64::from_str_radix(expected, 16).unwrap() {
                wrong.push(name);
            }
        }
    }
    assert_eq!(seen, count, "digests in digests.txt");
    assert!(
        wrong.is_empty(),
        "these differ from the reference: {wrong:?}"
    );
}

fn page(count: usize, prefixes: &[&str], length: usize) {
    let hex = |name: &str| name.bytes().all(|b| b.is_ascii_hexdigit());
    check(
        count,
        |name| hex(name) && name.len() == length && prefixes.iter().any(|p| name.starts_with(p)),
        cases_digest,
    );
}

#[test]
fn every_unprefixed_opcode() {
    page(252, &[""], 2);
}

#[test]
fn every_cb_opcode() {
    page(256, &["cb"], 4);
}

#[test]
fn every_ed_opcode() {
    page(256, &["ed"], 4);
}

#[test]
fn every_dd_and_fd_opcode() {
    page(504, &["dd", "fd"], 4);
}

#[test]
fn every_ddcb_and_fdcb_opcode() {
    page(512, &["ddcb", "fdcb"], 6);
}

#[test]
fn every_interrupt_mode_nmi_reset_and_halt() {
    check(6, |name| PENDING.contains(&name), cases_digest);
}

#[test]
fn runs_of_prefixes() {
    check(1, |name| name == "runs", cases_digest);
}

#[test]
fn a_new_processor() {
    check(
        1,
        |name| name == "new",
        |_| {
            let mut cpu = Z80::new(Host {
                seed: 0,
                written: HashMap::new(),
                log: Vec::new(),
                hooked: false,
            });
            log_state(&mut cpu);
            fold(&cpu.bus.log, START)
        },
    );
}

/// As the reference's `CPUState` refuses them.
#[test]
fn a_state_no_processor_can_have_is_refused() {
    let state = |im, ei_delay| CpuState {
        im,
        ei_delay,
        ..CpuState::default()
    };
    assert!(state(2, 1).validate().is_ok());
    assert!(state(3, 0).validate().is_err());
    assert!(state(0, 2).validate().is_err());
}

#[test]
fn every_manifest() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files: usize = ["tests/data", "conformance/interrupts", "conformance/host"]
        .iter()
        .flat_map(|folder| std::fs::read_dir(root.join(folder)).unwrap())
        .filter(|entry| {
            let name = entry.as_ref().unwrap().file_name();
            let name = name.to_str().unwrap();
            name.ends_with(".json") && name != "rejected-manifests.json"
        })
        .count();
    check(
        files,
        |name| name.starts_with("manifest "),
        |name| {
            let manifest = load_manifest(&root.join(&name["manifest ".len()..])).unwrap();
            let mut digest = START;
            let run = trace_manifest(&manifest, |record| {
                digest = fold(record.to_json().as_bytes(), digest);
                Ok(())
            })
            .unwrap();
            digest = fold(&run.steps.to_le_bytes(), digest);
            digest = fold(&run.t_states.to_le_bytes(), digest);
            fold(&run.output, fold(run.reason.as_str().as_bytes(), digest))
        },
    );
}

#[test]
fn a_manifest_the_reference_refuses_is_refused() {
    let rejected: HashMap<String, serde_json::Value> = serde_json::from_str(REJECTED).unwrap();
    assert!(!rejected.is_empty());
    for (why, manifest) in rejected {
        assert!(manifest_from_json(&manifest, None).is_err(), "{why}");
    }
}

/// Rung 3 rests on this: the segments one after another are the whole run.
#[test]
fn checkpoints_resume_the_run_where_they_were_written() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest = load_manifest(&root.join("conformance/host/cpm-print.json")).unwrap();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("checkpoints");
    std::fs::create_dir_all(&dir).unwrap();
    let (mut whole, mut segments, mut paths) = (Vec::new(), Vec::new(), Vec::new());
    trace_manifest_with(
        &manifest,
        |record| {
            whole.push((record.before, record.after, record.t_states));
            Ok(())
        },
        |step, cpu| {
            if step % 4 == 0 {
                paths.push(write_checkpoint(&manifest, cpu, step, 4, &dir)?);
            }
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(paths.len(), 3);
    for path in paths {
        trace_manifest(&load_manifest(&path).unwrap(), |record| {
            segments.push((record.before, record.after, record.t_states));
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(segments, whole);
}
