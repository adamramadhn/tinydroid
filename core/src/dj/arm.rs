//! Writes ARM64 machine code, for a translator that thinks in terms of x86-64 (gen.rs, `stubs`).
//!
//! It has the operations of `a64::jit::x86::Asm`, under the same names and with the same registers, operands and conditions. Each becomes one instruction here if
//! there is one for it, or a few. What is different:
//!
//! - A call leaves the way back in x30. Whoever calls somebody else puts it on the stack first (`lr`), and `ret` takes it from there; `ret_` is for those who did not.
//! - Everything on the stack takes 16 bytes.
//! - Few instructions set flags. An operation only notes what the flags would say (`Fl`), and who asks for a condition gets them: often it is enough to let an instruction
//!   that is there already set them.
//! - Jumps have their distance somewhere in the instruction: `link` puts it there.
#[allow(dead_code)]
#[path = "../a64/jit/x86.rs"]
mod names;
pub use names::{at, idx, Mem, Rm, A, ADD, AE, AND, B, BE, CMP, E, G, GE, IMUL, L, LE, N, NE, NEG, NOT, NOX, OR, P66, PF2, PF3, P_, RAX, RBP, RBX, RCX, RDI, RDX, RSI, S, SAR, SHL, SHR, SUB, XOR};
use names::{NO, NP, NS, O};
use Rm::*;

/// The registers of this machine for those of the other one: rdi, rsi, rdx, rcx, r8 and r9 bring arguments there, x0 to x5 here; rbx, rbp and r12 to r15 survive calls.
/// The result of a function goes from x0 and x1 to where rax and rdx are.
const REG: [u8; 16] = [8, 3, 2, 19, 31, 20, 1, 0, 4, 5, 6, 7, 21, 22, 23, 24];
/// For addresses, for operands from memory, for constants
const T: u32 = 16;
const U: u32 = 17;
const W: u32 = 9;
const LR: u32 = 30;
/// For operands with a point; v8 to v15 belong to others
const V: u32 = 31;
fn r(k: u8) -> u32 { REG[k as usize] as u32 }
fn v(k: u8) -> u32 { if k < 8 { k as u32 } else { k as u32 + 8 } }

/// What made the flags
#[derive(Clone, Copy, PartialEq, Debug)]
enum How { Sub, Add, Logic, Point }
#[derive(Clone, Copy, PartialEq, Debug)]
enum Fl {
    /// nobody knows
    No,
    Set(How),
    /// the instruction at this place sets them if these bits are added to it
    Can(usize, u32, How),
    /// they are to say something about what is in this register
    Of(bool, u32),
    /// the same, and the carry is what the zero flag says now, turned around: a one that was shifted out
    Out(bool, u32),
}

pub struct Asm { pub b: Vec<u8>, pub at: u64, pub bmi: bool, fl: Fl, /* the flags of those who jump */ jumps: Vec<(usize, Fl)>, /* where nobody gets to from above */ end: usize, /* the newest instruction that reads a constant */ hole: usize, /* a condition that cannot be asked for */ pub bad: bool }

/// The bits of a constant for logical instructions, if it is one of those that they can have
fn mask(v: u64, w: bool) -> Option<u32> {
    let v = if w { v } else { v & 0xffff_ffff | v << 32 };
    if v == 0 || v == !0 { return None; }
    let mut n = 64;
    while n > 2 && { let h = n / 2; let m = (1u64 << h) - 1; v & m == v >> h & m } { n /= 2; }
    let m = if n == 64 { !0 } else { (1u64 << n) - 1 };
    let x = v & m;
    let ones = x.count_ones();
    // turned so that all of its ones are at the lower end
    let turn = (0..n).find(|t| (x >> t | if *t == 0 { 0 } else { x << (n - t) }) & m == (1u64 << ones) - 1)?;
    Some(((n == 64) as u32) << 22 | ((n - turn) % n) << 16 | ((!(n * 2 - 1) & 63) | (ones - 1)) << 10)
}

