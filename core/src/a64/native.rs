//! Code of apps on a Mac with Apple silicon: the processor is the one that it was made for, so it runs as it is, copied.
//!
//! Registers of the guest are those of this machine, all but two: x18 belongs to macOS, which clears it whenever it likes, and x28 is where our own
//! things are (`Own`). Instructions that name one of these get another register for as long as they take (`lent`). What else is written anew is what
//! depends on the place where it runs (branches, adr, literals) and what a program may not do here (system calls, its thread pointer). What is rare is
//! left to the interpreter, one instruction at a time: `STEP`.
//!
//! Loops look at a page before they go around once more (`POLL`). When a slice is over somebody locks it, and the fault says where the guest was.
//! The memory for the code is there twice, once to write and once to execute, as in jit/mod.rs. Only one thread runs guest code at a time: of hands.rs there are
//! the helpers for long natives, but no second hand (`many`).
use super::cpu::*;
use super::trap;
use std::collections::HashMap;
use std::mem::offset_of;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::*};

/// Memory for code: `rw` and `rx` show the same bytes. `own`: three pages of the system for us and then `NEAR` places, all zeros. `lock` closes or
/// opens the page at an address, also from a signal handler. `fresh`: code was written to these addresses of `rx`.
#[derive(Clone, Copy)]
pub struct Space { pub rw: usize, pub rx: usize, pub len: usize, pub own: usize, pub lock: fn(usize, bool), pub fresh: fn(usize, usize), pub drop: fn(usize, usize) }
/// What `Space::own` has to hold
pub const OWN: usize = 0x8000 + NEAR * 16;
const NEAR: usize = 4096;
/// Where x28 points to in there. The page to look at begins 4 KiB behind it, the goals 20 KiB.
const AT: usize = 0x3000;
const POLL: u32 = 0x1000;
const GOALS: u32 = 5;
/// Fewer instructions than that are interpreted: tests that want to stop at each of them, say.
pub const FEW: u32 = 2000;
/// The longest piece of a program that is taken at once, in instructions, and what it can become at most, in bytes
const LONG: usize = 512;
const ROOM: usize = LONG * 96 + 4096;
const FIXED: usize = 256;

#[repr(C)]
struct Own {
    x18: u64, x28: u64,
    /// what registers held that were lent
    lent: [u64; 2],
    /// x16, x17 and x15 on the way to somewhere else
    way: [u64; 2], way15: u64,
    tpidr: u64, site: u64, pc: u64, cpu: u64, host: u64, why: u64, nzcv: u64, fpcr: u64, fpsr: u64, hfpcr: u64, leave: u64,
}
macro_rules! own { ($f:ident) => { offset_of!(Own, $f) as u32 } }
// why the code was left
const LINK: u64 = 1;
const STEP: u64 = 2;
const LOOKUP: u64 = 3;
const SLICE: u64 = 4;
const FELL: u64 = 5;

