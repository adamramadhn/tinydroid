//! Pages of memory on macOS. cold.rs packs what nobody has used for long by locking single pages of 4 KiB and making the system calls of this program look for them first. Neither goes here:
//! pages have 16 KiB, and nobody may put himself before the system's library. So `prepare` says no, and nothing is packed; macOS does it by itself (it compresses what nobody uses).
//! What cold.rs would call afterwards is here all the same, as far as it makes sense.
use super::linux::{self, HOLD};
use tinydroid_core::pack::PAGE;

pub fn me() -> i32 { std::thread_local! { static ME: u8 = const { 0 }; } ME.with(|m| (m as *const u8 as usize >> 4) as i32 | 1) }
pub fn die(s: &str) -> ! { unsafe { libc::write(2, s.as_ptr() as *const _, s.len()); libc::abort() } }
/// Address space that costs nothing until it is written.
pub fn grab(n: usize) -> usize { let p = unsafe { libc::mmap(std::ptr::null_mut(), n, 3, libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_NORESERVE, -1, 0) }; if p == libc::MAP_FAILED { 0 } else { p as usize } }
pub fn reserve(n: usize) -> usize { grab(n) }
#[inline(always)]
pub fn commit(_a: usize, _n: usize) -> bool { true }
/// 0 nobody may use it, 1 read, 3 read and write. Only for whole pages of the system
pub fn protect(a: usize, n: usize, p: i32) -> bool { unsafe { libc::mprotect(a as *mut _, n, p) == 0 } }
pub fn there(a: usize, n: usize, out: *mut u8) -> bool { unsafe { linux::mincore(a as *mut _, n * PAGE, out) == 0 } }
/// (nobody says which pages of a private mapping still are those of the file)
pub fn written(_a: usize, _n: usize, _out: *mut u8) -> bool { false }
pub fn whole(_a: usize, _n: usize, _out: *mut u8) -> bool { false }
pub fn guest() -> (usize, usize) { super::fs::arena() }
pub fn cage() -> (usize, usize) { super::fs::cage() }
/// The contents are not needed any more. They may stay for as long as the system has room.
pub fn drop(a: usize, n: usize) { let (s, e) = (a.next_multiple_of(HOLD), (a + n) & !(HOLD - 1)); if s < e { unsafe { libc::madvise(s as *mut _, e - s, libc::MADV_FREE); } } }
pub fn blank(a: usize, n: usize) { drop(a, n); }
/// Open pages become zeros.
pub fn zero(a: usize, n: usize) -> bool { unsafe { std::ptr::write_bytes(a as *mut u8, 0, n); } true }
#[inline(always)]
pub fn ask(_a: usize, _n: usize) -> bool { true }
pub fn renew_all(a: usize, n: usize) -> bool { protect(a, n, 3) }
pub fn peek(_a: usize, _b: *mut u8) -> bool { false }
pub fn copy(a: usize, b: *mut u8) -> bool { peek(a, b) }
#[inline(always)]
pub fn show(_a: usize) {}
#[inline(always)]
pub fn hide(_a: usize) {}
/// This program ends when we do. (Here it finds out by itself)
pub fn ours(_: &std::process::Child) {}
/// `f(x)` on a thread of its own that is not known to anybody else
pub fn lone<T: Send + 'static>(f: fn(T), x: T) -> bool { std::thread::Builder::new().stack_size(128 << 10).spawn(move || f(x)).is_ok() }
/// `n` bytes, zeros, that are not in the program's heap; null: there are none
pub fn own(n: usize) -> *mut u8 { grab(n) as *mut u8 }
pub fn give(p: *mut u8, n: usize) { unsafe { libc::munmap(p as *mut _, n); } }
pub fn thread(f: fn()) -> bool { std::thread::Builder::new().stack_size(256 << 10).spawn(f).is_ok() }
pub fn bring(_a: usize, _b: *const u8, _p: i32, _alone: bool) -> bool { false }
pub fn fill(_a: usize, _b: *const u8, _n: usize, _alone: bool) -> bool { false }
pub fn renew(_a: usize, _p: i32) -> bool { false }
pub const LAZY: bool = false;
#[inline(always)]
pub fn missing(_a: usize, _n: usize) -> bool { false }
pub fn heap_end() -> usize { 0 }
/// Nothing is packed here.
pub fn prepare() -> Option<usize> { None }
/// Address space for the blocks of native code (a64/blocks.rs in the core). There is none for memory without contents (ghost.rs): that locks single pages.
pub fn space() {
    const LEN: usize = 1 << 30;
    const SPAN: usize = 64 << 10;
    let p = unsafe { libc::mmap(std::ptr::null_mut(), LEN + SPAN, 0, libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_NORESERVE, -1, 0) };
    if p == libc::MAP_FAILED { return; }
    // whole spans are opened, which are pages of the system as well
    tinydroid_core::a64::blocks::provide(tinydroid_core::a64::blocks::Space { lo: (p as usize).next_multiple_of(SPAN), len: LEN, open: |a, n| protect(a, n, 3), empty, table: reserve, grow: commit });
}
/// Pages of the guest that stay open become zeros, and those of ours that are among them go back.
fn empty(a: usize, n: usize) {
    let (s, e) = (a.next_multiple_of(HOLD), (a + n) & !(HOLD - 1));
    unsafe {
        if s >= e || libc::mmap(s as *mut _, e - s, 3, libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_NORESERVE | libc::MAP_FIXED, -1, 0) == libc::MAP_FAILED { std::ptr::write_bytes(a as *mut u8, 0, n); return; }
        std::ptr::write_bytes(a as *mut u8, 0, s - a);
        std::ptr::write_bytes(e as *mut u8, 0, a + n - e);
    }
}
pub fn ghosts() -> (usize, usize) { (0, 0) }
pub fn block_pages() -> (usize, usize) { (0, 0) }
static mut OLD: [std::mem::MaybeUninit<libc::sigaction>; 3] = [const { std::mem::MaybeUninit::uninit() }; 3];
/// Hear about memory that is not there. (macOS says SIGBUS for a page that is locked and SIGSEGV where nothing is.) Whoever listened before gets what is not ours: that is Rust,
/// which looks for the end of a stack. So this runs on the stack that it has set aside.
pub fn catch() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let mut s: libc::sigaction = std::mem::zeroed();
        s.sa_sigaction = fell as *const () as usize;
        s.sa_flags = libc::SA_SIGINFO | libc::SA_NODEFER | libc::SA_ONSTACK;
        #[allow(static_mut_refs)]
        for (k, n) in [libc::SIGSEGV, libc::SIGBUS, libc::SIGILL].into_iter().enumerate() { libc::sigaction(n, &s, OLD[k].as_mut_ptr()); }
    });
}
extern "C" fn fell(n: i32, i: *mut libc::siginfo_t, ctx: *mut libc::c_void) {
    use tinydroid_core::a64::trap;
    unsafe {
        let s = &mut (*(*(ctx as *mut libc::ucontext_t)).uc_mcontext).__ss;
        if tinydroid_core::a64::jit::fell(&mut s.__x, &mut s.__pc, (*i).si_addr as u64) { return; }
        let mut r = trap::Regs { x0: s.__x[0], sp: s.__sp, pc: s.__pc };
        if n != libc::SIGILL && trap::fault(&mut r, (*i).si_addr as u64) { s.__x[0] = r.x0; s.__sp = r.sp; s.__pc = r.pc; return; }
        // nobody waits for it: it happens again, and then it is for the one before
        #[allow(static_mut_refs)]
        libc::sigaction(n, OLD[match n { libc::SIGSEGV => 0, libc::SIGBUS => 1, _ => 2 }].as_ptr(), std::ptr::null_mut());
    }
}