impl Asm {
    pub fn new(at: u64, _avx: bool, bmi: bool) -> Asm { Asm { b: Vec::with_capacity(4096), at, bmi, fl: Fl::No, jumps: vec![], end: usize::MAX, hole: 0, bad: false } }
    #[inline] pub fn len(&self) -> usize { self.b.len() }
    pub fn here(&self) -> u64 { self.at + self.b.len() as u64 }
    #[inline] pub fn u8(&mut self, v: u8) { self.b.push(v); }
    pub fn u16(&mut self, v: u16) { self.b.extend_from_slice(&v.to_le_bytes()); }
    pub fn u32(&mut self, v: u32) { self.b.extend_from_slice(&v.to_le_bytes()); }
    pub fn u64(&mut self, v: u64) { self.b.extend_from_slice(&v.to_le_bytes()); }
    /// Behind bytes that are no code: here code may begin
    pub fn even(&mut self) { while self.len() & 3 != 0 { self.u8(0); } }
    fn i(&mut self, i: u32) { debug_assert!(self.len() & 3 == 0); self.u32(i); }
    fn sf(w: bool) -> u32 { (w as u32) << 31 }
    /// This register has a new value, by an instruction that says nothing about flags.
    fn wrote(&mut self, d: u32) { match self.fl { Fl::Of(_, x) if x == d => self.fl = Fl::No, Fl::Out(_, x) if x == d => self.fl = Fl::No, _ => {} } }

    // ---- constants and addresses ----
    fn con(&mut self, d: u32, v: u64) {
        let part = |v: u64, k: u32| (v >> (k * 16)) as u32 & 0xffff;
        let (w, n) = (v >> 32 != 0, if v >> 32 != 0 { 4 } else { 2 });
        let (zeros, ones) = ((0..n).filter(|k| part(v, *k) == 0).count(), (0..n).filter(|k| part(v, *k) == 0xffff).count());
        let least = n as usize - zeros.max(ones);
        if least > 1 {
            if let Some(m) = mask(v, w) { return self.i(Self::sf(w) | 0x3200_03e0 | m | d); }
            // something near the code
            let far = v.wrapping_sub(self.here()) as i64;
            if w && far.unsigned_abs() < 1 << 20 { return self.i(Self::adr(far) | d); }
            if w && far.unsigned_abs() < 1 << 32 { self.page(d, v); if v & 0xfff != 0 { self.i(0x9100_0000 | (v as u32 & 0xfff) << 10 | d << 5 | d); } return; }
        }
        let flip = ones > zeros;
        let mut first = true;
        for k in 0..n {
            let p = part(v, k);
            if p == if flip { 0xffff } else { 0 } { continue; }
            let (op, p) = if !first { (0x7280_0000, p) } else if flip { (0x1280_0000, !p & 0xffff) } else { (0x5280_0000, p) };
            self.i(Self::sf(w) | op | k << 21 | p << 5 | d);
            first = false;
        }
        if first { self.i(Self::sf(w) | if flip { 0x1280_0000 } else { 0x5280_0000 } | d); }
    }
    fn adr(far: i64) -> u32 { 0x1000_0000 | (far as u32 & 3) << 29 | ((far >> 2) as u32) << 5 & 0xff_ffe0 }
    /// The page of an address
    fn page(&mut self, d: u32, a: u64) { let far = (a >> 12) as i64 - (self.here() >> 12) as i64; debug_assert!(far.unsigned_abs() < 1 << 20); self.i(0x8000_0000 | Self::adr(far) | d); }
    /// d = n + k, and no flags
    fn plus(&mut self, w: bool, d: u32, n: u32, k: i64) {
        let (op, a) = if k < 0 { (0x5100_0000, k.unsigned_abs()) } else { (0x1100_0000, k as u64) };
        let mut one = |s: &mut Self, n: u32, sh: u32, k: u64| s.i(Self::sf(w) | op | sh << 22 | (k as u32) << 10 | n << 5 | d);
        if a == 0 { if n != d || !w { self.copy(w, d, n); } }
        else if a < 4096 { one(self, n, 0, a); }
        else if a < 1 << 24 { one(self, n, 1, a >> 12); if a & 0xfff != 0 { one(self, d, 0, a & 0xfff); } }
        else { self.con(W, if w { k as u64 } else { k as u32 as u64 }); self.i(Self::sf(w) | 0x0b00_0000 | W << 16 | n << 5 | d); }
    }
    fn copy(&mut self, w: bool, d: u32, s: u32) { self.i(Self::sf(w) | 0x2a00_03e0 | s << 16 | d); }
    /// Loads and stores of 1 << size bytes. opc: 0 store, 1 load, 2 load and extend the sign to 64 bits, 3 to 32
    fn ls(&mut self, size: u32, point: bool, opc: u32, t: u32, m: Mem) {
        let i = size << 30 | 0x3800_0000 | (point as u32) << 26 | opc << 22 | t;
        let (mut b, d) = (r(m.b), m.d as i64);
        if m.x != NOX {
            debug_assert!(b != 31);
            if d == 0 && (m.s == 0 || m.s as u32 == size) { return self.i(i | 1 << 21 | r(m.x) << 16 | 3 << 13 | ((m.s != 0) as u32) << 12 | 2 << 10 | b << 5); }
            self.i(0x8b00_0000 | r(m.x) << 16 | (m.s as u32) << 10 | b << 5 | T);
            b = T;
        }
        let small = |d: i64| d >= 0 && d & ((1 << size) - 1) == 0 && d >> size < 4096;
        if small(d) { self.i(i | 1 << 24 | ((d >> size) as u32) << 10 | b << 5); }
        else if (-256..256).contains(&d) { self.i(i | (d as u32 & 511) << 12 | b << 5); }
        else if d > 0 && d < 1 << 24 && small(d & 0xfff) { self.i(0x9140_0000 | ((d >> 12) as u32) << 10 | b << 5 | T); self.i(i | 1 << 24 | ((d & 0xfff) as u32 >> size) << 10 | T << 5); }
        else { self.con(W, d as u64); self.i(i | 1 << 21 | W << 16 | 3 << 13 | 2 << 10 | b << 5); }
    }
    /// Load what is at a fixed place near the code: 4 or 8 bytes
    fn fixed(&mut self, wide: bool, point: bool, t: u32, a: u64) {
        let far = a.wrapping_sub(self.here()) as i64;
        self.hole = self.len();
        if far.unsigned_abs() < 1 << 20 { self.i((wide as u32) << 30 | 0x1800_0000 | (point as u32) << 26 | ((far >> 2) as u32) << 5 & 0xff_ffe0 | t); }
        else { self.page(T, a); let size = 2 + wide as u32; debug_assert!(a & ((1 << size) - 1) == 0); self.i(size << 30 | 0x3940_0000 | (point as u32) << 26 | ((a as u32 & 0xfff) >> size) << 10 | T << 5 | t); }
    }
    /// Where the distance of the constant belongs that the newest instruction reads
    pub fn hole(&self) -> usize { self.hole }
    /// The register that an operand is in, or comes to
    fn get(&mut self, w: bool, s: Rm, t: u32) -> u32 { match s { R(k) => return r(k), M(m) => self.ls(2 + w as u32, false, 1, t, m), P(a) => self.fixed(w, false, t, a) } t }
    /// The same with a point. `dbl`: 8 bytes
    fn getx(&mut self, dbl: bool, s: Rm) -> u32 { match s { R(k) => return v(k), M(m) => self.ls(2 + dbl as u32, true, 1, V, m), P(a) => self.fixed(dbl, true, V, a) } V }

