//! The C library as fs.rs knows it from Linux, on macOS: everything of the real one, but for what is different here. Most of that is memory. The pages of the guest have 4 KiB, those of this
//! computer 16, and the libraries of apps are made for the former: one of our pages may hold the end of one mapping and the beginning of the next. So a table says what the guest has mapped, a
//! page of ours may be used in every way in which one of its four parts may be used, and a file is only mapped where it lies right; elsewhere its contents are copied.
//! Flags and numbers are those of Linux. An error is one of macOS, as from any other function (`errno`).
pub use ::libc::*;
use std::collections::BTreeMap;
use std::sync::Mutex;

/// The pages of the guest, and ours
const PAGE: usize = 4096;
pub const HOLD: usize = 16384;
pub const MAP_PRIVATE: c_int = 2;
pub const MAP_SHARED: c_int = 1;
pub const MAP_FIXED: c_int = 0x10;
pub const MAP_ANONYMOUS: c_int = 0x20;
pub const MAP_NORESERVE: c_int = 0x4000;
/// MAP_FIXED_NOREPLACE
const ALONE: c_int = 0x10_0000;

/// The number that Linux has for an error of macOS
pub fn errno(e: i32) -> i32 {
    match e {
        11 => 35, 35 => 11, 36 => 115, 37 => 114, 38..=61 => e + 50, 62 => 40, 63 => 36, 64 => 112, 65 => 113, 66 => 39, 69 => 122, 70 => 116, 77 => 37, 78 => 38,
        84 => 75, 89 => 125, 90 => 43, 91 => 42, 92 => 84, 94 => 74, 96 => 61, 100 => 71, 102 => 95, e if e > 66 => 5, e => e,
    }
}
/// Flags for `open`: those of Linux become ours.
pub fn flags(f: i32) -> i32 { f & 3 | O_CLOEXEC | [(0x40, O_CREAT), (0x80, O_EXCL), (0x200, O_TRUNC), (0x400, O_APPEND)].iter().filter(|x| f & x.0 != 0).fold(0, |a, x| a | x.1) }