extern "C" { #[cfg_attr(target_os = "linux", link_name = "_tinydroid_enter")] fn tinydroid_enter(own: usize, code: u64); #[cfg_attr(target_os = "linux", link_name = "_tinydroid_leave")] fn tinydroid_leave(); }
core::arch::global_asm!(
    // (own, code): all registers of the guest, and there. x16 and x17 are put right by the code itself.
    ".globl _tinydroid_enter", ".p2align 4", "_tinydroid_enter:",
    "stp x29, x30, [sp, #-176]!", "stp x19, x20, [sp, #16]", "stp x21, x22, [sp, #32]", "stp x23, x24, [sp, #48]", "stp x25, x26, [sp, #64]", "stp x27, x28, [sp, #80]",
    "stp d8, d9, [sp, #96]", "stp d10, d11, [sp, #112]", "stp d12, d13, [sp, #128]", "stp d14, d15, [sp, #144]",
    "mov x28, x0", "mov x17, x1", "ldr x16, [x28, #{cpu}]", "mov x9, sp", "str x9, [x28, #{host}]",
    "mrs x9, fpcr", "str x9, [x28, #{hfpcr}]", "ldr x10, [x28, #{fpcr}]", "cmp x9, x10", "b.eq 2f", "msr fpcr, x10", "2:",
    "ldr x9, [x28, #{fpsr}]", "msr fpsr, x9", "ldr x9, [x28, #{nzcv}]", "msr nzcv, x9",
    "ldp q0, q1, [x16, #{v}]", "ldp q2, q3, [x16, #{v} + 32]", "ldp q4, q5, [x16, #{v} + 64]", "ldp q6, q7, [x16, #{v} + 96]",
    "ldp q8, q9, [x16, #{v} + 128]", "ldp q10, q11, [x16, #{v} + 160]", "ldp q12, q13, [x16, #{v} + 192]", "ldp q14, q15, [x16, #{v} + 224]",
    "ldp q16, q17, [x16, #{v} + 256]", "ldp q18, q19, [x16, #{v} + 288]", "ldp q20, q21, [x16, #{v} + 320]", "ldp q22, q23, [x16, #{v} + 352]",
    "ldp q24, q25, [x16, #{v} + 384]", "ldp q26, q27, [x16, #{v} + 416]", "ldp q28, q29, [x16, #{v} + 448]", "ldp q30, q31, [x16, #{v} + 480]",
    "ldp x0, x1, [x16, #{x} + 128]", "stp x0, x1, [x28, #{way}]", "ldr x0, [x16, #{x} + 144]", "ldr x1, [x16, #{x} + 224]", "stp x0, x1, [x28, #{x18}]",
    "ldr x0, [x16, #{sp}]", "mov sp, x0",
    "ldp x0, x1, [x16, #{x}]", "ldp x2, x3, [x16, #{x} + 16]", "ldp x4, x5, [x16, #{x} + 32]", "ldp x6, x7, [x16, #{x} + 48]",
    "ldp x8, x9, [x16, #{x} + 64]", "ldp x10, x11, [x16, #{x} + 80]", "ldp x12, x13, [x16, #{x} + 96]", "ldp x14, x15, [x16, #{x} + 112]",
    "ldp x19, x20, [x16, #{x} + 152]", "ldp x21, x22, [x16, #{x} + 168]", "ldp x23, x24, [x16, #{x} + 184]", "ldp x25, x26, [x16, #{x} + 200]",
    "ldr x27, [x16, #{x} + 216]", "ldp x29, x30, [x16, #{x} + 232]",
    "br x17",
    // back to who called `tinydroid_enter`; x17 says why, x16 and x17 of the guest are in `way`
    ".globl _tinydroid_leave", ".p2align 4", "_tinydroid_leave:",
    "str x17, [x28, #{why}]", "ldr x16, [x28, #{cpu}]",
    "stp x0, x1, [x16, #{x}]", "stp x2, x3, [x16, #{x} + 16]", "stp x4, x5, [x16, #{x} + 32]", "stp x6, x7, [x16, #{x} + 48]",
    "stp x8, x9, [x16, #{x} + 64]", "stp x10, x11, [x16, #{x} + 80]", "stp x12, x13, [x16, #{x} + 96]", "stp x14, x15, [x16, #{x} + 112]",
    "stp x19, x20, [x16, #{x} + 152]", "stp x21, x22, [x16, #{x} + 168]", "stp x23, x24, [x16, #{x} + 184]", "stp x25, x26, [x16, #{x} + 200]",
    "str x27, [x16, #{x} + 216]", "stp x29, x30, [x16, #{x} + 232]",
    "ldp x0, x1, [x28, #{way}]", "stp x0, x1, [x16, #{x} + 128]", "ldp x0, x1, [x28, #{x18}]", "str x0, [x16, #{x} + 144]", "str x1, [x16, #{x} + 224]",
    "mov x0, sp", "str x0, [x16, #{sp}]",
    "mrs x0, nzcv", "str x0, [x28, #{nzcv}]", "mrs x0, fpsr", "str x0, [x28, #{fpsr}]", "mrs x0, fpcr", "str x0, [x28, #{fpcr}]",
    "stp q0, q1, [x16, #{v}]", "stp q2, q3, [x16, #{v} + 32]", "stp q4, q5, [x16, #{v} + 64]", "stp q6, q7, [x16, #{v} + 96]",
    "stp q8, q9, [x16, #{v} + 128]", "stp q10, q11, [x16, #{v} + 160]", "stp q12, q13, [x16, #{v} + 192]", "stp q14, q15, [x16, #{v} + 224]",
    "stp q16, q17, [x16, #{v} + 256]", "stp q18, q19, [x16, #{v} + 288]", "stp q20, q21, [x16, #{v} + 320]", "stp q22, q23, [x16, #{v} + 352]",
    "stp q24, q25, [x16, #{v} + 384]", "stp q26, q27, [x16, #{v} + 416]", "stp q28, q29, [x16, #{v} + 448]", "stp q30, q31, [x16, #{v} + 480]",
    "ldr x9, [x28, #{hfpcr}]", "cmp x0, x9", "b.eq 2f", "msr fpcr, x9", "2:", "ldr x9, [x28, #{host}]", "mov sp, x9",
    "ldp d14, d15, [sp, #144]", "ldp d12, d13, [sp, #128]", "ldp d10, d11, [sp, #112]", "ldp d8, d9, [sp, #96]",
    "ldp x27, x28, [sp, #80]", "ldp x25, x26, [sp, #64]", "ldp x23, x24, [sp, #48]", "ldp x21, x22, [sp, #32]", "ldp x19, x20, [sp, #16]", "ldp x29, x30, [sp], #176", "ret",
    cpu = const offset_of!(Own, cpu), host = const offset_of!(Own, host), hfpcr = const offset_of!(Own, hfpcr), fpcr = const offset_of!(Own, fpcr), fpsr = const offset_of!(Own, fpsr),
    nzcv = const offset_of!(Own, nzcv), way = const offset_of!(Own, way), x18 = const offset_of!(Own, x18), why = const offset_of!(Own, why),
    v = const offset_of!(Cpu, v), x = const offset_of!(Cpu, x), sp = const offset_of!(Cpu, sp),
);

// ---- instructions that we write ----
const NOP: u32 = 0xd503_201f;
fn ldr(t: u32, o: u32) -> u32 { 0xf940_0000 | o / 8 << 10 | 28 << 5 | t }
fn str(t: u32, o: u32) -> u32 { 0xf900_0000 | o / 8 << 10 | 28 << 5 | t }
fn ldp(t: u32, u: u32, o: u32) -> u32 { 0xa940_0000 | o / 8 << 15 | u << 10 | 28 << 5 | t }
fn stp(t: u32, u: u32, o: u32) -> u32 { 0xa900_0000 | o / 8 << 15 | u << 10 | 28 << 5 | t }
fn b_(from: usize, to: usize) -> u32 { 0x1400_0000 | (to as i64 - from as i64) as u32 & 0x3ff_ffff }
/// Look at the page: ldr wzr, [x28, #POLL]
const LOOK: u32 = 0xb940_0000 | (POLL / 4) << 10 | 28 << 5 | 31;

// ---- instructions of the guest ----
/// Which of the four places in an instruction name general registers: bits 0, 5, 10 and 16. None: better not here
#[derive(Clone, Copy, PartialEq, Debug)]
struct Names(u8);
const D: u8 = 1;
const N: u8 = 2;
const A: u8 = 4;
const M: u8 = 8;
const PLACE: [u32; 4] = [0, 5, 10, 16];
fn ours(r: u32) -> bool { r == 18 || r == 28 }
fn names(i: u32) -> Option<Names> {
    let some = |n: u8| Some(Names(n));
    // it is not known what this is: right as long as it cannot name one of the two. If this processor does not know it either, the interpreter gets it.
    let odd = || if PLACE.iter().any(|p| ours(i >> p & 31)) { None } else { Some(Names(0)) };
    match i >> 25 & 15 {
        8 | 9 => match i >> 23 & 7 { 2 | 4 | 6 => some(D | N), 5 => some(D), 7 => some(D | N | M), _ => None },
        4 | 6 | 12 | 14 => {
            let v = i >> 26 & 1 != 0;
            match i >> 24 & 0x3f {
                0x08 => {
                    let (o2, o1) = (i >> 23 & 1, i >> 21 & 1);
                    if o2 == 0 && o1 == 1 && i >> 31 == 0 { // CASP: two registers each
                        if [0, 16].iter().any(|p| matches!(i >> p & 31, 18 | 28)) { return None; }
                        return some(N);
                    }
                    some(D | N | M | if o1 == 1 && o2 == 0 { A } else { 0 })
                }
                0x0c | 0x0d => some(N | if i >> 23 & 1 != 0 { M } else { 0 }),
                0x19 if i >> 21 & 1 == 0 && i >> 10 & 3 == 0 => some(D | N),
                _ if i >> 27 & 7 == 5 => some(N | if v { 0 } else { D | A }),
                _ if i >> 27 & 7 == 7 => {
                    // (what a prefetch has there is no register)
                    let t = if v || i >> 30 == 3 && i >> 22 & 3 == 2 { 0 } else { D };
                    if i >> 24 & 1 != 0 || i >> 21 & 1 == 0 { return some(N | t); }
                    match i >> 10 & 3 { 2 => some(N | M | t), 0 if !v => some(D | N | M), _ => None }
                }
                _ => odd(),
            }
        }
        5 | 13 => {
            if i >> 28 & 1 == 0 { return some(D | N | M); }
            if i >> 24 & 1 != 0 { return some(D | N | A | M); }
            match i >> 21 & 7 {
                0 => if i >> 10 & 63 == 0 { some(D | N | M) } else { None },
                2 => some(N | if i >> 11 & 1 == 0 { M } else { 0 }),
                4 => some(D | N | M),
                6 => if i >> 30 & 1 != 0 { if i >> 16 & 31 != 0 { None } else { some(D | N) } } else if i >> 10 & 63 == 12 || i >> 10 & 63 < 2 || i >> 10 & 63 == 4 || i >> 10 & 63 == 5 { None } else { some(D | N | M) },
                _ => None,
            }
        }
        7 | 15 => {
            if i >> 24 & 0x7f == 0x1e {
                let op = i >> 16 & 7;
                if i >> 21 & 1 == 0 { return some(if op == 2 || op == 3 { N } else { D }); }
                if i >> 10 & 63 == 0 { return some(if matches!(op, 2 | 3 | 7) { N } else { D }); }
                return some(0);
            }
            if i & 0xbfe0_8400 == 0x0e00_0400 { return some(match i >> 11 & 15 { 1 | 3 => N, 5 | 7 => D, _ => 0 }); }
            some(0)
        }
        _ => None,
    }
}
/// The same instruction with others in place of the two registers, and which ones: (the register, its place in `Own`)
fn lent(i: u32, n: Names) -> (u32, [Option<(u32, u32)>; 2]) {
    let mut out = [None; 2];
    let mut w = i;
    let mut free = [17, 16, 15, 14, 13, 12].into_iter().filter(|r| PLACE.iter().all(|p| i >> p & 31 != *r));
    for (k, (r, at)) in [(28, own!(x28)), (18, own!(x18))].into_iter().enumerate() {
        let mut t = None;
        for (j, p) in PLACE.iter().enumerate() { if n.0 >> j & 1 != 0 && i >> p & 31 == r { let t = *t.get_or_insert_with(|| free.next().unwrap()); w = w & !(31 << p) | t << p; } }
        out[k] = t.map(|t| (t, at));
    }
    (w, out)
}
fn is_literal(i: u32) -> bool { i >> 27 & 7 == 3 && i >> 24 & 3 == 0 }
/// Which of the registers that are lent for this instruction have to be put back when it falls: (register, where it is)
fn owed(i: u32) -> [Option<u32>; 2] {
    if is_literal(i) { return [if i >> 26 & 1 != 0 || ours(i & 31) { Some(17) } else { None }, None]; }
    match names(i).or(if i >> 24 == 0xd5 { Some(Names(D)) } else { None }) { Some(n) => lent(i, n).1.map(|x| x.map(|x| x.0)), None => [None; 2] }
}

/// A piece of the program that is there: where from, how many instructions, where its code is, and where in `steps` the lengths of its instructions are. `dead`: it is not to be entered any more
struct Piece { lo: u64, n: u32, at: u32, len: u32, step: u32, dead: bool }
#[derive(Default, Clone, Copy)]
struct Quick(u64);
impl std::hash::Hasher for Quick { fn finish(&self) -> u64 { self.0 } fn write(&mut self, b: &[u8]) { for b in b { self.0 = self.0 << 8 | *b as u64; } } fn write_u64(&mut self, v: u64) { let h = v.wrapping_mul(0x9e37_79b9_7f4a_7c15); self.0 = h ^ h >> 32; } }
impl std::hash::BuildHasher for Quick { type Hasher = Quick; fn build_hasher(&self) -> Quick { Quick(0) } }
#[derive(Clone, Copy, Default, Debug)]
pub struct Stats { pub pieces: u64, pub ins: u64, pub bytes: u64, pub flushes: u64, pub gone: u64, pub links: u64, pub steps: u64, pub looks: u64, pub slices: u64, pub falls: u64, pub ns: u64 }
pub struct Jit {
    s: Space,
    top: usize,
    /// Where one can go in: address of the guest and place in the space
    goals: HashMap<u64, u32, Quick>,
    /// In the order of their code
    pieces: Vec<Piece>,
    steps: Vec<u8>,
    /// Which pieces have something of a page of the guest
    pages: HashMap<u64, Vec<u32>, Quick>,
    /// Another number whenever all code goes
    era: u32,
    link: usize, step: usize, look: usize, out: [usize; 2],
    pub stats: Stats,
}
static mut J: Option<Box<Jit>> = None;
/// 0: not decided, 1: off, 2: on
static mut ON: u8 = 0;
static mut OFFER: Option<fn() -> Result<(), &'static str>> = None;
static mut WHY: Option<&'static str> = None;
/// The host knows how to get memory for code. It is asked when native code runs for the first time.
pub fn offer(f: fn() -> Result<(), &'static str>) { unsafe { OFFER = Some(f); } }
#[cold]
fn first() -> bool { unsafe { if let Some(f) = OFFER { if let Err(e) = f() { WHY = Some(e); } } if ON == 0 { ON = 1; } ON == 2 } }
pub fn why() -> Option<&'static str> { unsafe { let w = WHY; WHY = None; w } }
#[allow(static_mut_refs)]
pub fn jit() -> Option<&'static mut Jit> { unsafe { J.as_deref_mut() } }
#[inline(always)]
pub fn on() -> bool { match unsafe { ON } { 2 => true, 1 => false, _ => first() } }
pub fn held() -> usize { jit().map_or(0, |j| j.top) }
pub fn report() -> String { jit().map_or("native: off".into(), |j| format!("native: {:?}, {} KiB of code, {} goals", j.stats, j.top >> 10, j.goals.len())) }
pub fn game(_: bool) {}
pub fn provide(s: Space) {
    let mut j = Box::new(Jit { s, top: 0, goals: Default::default(), pieces: vec![], steps: vec![], pages: Default::default(), era: 0, link: 0, step: 0, look: 0, out: [0; 2], stats: Default::default() });
    j.fixed();
    unsafe { J = Some(j); ON = 2; }
    std::thread::Builder::new().name("slices".into()).stack_size(64 << 10).spawn(slices).expect("a thread for the time");
}
/// Something of the guest between these addresses is another thing from now on, or gone.
pub fn invalidate(a: u64, n: u64) { if let Some(j) = jit() { j.forget(a, n); } }

// ---- threads of this computer (crate::hands) ----
/// So many have a number: the first one, and the helpers, which have the last ones and never run code of the guest
pub const HANDS: usize = 10;
thread_local! { static ME: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
#[inline(always)]
pub fn me() -> usize { ME.with(|m| m.get()) }
pub fn i_am(k: usize) { ME.with(|m| m.set(k)); }
/// Does more than one run code of the guest? Never: what is in here belongs to the first.
#[inline(always)]
pub const fn many() -> bool { false }
pub fn crowd(_: bool) {}
pub fn waits_for(_: usize) -> u32 { 0 }

// ---- when a slice is over ----
static RUNS: AtomicU32 = AtomicU32::new(0);
static INSIDE: AtomicBool = AtomicBool::new(false);
static RESTS: AtomicBool = AtomicBool::new(false);
static PAGE: AtomicU64 = AtomicU64::new(0);
static WAKE: (std::sync::Mutex<()>, std::sync::Condvar) = (std::sync::Mutex::new(()), std::sync::Condvar::new());
fn slices() {
    let Some(lock) = jit().map(|j| j.s.lock) else { return };
    let (mut was, mut quiet) = (0, 0);
    loop {
        std::thread::sleep(std::time::Duration::from_micros(500));
        let now = RUNS.load(SeqCst);
        if INSIDE.load(SeqCst) && now == was { lock(PAGE.load(Relaxed) as usize, true); quiet = 0; continue; }
        quiet = if now == was { quiet + 1 } else { 0 };
        was = now;
        if quiet < 40 { continue; }
        // nobody computes: sleep until somebody does
        let mut g = WAKE.0.lock().unwrap();
        RESTS.store(true, SeqCst);
        while RESTS.load(SeqCst) && RUNS.load(SeqCst) == now { g = WAKE.1.wait(g).unwrap(); }
        RESTS.store(false, SeqCst);
        quiet = 0;
    }
}

/// What is being written
struct Gen { w: Vec<u32>, at: usize, /* where the instructions of the guest begin in there */ idx: Vec<u32>, /* branches, and where they want to go */ jumps: Vec<(usize, u64)>, /* ways in: which instruction, and where */ ways: Vec<(u64, usize)>, miss: Vec<usize> }
impl Gen {
    fn e(&mut self, w: u32) { self.w.push(w); }
    fn mov(&mut self, r: u32, v: u64) {
        let mut first = true;
        for k in 0..4u32 { let p = (v >> (k * 16)) as u32 & 0xffff; if p != 0 { self.e(if first { 0xd280_0000 } else { 0xf280_0000 } | k << 21 | p << 5 | r); first = false; } }
        if first { self.e(0xd280_0000 | r); }
    }
    /// The next instruction can be reached from outside: there x16 and x17 come out of `way`. Nobody falls into this from above.
    fn way(&mut self, pc: u64) { self.e(ldp(16, 17, own!(way))); let n = self.w.len(); self.ways.push((pc, n)); }
    /// Out, with an address of the guest behind the code
    fn out(&mut self, to: usize, pc: u64) { self.e(stp(16, 17, own!(way))); self.e(0x1000_0000 | 2 << 5 | 16); let f = self.at + self.w.len(); self.e(b_(f, to)); self.e(pc as u32); self.e((pc >> 32) as u32); }
    fn plain(&mut self, i: u32, n: Names) {
        let (w, l) = lent(i, n);
        for (k, x) in l.iter().enumerate() { if let Some((t, at)) = x { self.e(str(*t, own!(lent) + k as u32 * 8)); self.e(ldr(*t, *at)); } }
        self.e(w);
        for (k, x) in l.iter().enumerate() { if let Some((t, at)) = x { self.e(str(*t, *at)); self.e(ldr(*t, own!(lent) + k as u32 * 8)); } }
    }
    fn jump(&mut self, i: u32, to: u64) { self.jumps.push((self.w.len(), to)); self.e(i); }
    /// To where register `r` says
    fn far(&mut self, r: u32, back: Option<u64>) {
        self.e(stp(16, 17, own!(way)));
        self.e(str(15, own!(way15)));
        if ours(r) { self.e(ldr(16, if r == 18 { own!(x18) } else { own!(x28) })); } else if r != 16 { self.e(0xaa00_03e0 | r << 16 | 16); }
        if let Some(p) = back { self.mov(30, p); }
        self.e(0xd342_3400 | 16 << 5 | 15); // ubfx x15, x16, #2, #12
        self.e(0x9140_0000 | GOALS << 10 | 28 << 5 | 17); // add x17, x28, #GOALS, lsl #12
        self.e(0x8b00_1000 | 15 << 16 | 17 << 5 | 17); // add x17, x17, x15, lsl #4
        self.e(0xa940_0000 | 17 << 10 | 17 << 5 | 15); // ldp x15, x17, [x17]
        self.e(0xcb00_0000 | 16 << 16 | 15 << 5 | 15); // sub x15, x15, x16
        self.miss.push(self.w.len());
        self.e(0xb500_0000 | 15); // cbnz x15
        self.e(ldr(15, own!(way15)));
        self.e(0xd61f_0000 | 17 << 5);
    }
}
impl Jit {
    fn rx(&self, at: usize) -> u64 { (self.s.rx + at) as u64 }
    fn put(&self, at: usize, w: &[u32]) { unsafe { std::ptr::copy_nonoverlapping(w.as_ptr(), (self.s.rw + at) as *mut u32, w.len()); } (self.s.fresh)(self.s.rx + at, w.len() * 4); }
    /// One instruction that others may be about to run
    fn patch(&self, at: usize, w: u32) { unsafe { &*((self.s.rw + at) as *const AtomicU32) }.store(w, Release); (self.s.fresh)(self.s.rx + at, 4); }
    fn own(&self) -> &'static mut Own { unsafe { &mut *((self.s.own + AT) as *mut Own) } }
    fn near(&self, pc: u64) -> &'static mut [u64; 2] { unsafe { &mut *((self.s.own + 0x8000) as *mut [u64; 2]).add((pc >> 2) as usize & (NEAR - 1)) } }
    /// Ways out that are there once
    fn fixed(&mut self) {
        PAGE.store((self.s.own + AT) as u64 + POLL as u64, Relaxed);
        self.own().leave = tinydroid_leave as *const () as usize as u64;
        let mut w = vec![ldr(16, own!(leave)), 0xd61f_0000 | 16 << 5];
        let why = |w: &mut Vec<u32>, k: u64| { w.push(0xd280_0000 | (k as u32) << 5 | 17); let n = w.len(); w.push(b_(n, 0)); };
        for k in [LINK, STEP] { if k == LINK { self.link = w.len(); } else { self.step = w.len(); } w.extend([str(16, own!(site)), 0xf940_0000 | 16 << 5 | 16, str(16, own!(pc))]); why(&mut w, k); }
        self.look = w.len();
        w.extend([str(16, own!(pc)), ldr(15, own!(way15))]);
        why(&mut w, LOOKUP);
        for (n, k) in [SLICE, FELL].into_iter().enumerate() { self.out[n] = w.len(); w.push(stp(16, 17, own!(way))); why(&mut w, k); }
        assert!(w.len() * 4 <= FIXED);
        self.put(0, &w);
        self.top = FIXED;
    }
    fn flush(&mut self) {
        self.goals.clear(); self.pieces.clear(); self.steps.clear(); self.pages.clear();
        for k in 0..NEAR { *self.near(k as u64 * 4) = [0; 2]; }
        (self.s.drop)(FIXED, self.top - FIXED);
        self.top = FIXED;
        self.era += 1;
        self.stats.flushes += 1;
    }
    fn room(&mut self, n: usize) { if self.top + n > self.s.len { self.flush(); } }
    fn forget(&mut self, a: u64, n: u64) {
        if self.pieces.is_empty() || n == 0 { return; }
        let e = a.saturating_add(n);
        let (p, q) = (a >> 12, e - 1 >> 12);
        let mut l: Vec<u32> = if q - p < self.pages.len() as u64 { (p..=q).filter_map(|p| self.pages.get(&p)).flatten().copied().collect() } else { self.pages.iter().filter(|x| *x.0 >= p && *x.0 <= q).flat_map(|x| x.1.iter().copied()).collect() };
        l.sort_unstable();
        l.dedup();
        for k in l {
            let r = &self.pieces[k as usize];
            if r.dead || r.lo >= e || r.lo + r.n as u64 * 4 <= a { continue; }
            let (lo, hi, from, to) = (r.lo, r.lo + r.n as u64 * 4, r.at, r.at + r.len);
            self.pieces[k as usize].dead = true;
            self.stats.gone += 1;
            let mut pc = lo;
            while pc < hi {
                if let Some(at) = self.goals.get(&pc).copied().filter(|x| *x >= from && *x < to) {
                    // who has a direct way to it comes to ask
                    let mut g = Gen { w: vec![], at: self.top / 4, idx: vec![], jumps: vec![], ways: vec![], miss: vec![] };
                    if self.top + 64 > self.s.len { return self.flush(); }
                    g.out(self.link, pc);
                    self.put(self.top, &g.w);
                    self.patch(at as usize, b_(at as usize / 4, self.top / 4));
                    self.top += g.w.len() * 4;
                    self.goals.remove(&pc);
                    let t = self.near(pc);
                    if t[0] == pc { *t = [0; 2]; }
                }
                pc += 4;
            }
        }
        for p in p..=q { if self.pages.is_empty() || q - p > 1 << 20 { break; } if let Some(v) = self.pages.get_mut(&p) { let r = &self.pieces; v.retain(|k| !r[*k as usize].dead); if v.is_empty() { self.pages.remove(&p); } } }
    }
    /// Where the code for `pc` is; it is made if it is not there. None: nothing can be read at `pc`
    fn find(&mut self, pc: u64) -> Option<u32> { if let Some(a) = self.goals.get(&pc) { return Some(*a); } self.translate(pc) }
    fn translate(&mut self, pc: u64) -> Option<u32> {
        trap::word(pc)?;
        let t = std::time::Instant::now();
        self.room(ROOM);
        let mut g = Gen { w: Vec::with_capacity(1024), at: self.top / 4, idx: vec![], jumps: vec![], ways: vec![], miss: vec![] };
        let (mut p, mut page) = (pc, pc >> 12);
        g.way(pc);
        // whether one gets to the next instruction from the one before
        let mut falls = true;
        while g.idx.len() < LONG {
            if p >> 12 != page { if trap::word(p).is_none() { break; } page = p >> 12; }
            // nobody comes from above: go on only if a branch leads there or a little further
            if !falls && !g.jumps.iter().any(|x| x.1 >= p && x.1 < p + 256) { break; }
            let i = unsafe { *(p as usize as *const u32) };
            g.idx.push(g.w.len() as u32);
            falls = self.one(&mut g, i, p);
            p += 4;
        }
        if falls { g.jump(0x1400_0000, p); }
        // where the branches go
        for (k, to) in std::mem::take(&mut g.jumps) {
            let i = g.w[k];
            let d = to.wrapping_sub(pc) / 4;
            let wide = i >> 26 & 31 == 5;
            let (bits, low) = if wide { (26, 0) } else if i >> 25 & 0x3f == 0x1b { (14, 5) } else { (19, 5) };
            let fits = |to: i64| { let d = to - (g.at + k) as i64; if d >> (bits - 1) == 0 || d >> (bits - 1) == -1 { Some(d) } else { None } };
            let go = if to & 3 == 0 && to >= pc && (d as usize) < g.idx.len() { fits(g.at as i64 + g.idx[d as usize] as i64) } else { self.goals.get(&to).and_then(|a| fits(*a as i64 / 4)) };
            let go = go.unwrap_or_else(|| { let n = g.w.len(); g.out(self.link, to); n as i64 - k as i64 });
            g.w[k] = i | (go as u32 & (1u32 << bits) - 1) << low;
        }
        if !g.miss.is_empty() { let n = g.w.len(); let f = g.at + n; g.e(b_(f, self.look)); for k in &g.miss { g.w[*k] |= ((n - k) as u32) << 5; } }
        let (at, len) = (self.top, g.w.len() * 4);
        debug_assert!(len <= ROOM);
        self.put(at, &g.w);
        self.top += len;
        let id = self.pieces.len() as u32;
        self.pieces.push(Piece { lo: pc, n: g.idx.len() as u32, at: at as u32, len: len as u32, step: self.steps.len() as u32, dead: false });
        for (k, a) in g.idx.iter().enumerate() { self.steps.push(g.idx.get(k + 1).map_or(0, |b| (b - a) as u8)); }
        for (p, n) in &g.ways { if *p < pc + g.idx.len() as u64 * 4 { self.goals.entry(*p).or_insert((at + n * 4) as u32); } }
        for p in pc >> 12..=pc + g.idx.len() as u64 * 4 - 4 >> 12 { self.pages.entry(p).or_default().push(id); }
        self.stats.pieces += 1; self.stats.ins += g.idx.len() as u64; self.stats.bytes += len as u64; self.stats.ns += t.elapsed().as_nanos() as u64;
        self.goals.get(&pc).copied()
    }
    /// One instruction. False: the next one does not follow it
    fn one(&self, g: &mut Gen, i: u32, pc: u64) -> bool {
        let rel = |v: u32, n: u32| pc.wrapping_add(sext(v as u64, n) << 2);
        // the interpreter does it, and we go on behind it
        let step = |g: &mut Gen| { g.out(self.step, pc); g.way(pc + 4); true };
        match i >> 25 & 15 {
            8 | 9 if i >> 24 & 31 == 16 => {
                let imm = sext(((i >> 5 & 0x7ffff) << 2 | i >> 29 & 3) as u64, 21);
                let v = if i >> 31 != 0 { (pc & !0xfff).wrapping_add(imm << 12) } else { pc.wrapping_add(imm) };
                let r = i & 31;
                if ours(r) { g.e(str(17, own!(lent))); g.mov(17, v); g.e(str(17, if r == 18 { own!(x18) } else { own!(x28) })); g.e(ldr(17, own!(lent))); } else if r != 31 { g.mov(r, v); }
                true
            }
            10 | 11 => match i >> 29 {
                0 | 4 => {
                    let to = rel(i & 0x3ff_ffff, 26);
                    if i >> 31 != 0 { g.mov(30, pc + 4); g.jump(0x1400_0000, to); g.way(pc + 4); return true; }
                    if to <= pc { g.e(LOOK); }
                    g.jump(0x1400_0000, to);
                    false
                }
                1 | 5 | 2 if i >> 29 == 2 && i >> 25 & 1 == 0 || i >> 29 != 2 => {
                    let bit = i >> 29 != 2 && i >> 25 & 1 != 0;
                    let (to, w) = if bit { (rel(i >> 5 & 0x3fff, 14), i & !(0x3fff << 5)) } else { (rel(i >> 5 & 0x7ffff, 19), i & !(0x7ffff << 5)) };
                    if to <= pc { g.e(LOOK); }
                    if i >> 29 == 2 { g.jump(w & !16, to); return true; }
                    let r = i & 31;
                    if !ours(r) { g.jump(w, to); return true; }
                    // over: if it goes there, put the register back and go
                    g.e(str(17, own!(lent))); g.e(ldr(17, if r == 18 { own!(x18) } else { own!(x28) }));
                    let w = (w & !31 | 17) ^ 1 << 24;
                    g.e(w | 3 << 5);
                    g.e(ldr(17, own!(lent)));
                    g.jump(0x1400_0000, to);
                    g.e(ldr(17, own!(lent)));
                    true
                }
                6 if i >> 25 & 1 == 0 && i >> 24 & 1 != 0 => {
                    if i & 0xffff_f01f == 0xd503_201f { return true; } // hints: nothing of them matters here
                    if i & 0xffff_f01f == 0xd503_301f { g.e(i); return true; } // barriers, clrex
                    if i & 0xffff_f000 == 0xd503_3000 { return step(g); }
                    let n = Names(D);
                    match i & !31 {
                        0xd53b_d040 => { let r = i & 31; if ours(r) { g.e(str(17, own!(lent))); g.e(ldr(17, own!(tpidr))); g.e(str(17, if r == 18 { own!(x18) } else { own!(x28) })); g.e(ldr(17, own!(lent))); } else { g.e(ldr(r, own!(tpidr))); } true }
                        // DC ZVA (its 64 bytes are those of this processor), NZCV, FPCR, FPSR
                        0xd50b_7420 | 0xd53b_4200 | 0xd51b_4200 | 0xd53b_4400 | 0xd51b_4400 | 0xd53b_4420 | 0xd51b_4420 => { g.plain(i, n); true }
                        // DC CVAU, CVAC, CIVAC: we hear of new code by IC IVAU
                        0xd50b_7b20 | 0xd50b_7a20 | 0xd50b_7e20 => true,
                        _ => step(g),
                    }
                }
                6 if i >> 25 & 1 != 0 => {
                    let r = i >> 5 & 31;
                    match i >> 21 & 15 {
                        // (a program may go around with these alone)
                        0 | 8 => { if r != 17 && r != 16 { g.e(LOOK); } g.far(r, None); false }
                        1 | 9 => { g.far(r, Some(pc + 4)); g.way(pc + 4); true }
                        2 => { g.far(if i >> 10 & 63 != 0 { 30 } else { r }, None); false }
                        _ => step(g),
                    }
                }
                _ => step(g),
            },
            4 | 6 | 12 | 14 if is_literal(i) => {
                let (a, r, k) = (rel(i >> 5 & 0x7ffff, 19), i & 31, i >> 30);
                if i >> 26 & 1 != 0 {
                    if k == 3 { return step(g); }
                    g.e(str(17, own!(lent))); g.mov(17, a); g.e([0xbd40_0000, 0xfd40_0000, 0x3dc0_0000][k as usize] | 17 << 5 | r); g.e(ldr(17, own!(lent)));
                    return true;
                }
                if k == 3 { return true; }
                if r == 31 { return step(g); }
                let op = [0xb940_0000u32, 0xf940_0000, 0xb980_0000][k as usize];
                if ours(r) { g.e(str(17, own!(lent))); g.mov(17, a); g.e(op | 17 << 5 | 17); g.e(str(17, if r == 18 { own!(x18) } else { own!(x28) })); g.e(ldr(17, own!(lent))); }
                else { g.mov(r, a); g.e(op | r << 5 | r); }
                true
            }
            _ => match names(i) { Some(n) => { g.plain(i, n); true } None => step(g) },
        }
    }
    /// Which instruction of the guest is at this place: its address
    fn whence(&self, at: usize) -> Option<u64> {
        let k = self.pieces.partition_point(|p| p.at as usize <= at).checked_sub(1)?;
        let p = &self.pieces[k];
        if at >= (p.at + p.len) as usize { return None; }
        // (in front of the first one is the way in)
        let (mut a, mut n) = (p.at as usize + 4, 0);
        while n + 1 < p.n { let s = self.steps[(p.step + n) as usize] as usize * 4; if at < a + s { break; } a += s; n += 1; }
        Some(p.lo + n as u64 * 4)
    }
}
/// Runs guest code inside of a guard (`Cpu::go`), as the interpreter does: what it leaves in `c` when something is to be done outside is the same.
pub(super) fn steps(c: &mut Cpu, _n: u32) -> u32 {
    let j = jit().unwrap();
    let o = j.own();
    (o.cpu, o.tpidr, o.fpcr, o.fpsr, o.nzcv) = (c as *mut Cpu as u64, c.tpidr, c.fpcr as u64, c.fpsr as u64, c.nzcv() as u64);
    let begun = std::time::Instant::now();
    RUNS.fetch_add(1, SeqCst);
    if RESTS.load(SeqCst) { let _g = WAKE.0.lock().unwrap(); RESTS.store(false, SeqCst); WAKE.1.notify_one(); }
    let mut site = None;
    loop {
        let near = *j.near(c.pc);
        let code = if near[0] == c.pc && site.is_none() && near[1] != 0 { near[1] } else {
            let Some(at) = j.find(c.pc) else { c.one(); break; };
            // (what was left is gone if everything had to go)
            if let Some((s, era)) = site.take() { if era == j.era { let s = s as usize - j.s.rx - 8; j.patch(s, b_(s / 4, at as usize / 4)); j.stats.links += 1; } }
            j.rx(at as usize - 4)
        };
        INSIDE.store(true, SeqCst);
        unsafe { tinydroid_enter(j.s.own + AT, code); }
        INSIDE.store(false, SeqCst);
        c.pc = unsafe { (&o.pc as *const u64).read_volatile() };
        match unsafe { (&o.why as *const u64).read_volatile() } {
            LINK => site = Some((o.site, j.era)),
            LOOKUP => { j.stats.looks += 1; if let Some(at) = j.find(c.pc) { *j.near(c.pc) = [c.pc, j.rx(at as usize - 4)]; } }
            SLICE => { j.stats.slices += 1; break; }
            w => {
                if w == STEP { j.stats.steps += 1; } else { j.stats.falls += 1; }
                (c.fpcr, c.fpsr) = (o.fpcr as u32, o.fpsr as u32);
                c.set_nzcv(o.nzcv as u32);
                c.one();
                if c.stop.is_some() { return used(begun); }
                (o.tpidr, o.fpcr, o.fpsr, o.nzcv) = (c.tpidr, c.fpcr as u64, c.fpsr as u64, c.nzcv() as u64);
                continue;
            }
        }
    }
    if c.stop.is_none() { (c.fpcr, c.fpsr) = (o.fpcr as u32, o.fpsr as u32); c.set_nzcv(o.nzcv as u32); }
    used(begun)
}
/// Nobody counts: about so many instructions fit into that time.
fn used(t: std::time::Instant) -> u32 { (t.elapsed().as_nanos() as u64 * 3).clamp(1, 1 << 30) as u32 }
/// A fault, or an instruction that this processor does not know, in code of ours: `x` are x0 to x28. True if execution goes on at `pc`.
pub fn fell(x: &mut [u64; 29], pc: &mut u64, a: u64) -> bool {
    let Some(j) = jit() else { return false };
    let at = (*pc as usize).wrapping_sub(j.s.rx);
    if at >= j.top { return false; }
    let Some(g) = j.whence(at) else { return false };
    let o = j.own();
    let page = PAGE.load(Relaxed);
    let look = a == page && unsafe { *((j.s.rx + at) as *const u32) } == LOOK;
    if look { (j.s.lock)(page as usize, false); }
    else { for (k, r) in owed(unsafe { *(g as usize as *const u32) }).into_iter().enumerate() { if let Some(r) = r { x[r as usize] = o.lent[k]; } } }
    o.pc = g;
    *pc = j.rx(j.out[!look as usize] * 4);
    true
}