    // ---- flags ----
    /// The condition of this machine for one of the other; the flags are made if they are not there.
    fn cc(&mut self, c: u8) -> u32 {
        if let Fl::Out(w, d) = self.fl { if c == B { return 1; } if c == AE { return 0; } self.fl = Fl::Of(w, d); }
        match self.fl {
            Fl::Can(p, bits, how) => { let i = u32::from_le_bytes(self.b[p..p + 4].try_into().unwrap()) | bits; self.b[p..p + 4].copy_from_slice(&i.to_le_bytes()); self.fl = Fl::Set(how); }
            Fl::Of(w, d) => { self.i(Self::sf(w) | 0x7100_001f | d << 5); self.fl = Fl::Set(How::Sub); }
            _ => {}
        }
        let Fl::Set(how) = self.fl else { return self.no(c) };
        match (how, c) {
            (_, E) => 0, (_, NE) => 1,
            // less, or no numbers at all; not greater
            (How::Point, B) => 11, (How::Point, AE) => 10, (How::Point, BE) => 13, (How::Point, A) => 12, (How::Point, P_) => 6, (How::Point, NP) => 7,
            (How::Point, _) => self.no(c),
            (_, S) => 4, (_, NS) => 5, (_, L) => 11, (_, GE) => 10, (_, LE) => 13, (_, G) => 12, (_, O) => 6, (_, NO) => 7,
            (How::Sub, B) => 3, (How::Sub, AE) => 2, (How::Sub, BE) => 9, (How::Sub, A) => 8,
            (How::Add, B) => 2, (How::Add, AE) => 3,
            (How::Logic, A) => 1, (How::Logic, BE) => 0,
            _ => self.no(c),
        }
    }
    /// Nobody knows that condition: this code must not be used.
    fn no(&mut self, c: u8) -> u32 { debug_assert!(false, "condition {c} after {:?}", self.fl); self.bad = true; 0 }

