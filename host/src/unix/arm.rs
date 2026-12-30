//! Memory for code on Linux with an ARM64 processor (native.rs and dj in the core): the same pages at two addresses, one to write and one to execute. The counterpart of
//! mac/code.rs, and of `catch` in mac/page.rs.
use tinydroid_core::a64::{jit, trap};
use tinydroid_core::gl::jit::{provide_with as shaders, ROOM};
use std::ffi::{c_int, c_void};
/// What native.rs locks at once: its layout is made for pages of up to 16 KiB
const HOLD: usize = 16384;
const LEN: usize = 64 << 20;
extern "C" { fn __clear_cache(a: *mut c_void, e: *mut c_void); }

/// (file, rw, rx) of `n` bytes that take no memory before they are written
fn twice(n: usize) -> Result<(c_int, usize, usize), &'static str> {
    unsafe {
        // executable on purpose: newer systems want to hear that
        let mut fd = libc::memfd_create(c"code".as_ptr(), 0x11);
        if fd < 0 { fd = libc::memfd_create(c"code".as_ptr(), 1); }
        if fd < 0 { return Err("no memory for code (memfd)"); }
        if libc::ftruncate(fd, n as i64) != 0 { libc::close(fd); return Err("no memory for code (size)"); }
        let map = |p| libc::mmap(std::ptr::null_mut(), n, p, libc::MAP_SHARED, fd, 0);
        let (rw, rx) = (map(libc::PROT_READ | libc::PROT_WRITE), map(libc::PROT_READ | libc::PROT_EXEC));
        if rw == libc::MAP_FAILED || rx == libc::MAP_FAILED { libc::close(fd); return Err("the system does not allow translated code"); }
        Ok((fd, rw as usize, rx as usize))
    }
}
fn fresh(a: usize, n: usize) { unsafe { __clear_cache(a as *mut _, (a + n) as *mut _); } }
fn lock(a: usize, shut: bool) { unsafe { libc::mprotect(a as *mut _, HOLD, if shut { libc::PROT_NONE } else { libc::PROT_READ }); } }
/// Whole pages between these go back to the system: a hole in the file, which keeps its size
fn hole(fd: c_int, a: usize, n: usize) { let (s, e) = (a.next_multiple_of(4096), (a + n) & !4095); if s < e { unsafe { libc::fallocate(fd, libc::FALLOC_FL_PUNCH_HOLE | libc::FALLOC_FL_KEEP_SIZE, s as i64, (e - s) as i64); } } }
static mut FD: c_int = -1;
static mut JFD: c_int = -1;
fn drop(a: usize, n: usize) { hole(unsafe { FD }, a, n); }
fn jdrop(a: usize, n: usize, all: bool) { if all { hole(unsafe { JFD }, a, n); } }

pub fn provide() -> Result<(), &'static str> {
    catch();
    if unsafe { libc::sysconf(libc::_SC_PAGESIZE) } != 4096 { return Err("pages of this system do not have 4 KiB"); }
    let (fd, rw, rx) = twice(LEN + ROOM)?;
    unsafe { FD = fd; }
    shaders(rw + LEN, rx + LEN, ROOM, fresh);
    let own = super::page::grab(jit::OWN);
    if own == 0 { return Err("no memory for code"); }
    // This thread is the one that runs native code. The guest's stack is not for our signals: they have a place of their own, larger than that of Rust.
    const ROOMY: usize = 1 << 20;
    let p = super::page::grab(ROOMY);
    if p == 0 { return Err("no memory for a stack"); }
    let s = libc::stack_t { ss_sp: p as *mut _, ss_flags: 0, ss_size: ROOMY };
    if unsafe { libc::sigaltstack(&s, std::ptr::null_mut()) } != 0 { return Err("no stack for signals"); }
    jit::provide(jit::Space { rw, rx, len: LEN, own, lock, fresh, drop });
    Ok(())
}
/// The same for code made from Java, in a place of its own. (No files with code: dj/kept.rs only knows x86-64.)
pub fn java() -> Result<tinydroid_core::dj::Space, &'static str> {
    catch();
    let (fd, rw, rx) = twice(LEN)?;
    unsafe { JFD = fd; }
    Ok(tinydroid_core::dj::Space { rw, rx, len: LEN, more: 0, drop: jdrop, fresh })
}

const HEARD: [c_int; 3] = [libc::SIGSEGV, libc::SIGBUS, libc::SIGILL];
static mut OLD: [std::mem::MaybeUninit<libc::sigaction>; 3] = [const { std::mem::MaybeUninit::uninit() }; 3];
/// Hear about memory that is not there and instructions that this processor does not know. Whoever listened before gets what is not ours.
pub fn catch() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let mut s: libc::sigaction = std::mem::zeroed();
        s.sa_sigaction = fell as *const () as usize;
        s.sa_flags = libc::SA_SIGINFO | libc::SA_NODEFER | libc::SA_ONSTACK;
        #[allow(static_mut_refs)]
        for (k, n) in HEARD.into_iter().enumerate() { libc::sigaction(n, &s, OLD[k].as_mut_ptr()); }
    });
}
extern "C" fn fell(n: c_int, i: *mut libc::siginfo_t, ctx: *mut c_void) {
    unsafe {
        let s = &mut (*(ctx as *mut libc::ucontext_t)).uc_mcontext;
        let a = (*i).si_addr() as u64;
        if jit::fell((&mut s.regs[..29]).try_into().unwrap(), &mut s.pc, a) { return; }
        let mut r = trap::Regs { x0: s.regs[0], sp: s.sp, pc: s.pc };
        if n != libc::SIGILL && trap::fault(&mut r, a) { s.regs[0] = r.x0; s.sp = r.sp; s.pc = r.pc; return; }
        // nobody waits for it: it happens again, and then it is for the one before
        #[allow(static_mut_refs)]
        libc::sigaction(n, OLD[HEARD.iter().position(|h| *h == n).unwrap_or(0)].as_ptr(), std::ptr::null_mut());
    }
}