/// A mapping of the guest. `zero`: nobody could write to it so far, there are only zeros; `file`: it began as contents of a file; `shared`: the system maps that file, and others see what is written
#[derive(Clone, Copy)]
struct M { end: usize, prot: c_int, zero: bool, file: bool, shared: bool }
/// Those, and which of our pages belong to them
struct Maps { m: BTreeMap<usize, M>, own: BTreeMap<usize, usize> }
static MAPS: Mutex<Maps> = Mutex::new(Maps { m: BTreeMap::new(), own: BTreeMap::new() });
fn up(n: usize) -> usize { (n + PAGE - 1) & !(PAGE - 1) }
fn lo(a: usize) -> usize { a & !(HOLD - 1) }
fn hi(a: usize) -> usize { (a + HOLD - 1) & !(HOLD - 1) }
fn fail(e: c_int) -> *mut c_void { unsafe { *__error() = e; } MAP_FAILED }
/// Memory of nobody, zeros: anywhere, or in place of what is there
unsafe fn fresh(a: usize, n: usize, prot: c_int, fixed: bool) -> usize { let p = ::libc::mmap(a as *mut _, n, prot, ::libc::MAP_PRIVATE | ::libc::MAP_ANON | ::libc::MAP_NORESERVE | if fixed { ::libc::MAP_FIXED } else { 0 }, -1, 0); if p == MAP_FAILED { 0 } else { p as usize } }
impl Maps {
    /// What the guest has in [a, e)
    fn within(&self, a: usize, e: usize) -> Vec<(usize, M)> { self.m.range(..=a).next_back().into_iter().chain(self.m.range(a + 1..e.max(a + 1))).filter(|x| x.1.end > a && *x.0 < e).map(|(k, m)| (*k, *m)).collect() }
    /// Take that out of the table.
    fn cut(&mut self, a: usize, e: usize) -> Vec<(usize, M)> {
        self.within(a, e).into_iter().map(|(k, m)| {
            self.m.remove(&k);
            if k < a { self.m.insert(k, M { end: a, ..m }); }
            if m.end > e { self.m.insert(e, m); }
            (k.max(a), M { end: m.end.min(e), ..m })
        }).collect()
    }
    fn add(&mut self, a: usize, e: usize) {
        let (mut a, mut e) = (a, e);
        while let Some((k, x)) = self.own.range(..=e).next_back().map(|x| (*x.0, *x.1)).filter(|x| x.1 >= a) { self.own.remove(&k); a = a.min(k); e = e.max(x); }
        self.own.insert(a, e);
    }
    /// Our pages from a to e are to be there. What is there belongs to the guest, or nobody.
    fn claim(&mut self, a: usize, e: usize) -> bool {
        let mut at = a;
        while at < e {
            if let Some(x) = self.own.range(..=at).next_back().map(|x| *x.1).filter(|x| *x > at) { at = x; continue; }
            let to = self.own.range(at..e).next().map_or(e, |x| *x.0);
            let p = unsafe { fresh(at, to - at, 0, false) };
            if p != at { if p != 0 { unsafe { ::libc::munmap(p as *mut _, to - at); } } return false; }
            self.add(at, to);
            at = to;
        }
        true
    }
    /// [a, e) may be used like that from now on.
    fn allow(&self, a: usize, e: usize, prot: c_int) {
        let set = |a: usize, n: usize, p: c_int| unsafe { ::libc::mprotect(a as *mut _, n, if p & 2 != 0 { 3 } else { p }); };
        let part = |h: usize| set(h, HOLD, self.within(h, h + HOLD).iter().fold(0, |p, x| p | x.1.prot));
        let (s, t) = (hi(a), lo(e));
        if s > lo(a) { part(lo(a)); }
        if t < hi(e) && (t >= s) { part(t); }
        if t > s { set(s, t - s, prot); }
    }
    /// [a, e) becomes zeros that can be written; nothing of it is in the table. `allow` has to follow.
    fn clear(&mut self, a: usize, e: usize) -> bool {
        let mut at = a;
        while at < e {
            let h = lo(at);
            if h == at && e - at >= HOLD { let n = lo(e) - at; if unsafe { fresh(at, n, 3, true) } == 0 { return false; } at += n; continue; }
            let to = e.min(h + HOLD);
            let rest = self.within(h, h + HOLD);
            if rest.iter().all(|x| x.1.zero) { if unsafe { fresh(h, HOLD, 3, true) } == 0 { return false; } }
            else { if rest.iter().any(|x| x.1.shared) { self.part(h); } unsafe { if ::libc::mprotect(h as *mut _, HOLD, 3) != 0 { return false; } std::ptr::write_bytes(at as *mut u8, 0, to - at); } }
            at = to;
        }
        true
    }
    /// A page that a file shares with us is ours alone from now on, or the file would get what the neighbour writes.
    fn part(&mut self, h: usize) {
        let mut b = vec![0u8; HOLD];
        unsafe { ::libc::mprotect(h as *mut _, HOLD, 1); std::ptr::copy_nonoverlapping(h as *const u8, b.as_mut_ptr(), HOLD); fresh(h, HOLD, 3, true); std::ptr::copy_nonoverlapping(b.as_ptr(), h as *mut u8, HOLD); }
        for (k, m) in self.cut(h, h + HOLD) { self.m.insert(k, M { shared: false, ..m }); }
    }
    /// Contents of a file, which nobody else sees change
    fn load(&mut self, a: usize, n: usize, fd: c_int, off: usize) -> bool {
        let mut s: stat = unsafe { std::mem::zeroed() };
        if unsafe { fstat(fd, &mut s) } != 0 { return false; }
        let (e, have) = (a + up(n), (s.st_size as usize).saturating_sub(off));
        // the system does the middle, if it lies right there
        let (f, t) = if (a ^ off) & (HOLD - 1) == 0 { (hi(a), lo(e.min(a + have))) } else { (e, e) };
        let (f, t) = if f < t && unsafe { ::libc::mmap(f as *mut _, t - f, 3, ::libc::MAP_PRIVATE | ::libc::MAP_FIXED, fd, (off + (f - a)) as i64) } != MAP_FAILED { (f, t) } else { (e, e) };
        for (x, y) in [(a, f), (t, e)] {
            if x >= y { continue; }
            if !self.clear(x, y) { return false; }
            let (mut at, to) = (x, y.min(a + have));
            while at < to { let r = unsafe { pread(fd, at as *mut _, to - at, (off + (at - a)) as i64) }; if r <= 0 { break; } at += r as usize; }
        }
        true
    }
    /// Nothing of the guest is in [a, e) any more: pages of ours that hold nothing else go back. In the arena of fs.rs they stay.
    fn release(&mut self, a: usize, e: usize) {
        if super::fs::inside(a) { return; }
        let (s, t) = (if self.within(lo(a), hi(a)).is_empty() { lo(a) } else { hi(a) }, if self.within(lo(e), hi(e)).is_empty() { hi(e) } else { lo(e) });
        if s >= t { return; }
        for (k, x) in self.own.range(..t).filter(|x| *x.1 > s).map(|x| (*x.0, *x.1)).collect::<Vec<_>>() {
            self.own.remove(&k);
            if k < s { self.own.insert(k, s); }
            if x > t { self.own.insert(t, x); }
            unsafe { ::libc::munmap(k.max(s) as *mut _, x.min(t) - k.max(s)); }
        }
    }
}
pub unsafe fn mmap(a: *mut c_void, n: usize, prot: c_int, flags: c_int, fd: c_int, off: i64) -> *mut c_void {
    let (a, off, anon) = (a as usize, off as usize, flags & MAP_ANONYMOUS != 0);
    if n == 0 || off & (PAGE - 1) != 0 && !anon { return fail(EINVAL); }
    let shared = flags & 1 != 0 && !anon;
    let mut t = MAPS.lock().unwrap();
    if flags & (MAP_FIXED | ALONE) == 0 {
        // a file begins somewhere in one of our pages
        let d = if anon { 0 } else { off & (HOLD - 1) };
        let p = if anon { fresh(0, hi(n), prot, false) } else { let p = ::libc::mmap(std::ptr::null_mut(), n + d, prot, if shared { ::libc::MAP_SHARED } else { ::libc::MAP_PRIVATE }, fd, (off - d) as i64); if p == MAP_FAILED { 0 } else { p as usize } };
        if p == 0 { return MAP_FAILED; }
        t.add(p, p + hi(n + d));
        t.m.insert(p + d, M { end: p + d + up(n), prot, zero: anon && prot == 0, file: !anon, shared });
        return (p + d) as *mut _;
    }
    let e = a + up(n);
    if a & (PAGE - 1) != 0 { return fail(EINVAL); }
    if flags & ALONE != 0 && !t.within(a, e).is_empty() { return fail(EEXIST); }
    // what others see has to have our pages for itself
    if shared && ((a ^ off) & (HOLD - 1) != 0 || !t.within(lo(a), a).is_empty() && lo(a) < a || e < hi(e) && !t.within(e, hi(e)).is_empty()) { return fail(EINVAL); }
    if !t.claim(lo(a), hi(e)) { return fail(EEXIST); }
    t.cut(a, e);
    let ok = if shared { ::libc::mmap(lo(a) as *mut _, hi(e) - lo(a), prot, ::libc::MAP_SHARED | ::libc::MAP_FIXED, fd, (off - (a - lo(a))) as i64) != MAP_FAILED } else if anon { t.clear(a, e) } else { t.load(a, n, fd, off) };
    let why = *__error();
    t.m.insert(a, M { end: e, prot: if ok { prot } else { 0 }, zero: ok && anon && prot == 0, file: !anon, shared });
    if !shared { t.allow(a, e, if ok { prot } else { 0 }); }
    if ok { a as *mut _ } else { fail(why) }
}
pub unsafe fn munmap(a: *mut c_void, n: usize) -> c_int {
    let (a, e) = (a as usize, a as usize + up(n));
    let mut t = MAPS.lock().unwrap();
    t.cut(a, e);
    t.release(a, e);
    0
}
pub unsafe fn mprotect(a: *mut c_void, n: usize, prot: c_int) -> c_int {
    let (a, e) = (a as usize, a as usize + up(n));
    let mut t = MAPS.lock().unwrap();
    for (k, m) in t.cut(a, e) { t.m.insert(k, M { prot, zero: m.zero && prot == 0, ..m }); }
    t.allow(a, e, prot);
    0
}
/// (4: the contents are not needed. macOS would only think about that, but Linux promises zeros. What comes from a file stays: whoever only reads it sees the same. 1 is MADV_RANDOM: without it macOS reads more at once, see `map` in mod.rs)
pub unsafe fn madvise(a: *mut c_void, n: usize, k: c_int) -> c_int {
    let (a, e) = (a as usize, a as usize + up(n));
    let mut t = MAPS.lock().unwrap();
    if k != 4 { if matches!(k, 0 | 2 | 3) && hi(a) < lo(e) { ::libc::madvise(hi(a) as *mut _, lo(e) - hi(a), k); } return 0; }
    for (k, m) in t.within(a, e) {
        if m.zero { continue; }
        let (x, y) = (k.max(a), m.end.min(e));
        if m.file { if hi(x) < lo(y) && m.prot & 2 == 0 { ::libc::madvise(hi(x) as *mut _, lo(y) - hi(x), 4); } continue; }
        let was = t.cut(x, y);
        let ok = t.clear(x, y);
        t.m.extend(was);
        t.allow(x, y, m.prot);
        if !ok { *__error() = ENOMEM; return -1; }
    }
    0
}
/// f: 1 it may move, 2 it has to move to `to`
pub unsafe fn mremap(a: *mut c_void, o: usize, n: usize, f: c_int, to: usize) -> *mut c_void {
    let (a, o, n) = (a as usize, up(o), up(n));
    if f & 2 == 0 {
        if n <= o { if n < o { munmap((a + n) as *mut _, o - n); } return a as *mut _; }
        if f & 1 == 0 { return fail(ENOMEM); }
    }
    let p = if f & 2 != 0 { mmap(to as *mut _, n, 3, MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0) } else { mmap(std::ptr::null_mut(), n, 3, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0) };
    if p == MAP_FAILED { return p; }
    let (p, k, e) = (p as usize, o.min(n), a + o.min(n));
    let mut t = MAPS.lock().unwrap();
    // whole pages move as they are, with what is shared and what nobody has touched; the rest is copied
    let (s, u) = if (a ^ p) & (HOLD - 1) == 0 && hi(a) < lo(e) && shift(hi(a), p + (hi(a) - a), lo(e) - hi(a)) { (hi(a), lo(e)) } else { (e, e) };
    for (x, y) in [(a, s), (u, e)] {
        if x >= y { continue; }
        for (k, m) in t.within(lo(x), hi(y)) { if m.prot & 1 == 0 { t.allow(k, m.end, 1); ::libc::mprotect(lo(k) as *mut _, hi(m.end) - lo(k), 1); } }
        std::ptr::copy_nonoverlapping(x as *const u8, (p + (x - a)) as *mut u8, y - x);
        // (what is beside it in our pages)
        for (k, m) in t.within(lo(x), hi(y)) { t.allow(k, m.end, m.prot); }
    }
    let old = t.cut(a, a + o);
    t.release(a, a + o);
    t.cut(p, p + n);
    let last = old.last().map_or(M { end: 0, prot: 3, zero: false, file: false, shared: false }, |x| x.1);
    let mut l: Vec<(usize, M)> = old.into_iter().filter(|x| x.0 < e).map(|(k, m)| (k - a + p, M { end: m.end.min(e) - a + p, ..m })).collect();
    if n > k { l.push((p + k, M { end: p + n, zero: false, file: false, shared: false, ..last })); }
    t.m.extend(l.iter().copied());
    for (k, m) in l { t.allow(k, m.end, m.prot); }
    p as *mut _
}
extern "C" {
    static mach_task_self_: u32;
    fn mach_vm_remap(to: u32, at: *mut u64, n: u64, mask: u64, flags: c_int, from: u32, a: u64, copy: c_int, now: *mut c_int, most: *mut c_int, heir: u32) -> c_int;
    fn mach_vm_region(task: u32, a: *mut u64, n: *mut u64, kind: c_int, info: *mut c_int, len: *mut u32, name: *mut u32) -> c_int;
    fn malloc_zone_pressure_relief(z: *mut c_void, n: usize) -> usize;
}
/// The same pages at another address, in place of what is there (VM_FLAGS_OVERWRITE)
unsafe fn shift(a: usize, to: usize, n: usize) -> bool { let (mut at, mut c, mut m) = (to as u64, 0, 0); mach_vm_remap(mach_task_self_, &mut at, n as u64, 0, 0x4000, mach_task_self_, a as u64, 0, &mut c, &mut m, 1) == 0 && at == to as u64 }
/// Which pages of the guest are in memory: bit 0. An error if something of it is not mapped (macOS would not say so)
pub unsafe fn mincore(a: *mut c_void, n: usize, v: *mut u8) -> c_int {
    let (a, e) = (a as usize, a as usize + up(n));
    let mut at = lo(a) as u64;
    while at < e as u64 {
        let (mut s, mut l, mut info, mut c, mut o) = (at, 0, [0; 9], 9, 0);
        if mach_vm_region(mach_task_self_, &mut s, &mut l, 9, info.as_mut_ptr(), &mut c, &mut o) != 0 || s > at { *__error() = ENOMEM; return -1; }
        at = s + l;
    }
    let mut b = vec![0u8; (hi(e) - lo(a)) / HOLD];
    if ::libc::mincore(lo(a) as *const _, hi(e) - lo(a), b.as_mut_ptr() as *mut _) != 0 { return -1; }
    for i in 0..(e - a) / PAGE { *v.add(i) = b[(a + i * PAGE - lo(a)) / HOLD] & 1; }
    0
}
pub unsafe fn dup3(a: c_int, b: c_int, _: c_int) -> c_int { let r = dup2(a, b); if r >= 0 { fcntl(r, F_SETFD, FD_CLOEXEC); } r }
pub unsafe fn fdatasync(f: c_int) -> c_int { fsync(f) }
/// The disk is not told to begin: here it does so by itself.
pub unsafe fn sync_file_range(_: c_int, _: i64, _: i64, _: u32) -> c_int { 0 }
pub unsafe fn malloc_trim(_: usize) -> c_int { malloc_zone_pressure_relief(std::ptr::null_mut(), 0); 1 }