    // ---- moves ----
    pub fn mov(&mut self, w: bool, d: u8, s: impl Into<Rm>) { match s.into() { R(k) => if k != d || !w { self.copy(w, r(d), r(k)); }, s => { self.get(w, s, r(d)); } } self.wrote(r(d)); }
    pub fn store(&mut self, w: bool, m: impl Into<Rm>, s: u8) { let M(m) = m.into() else { unreachable!() }; self.ls(2 + w as u32, false, 0, r(s), m); }
    pub fn store8(&mut self, m: Mem, s: u8) { self.ls(0, false, 0, r(s), m); }
    pub fn store16(&mut self, m: Mem, s: u8) { self.ls(1, false, 0, r(s), m); }
    fn put(&mut self, size: u32, m: Mem, k: u64) { let s = if k == 0 { 31 } else { self.con(U, k); U }; self.ls(size, false, 0, s, m); }
    pub fn store_i(&mut self, w: bool, m: Mem, k: i32) { self.put(2 + w as u32, m, if w { k as i64 as u64 } else { k as u32 as u64 }); }
    pub fn store8_i(&mut self, m: Mem, k: u8) { self.put(0, m, k as u64); }
    pub fn store16_i(&mut self, m: Mem, k: u16) { self.put(1, m, k as u64); }
    pub fn movi(&mut self, d: u8, k: u64) { self.con(r(d), k); self.wrote(r(d)); }
    pub fn lea(&mut self, w: bool, d: u8, m: Mem) {
        let mut b = r(m.b);
        if m.x != NOX { self.i(Self::sf(w) | 0x0b00_0000 | r(m.x) << 16 | (m.s as u32) << 10 | b << 5 | r(d)); b = r(d); if m.d == 0 { return self.wrote(r(d)); } }
        self.plus(w, r(d), b, m.d as i64);
        self.wrote(r(d));
    }
    /// Extension of 8 (n 0), 16 (1) or 32 bits (2) to 64 (w) or 32
    pub fn movzx(&mut self, n: u8, d: u8, s: impl Into<Rm>) {
        match (s.into(), n) { (R(k), 2) => self.copy(false, r(d), r(k)), (R(k), _) => self.i(0x5300_0000 | if n == 0 { 7 } else { 15 } << 10 | r(k) << 5 | r(d)), (M(m), _) => self.ls(n as u32, false, 1, r(d), m), (P(a), _) => { debug_assert!(n == 2); self.fixed(false, false, r(d), a) } }
        self.wrote(r(d));
    }
    pub fn movsx(&mut self, n: u8, w: bool, d: u8, s: impl Into<Rm>) {
        if n == 2 && !w { return self.movzx(2, d, s); }
        match s.into() { R(k) => self.i(Self::sf(w) | 0x1300_0000 | (w as u32) << 22 | [7, 15, 31][n as usize] << 10 | r(k) << 5 | r(d)), M(m) => self.ls(n as u32, false, if w { 2 } else { 3 }, r(d), m), P(_) => unreachable!() }
        self.wrote(r(d));
    }
    pub fn push(&mut self, k: u8) { self.i(0xf81f_0fe0 | r(k)); }
    pub fn pop(&mut self, k: u8) { self.i(0xf841_07e0 | r(k)); self.wrote(r(k)); }

    // ---- arithmetic ----
    /// d = n op m; d 31: only the flags
    fn op(&mut self, op: u8, w: bool, d: u32, n: u32, m: u32) {
        let (i, fl) = match op {
            ADD => (0x0b00_0000, Fl::Can(self.len(), 1 << 29, How::Add)),
            SUB => (0x4b00_0000, Fl::Can(self.len(), 1 << 29, How::Sub)),
            CMP => (0x6b00_0000, Fl::Set(How::Sub)),
            AND => (0x0a00_0000, Fl::Can(self.len(), 3 << 29, How::Logic)),
            OR => (0x2a00_0000, Fl::Of(w, d)),
            XOR => (0x4a00_0000, Fl::Of(w, d)),
            _ => unreachable!(),
        };
        self.i(Self::sf(w) | i | m << 16 | n << 5 | if op == CMP { 31 } else { d });
        self.fl = fl;
    }
    fn opi(&mut self, op: u8, w: bool, d: u32, n: u32, k: i32) {
        if op == AND || op == OR || op == XOR {
            let k = if w { k as i64 as u64 } else { k as u32 as u64 };
            if let Some(m) = mask(k, w) {
                let (i, fl) = match op { AND => (0x1200_0000, Fl::Can(self.len(), 3 << 29, How::Logic)), OR => (0x3200_0000, Fl::Of(w, d)), _ => (0x5200_0000, Fl::Of(w, d)) };
                self.i(Self::sf(w) | i | m | n << 5 | d);
                self.fl = fl;
                return;
            }
        } else {
            let a = k.unsigned_abs();
            let (add, d) = ((op == ADD) != (k < 0), if op == CMP { 31 } else { d });
            // (that the smallest number has no counterpart does not matter: it is too long for this)
            if a < 4096 || a & 0xfff == 0 && a < 1 << 24 {
                let how = if op == ADD { How::Add } else { How::Sub };
                self.fl = if op == CMP { Fl::Set(how) } else if (op == ADD) == add { Fl::Can(self.len(), 1 << 29, how) } else { Fl::Of(w, d) };
                let (sh, a) = if a < 4096 { (0, a) } else { (1, a >> 12) };
                return self.i(Self::sf(w) | if add { 0x1100_0000 } else { 0x5100_0000 } | ((op == CMP) as u32) << 29 | sh << 22 | a << 10 | n << 5 | d);
            }
        }
        self.con(W, if w { k as i64 as u64 } else { k as u32 as u64 });
        self.op(op, w, d, n, W);
    }
    pub fn alu(&mut self, op: u8, w: bool, d: u8, s: impl Into<Rm>) {
        let s = s.into();
        if op == XOR && s == R(d) { self.con(r(d), 0); self.fl = Fl::Of(w, r(d)); return; }
        let m = self.get(w, s, U);
        self.op(op, w, r(d), r(d), m);
    }
    /// d = n op s. The flags are as after `alu`.
    pub fn alu3(&mut self, op: u8, w: bool, d: u8, n: u8, s: impl Into<Rm>) { let m = self.get(w, s.into(), U); self.op(op, w, r(d), r(n), m); }
    pub fn alu3_i(&mut self, op: u8, w: bool, d: u8, n: u8, k: i32) { self.opi(op, w, r(d), r(n), k); }
    pub fn alu_m(&mut self, op: u8, w: bool, m: impl Into<Rm>, s: u8) {
        let m = m.into();
        let a = self.get(w, m, U);
        self.op(op, w, U, a, r(s));
        if op != CMP { let M(m) = m else { unreachable!() }; self.ls(2 + w as u32, false, 0, U, m); }
    }
    pub fn alu_i(&mut self, op: u8, w: bool, d: impl Into<Rm>, k: i32) {
        let d = d.into();
        let a = self.get(w, d, U);
        self.opi(op, w, a, a, k);
        if let (M(m), true) = (d, op != CMP) { self.ls(2 + w as u32, false, 0, U, m); }
    }
    /// A byte in memory and a constant: are they equal?
    pub fn alu8_i(&mut self, op: u8, m: Mem, k: u8) { debug_assert!(op == CMP); self.ls(0, false, 1, U, m); self.opi(CMP, false, 31, U, k as i32); }
    /// The same with a register that has nothing above its lowest byte
    pub fn alu8(&mut self, op: u8, d: u8, s: impl Into<Rm>) { debug_assert!(op == CMP); let M(m) = s.into() else { unreachable!() }; self.ls(0, false, 1, U, m); self.op(CMP, false, 31, r(d), U); }
    pub fn test(&mut self, w: bool, a: u8, b: u8) { if a == b { self.opi(CMP, w, 31, r(a), 0); } else { self.i(Self::sf(w) | 0x6a00_001f | r(b) << 16 | r(a) << 5); self.fl = Fl::Set(How::Logic); } }
    pub fn test_m(&mut self, a: u8, m: Mem) { self.ls(2, false, 1, U, m); self.i(0x6a00_001f | U << 16 | r(a) << 5); self.fl = Fl::Set(How::Logic); }
    pub fn test8_i(&mut self, a: Rm, k: u8) { let R(a) = a else { unreachable!() }; self.i(0x7200_001f | mask(k as u64, false).unwrap() | r(a) << 5); self.fl = Fl::Set(How::Logic); }
    /// NEG and NOT. IMUL of 64 bits: only the upper half of the product with rax, in rdx
    pub fn g3(&mut self, op: u8, w: bool, a: impl Into<Rm>) {
        let R(k) = a.into() else { unreachable!() };
        let k = r(k);
        match op {
            NEG => { self.fl = Fl::Can(self.len(), 1 << 29, How::Sub); self.i(Self::sf(w) | 0x4b00_03e0 | k << 16 | k); }
            NOT => { self.i(Self::sf(w) | 0x2a20_03e0 | k << 16 | k); self.wrote(k); }
            IMUL if w => { self.i(0x9b40_7c00 | k << 16 | r(RAX) << 5 | r(RDX)); self.wrote(r(RDX)); }
            _ => unreachable!(),
        }
    }
    fn mul(&mut self, w: bool, d: u32, n: u32, m: u32) { self.i(Self::sf(w) | 0x1b00_7c00 | m << 16 | n << 5 | d); self.wrote(d); }
    pub fn imul(&mut self, w: bool, d: u8, s: impl Into<Rm>) { self.imul3(w, d, d, s); }
    pub fn imul3(&mut self, w: bool, d: u8, n: u8, s: impl Into<Rm>) { let m = self.get(w, s.into(), U); self.mul(w, r(d), r(n), m); }
    pub fn imul_i(&mut self, w: bool, d: u8, s: impl Into<Rm>, k: i32) {
        let n = self.get(w, s.into(), U);
        // once more and itself
        if k > 2 && (k - 1) & (k - 2) == 0 { self.i(Self::sf(w) | 0x0b00_0000 | n << 16 | (k - 1).trailing_zeros() << 10 | n << 5 | r(d)); return self.wrote(r(d)); }
        self.con(W, if w { k as i64 as u64 } else { k as u32 as u64 });
        self.mul(w, r(d), n, W);
    }
    /// Division as Java wants it, but for 0; rem: what is left. Neither d nor n nor m may be the same for that.
    pub fn sdiv(&mut self, w: bool, d: u8, n: u8, m: u8) { self.i(Self::sf(w) | 0x1ac0_0c00 | r(m) << 16 | r(n) << 5 | r(d)); self.wrote(r(d)); }
    /// d = a - n * m
    pub fn msub(&mut self, w: bool, d: u8, n: u8, m: u8, a: u8) { self.i(Self::sf(w) | 0x1b00_8000 | r(m) << 16 | r(a) << 10 | r(n) << 5 | r(d)); self.wrote(r(d)); }
    pub fn shift_i(&mut self, op: u8, w: bool, d: impl Into<Rm>, n: u8) { let R(d) = d.into() else { unreachable!() }; self.shift3_i(op, w, d, d, n); }
    pub fn shift3_i(&mut self, op: u8, w: bool, d: u8, s: u8, n: u8) {
        let (top, n) = (if w { 63 } else { 31 }, n as u32);
        let out = op == SHR && n == 1 && d == s;
        // (the carry is asked for behind this)
        if out { self.i(Self::sf(w) | 0x7200_001f | mask(1, w).unwrap() | r(s) << 5); }
        let (i, a, b) = match op { SHL => (0x5300_0000, (top + 1 - n) & top, top - n), SHR => (0x5300_0000, n, top), SAR => (0x1300_0000, n, top), _ => unreachable!() };
        self.i(Self::sf(w) | i | (w as u32) << 22 | a << 16 | b << 10 | r(s) << 5 | r(d));
        self.fl = if out { Fl::Out(w, r(d)) } else { Fl::Of(w, r(d)) };
    }
    /// by CL
    pub fn shift(&mut self, op: u8, w: bool, d: u8) { self.shiftx(op, w, d, d, RCX); }
    pub fn shiftx(&mut self, op: u8, w: bool, d: u8, s: impl Into<Rm>, n: u8) {
        let s = self.get(w, s.into(), U);
        self.i(Self::sf(w) | match op { SHL => 0x1ac0_2000, SHR => 0x1ac0_2400, _ => 0x1ac0_2800 } | r(n) << 16 | s << 5 | r(d));
        self.wrote(r(d));
    }
    pub fn setcc(&mut self, c: u8, d: u8) { let c = self.cc(c); self.i(0x1a9f_07e0 | (c ^ 1) << 12 | r(d)); self.wrote(r(d)); }
    pub fn cmov(&mut self, c: u8, w: bool, d: u8, s: impl Into<Rm>) { let c = self.cc(c); let s = self.get(w, s.into(), U); self.i(Self::sf(w) | 0x1a80_0000 | r(d) << 16 | c << 12 | s << 5 | r(d)); self.wrote(r(d)); }

    // ---- control ----
    /// Keep the way back: whoever does this ends with `ret`.
    pub fn lr(&mut self) { self.i(0xf81f_0fe0 | LR); }
    pub fn unlr(&mut self) { self.i(0xf841_07e0 | LR); }
    pub fn ret(&mut self) { self.unlr(); self.ret_(); }
    pub fn ret_(&mut self) { self.i(0xd65f_03c0); self.end = self.len(); }
    /// Where the call was
    pub fn whence(&mut self, d: u8) { self.copy(true, r(d), LR); }
    fn far(&self, a: u64) -> u32 { let d = a.wrapping_sub(self.here()) as i64; debug_assert!(d & 3 == 0 && d.unsigned_abs() < 1 << 27); (d >> 2) as u32 & 0x3ff_ffff }
    pub fn jmp(&mut self, a: u64) { self.i(0x1400_0000 | self.far(a)); self.end = self.len(); }
    /// (those who come back may say something by the zero flag)
    pub fn call(&mut self, a: u64) { self.i(0x9400_0000 | self.far(a)); self.fl = Fl::Set(How::Sub); }
    pub fn jcc(&mut self, c: u8, a: u64) {
        let c = self.cc(c);
        if (a.wrapping_sub(self.here()) as i64).unsigned_abs() < (1 << 20) - 4 { self.i(0x5400_0000 | (self.far(a) & 0x7_ffff) << 5 | c); }
        else { self.i(0x5400_0040 | c ^ 1); self.i(0x1400_0000 | self.far(a)); }
    }
    pub fn jmp_r(&mut self, a: impl Into<Rm>) { let t = self.get(true, a.into(), U); self.i(0xd61f_0000 | t << 5); self.end = self.len(); }
    pub fn call_r(&mut self, a: impl Into<Rm>) { let t = self.get(true, a.into(), U); self.i(0xd63f_0000 | t << 5); self.fl = Fl::Set(How::Sub); }
    /// Call a function of ours. It finds its arguments where this machine wants them, and its results come to rax and rdx.
    pub fn call_f(&mut self, f: u64) { self.con(U, f); self.i(0xd63f_0000 | U << 5); self.copy(true, r(RAX), 0); self.copy(true, r(RDX), 1); self.fl = Fl::No; }
    /// Everything that functions want to find again: to the stack, whose place goes to `sp`; and back, with the result in ecx, to whoever came
    pub fn enter(&mut self, sp: Mem, vm: u8) {
        for (a, b) in [(29, 30), (19, 20), (21, 22), (23, 24)] { self.i(0xa9bf_03e0 | b << 10 | a); }
        self.copy(true, r(vm), 0);
        self.i(0x9100_03e0 | U);
        self.ls(3, false, 0, U, sp);
    }
    pub fn leave(&mut self, sp: Mem) {
        self.copy(true, 0, r(RCX));
        self.ls(3, false, 1, U, sp);
        self.i(0x9100_001f | U << 5);
        for (a, b) in [(23, 24), (21, 22), (19, 20), (29, 30)] { self.i(0xa8c1_03e0 | b << 10 | a); }
        self.ret_();
    }
    fn hop(&mut self, i: u32, fl: Fl) -> usize { let p = self.len(); self.i(i); self.jumps.push((p, fl)); p }
    pub fn jcc_(&mut self, c: u8) -> usize { let c = self.cc(c); self.hop(0x5400_0000 | c, self.fl) }
    pub fn jmp_(&mut self) -> usize { let p = self.hop(0x1400_0000, Fl::No); self.end = self.len(); p }
    pub fn jcc8(&mut self, c: u8) -> usize { self.jcc_(c) }
    pub fn jmp8(&mut self) -> usize { self.jmp_() }
    pub fn lea_(&mut self, d: u8) -> usize { let p = self.len(); self.i(0x1000_0000 | r(d)); self.wrote(r(d)); p }
    pub fn to(&mut self, j: usize) {
        let n = self.len();
        self.link(j, n);
        // the flags are those of whoever comes here, if all bring the same
        let theirs = self.jumps.iter().rev().find(|x| x.0 == j).map_or(Fl::No, |x| x.1);
        if self.end == n { self.fl = theirs; self.end = usize::MAX; } else if self.fl != theirs { self.fl = Fl::No; }
    }
    pub fn to8(&mut self, j: usize) { self.to(j); }
    /// Somebody else comes here, too, and nobody asks for flags.
    pub fn forget(&mut self) { self.fl = Fl::No; }
    /// The instruction at p leads to `to`, or reads what is there.
    pub fn link(&mut self, p: usize, to: usize) {
        let i = u32::from_le_bytes(self.b[p..p + 4].try_into().unwrap());
        let d = to as i64 - p as i64;
        let i = if i >> 26 & 0x1f == 5 { i & 0xfc00_0000 | (d >> 2) as u32 & 0x3ff_ffff }
            else if i >> 24 & 0x9f == 0x10 { i & 0x1f | Self::adr(d) }
            else { debug_assert!(i >> 24 == 0x54 || i >> 24 & 0x3b == 0x18); debug_assert!(d & 3 == 0); i & 0xff00_001f | ((d >> 2) as u32) << 5 & 0xff_ffe0 };
        self.b[p..p + 4].copy_from_slice(&i.to_le_bytes());
    }

    // ---- numbers with a point ----
    pub fn sse(&mut self, pre: u8, map: u8, op: u8, w: bool, reg: u8, rm: impl Into<Rm>, _n: usize) {
        let rm = rm.into();
        debug_assert!(map == 1);
        let (dbl, d) = (pre == PF2 || pre == P66, v(reg));
        let ty = (dbl as u32) << 22;
        match (op, rm) {
            (0x10, R(s)) | (0x28, R(s)) => self.i(0x1e60_4000 | v(s) << 5 | d),
            (0x10, M(m)) => self.ls(2 + dbl as u32, true, 1, d, m),
            (0x10, P(a)) => self.fixed(dbl, true, d, a),
            (0x11, M(m)) => self.ls(2 + dbl as u32, true, 0, d, m),
            (0x57, R(s)) if s == reg => self.i(0x2f00_e400 | d),
            (0x6e, R(s)) => self.i(if w { 0x9e67_0000 } else { 0x1e27_0000 } | r(s) << 5 | d),
            (0x7e, R(s)) => { self.i(if w { 0x9e66_0000 } else { 0x1e26_0000 } | d << 5 | r(s)); self.wrote(r(s)); }
            (0x2e, _) => { let s = self.getx(dbl, rm); self.i(0x1e20_2000 | ty | s << 16 | d << 5); self.fl = Fl::Set(How::Point); }
            (0x58 | 0x59 | 0x5c | 0x5e, _) => self.fl3(op, dbl, reg, reg, rm),
            (0x51, _) => { let s = self.getx(dbl, rm); self.i(0x1e21_c000 | ty | s << 5 | d); }
            (0x5a, _) => { let s = self.getx(dbl, rm); self.i(if dbl { 0x1e62_4000 } else { 0x1e22_c000 } | s << 5 | d); }
            (0x2a, _) => { let s = self.get(w, rm, U); self.i(Self::sf(w) | 0x1e22_0000 | ty | s << 5 | d); }
            (0x2c, _) => { let s = self.getx(dbl, rm); self.i(Self::sf(w) | 0x1e38_0000 | ty | s << 5 | r(reg)); self.wrote(r(reg)); }
            _ => unreachable!("{op:x}"),
        }
    }
    /// d = n op s: add, sub, mul or div by their numbers there
    pub fn fl3(&mut self, op: u8, dbl: bool, d: u8, n: u8, s: impl Into<Rm>) { let s = self.getx(dbl, s.into()); self.i(match op { 0x58 => 0x1e20_2800, 0x59 => 0x1e20_0800, 0x5c => 0x1e20_3800, _ => 0x1e20_1800 } | (dbl as u32) << 22 | s << 16 | v(n) << 5 | v(d)); }
    pub fn fneg(&mut self, dbl: bool, d: u8, s: u8) { self.i(0x1e21_4000 | (dbl as u32) << 22 | v(s) << 5 | v(d)); }
    pub fn fabs(&mut self, dbl: bool, d: u8, s: u8) { self.i(0x1e20_c000 | (dbl as u32) << 22 | v(s) << 5 | v(d)); }
    /// A double without what is behind the point. 8: to the nearest one, 9: down, 10: up
    pub fn round(&mut self, d: u8, s: u8, how: u8) { self.i([0x1e64_4000, 0x1e65_4000, 0x1e64_c000][how as usize - 8] | v(s) << 5 | v(d)); }
}
/// The instruction that puts rbx back behind a call, as `alu_i` writes it (`ways` looks for it)
pub fn put_back(d: u32) -> Option<u32> { (d < 4096).then_some(0xd100_0000 | d << 10 | r(RBX) << 5 | r(RBX)) }
