//! Memory for code on macOS (native.rs in the core): the same pages at two addresses, one to write and one to execute.
use super::linux::HOLD;
use tinydroid_core::a64::jit;
use tinydroid_core::gl::jit::{provide_with as shaders, ROOM};
extern "C" {
    static mach_task_self_: u32;
    fn mach_vm_remap(to: u32, at: *mut u64, n: u64, mask: u64, flags: i32, from: u32, a: u64, copy: i32, now: *mut i32, most: *mut i32, heir: u32) -> i32;
    fn sys_icache_invalidate(a: *mut libc::c_void, n: usize);
}
/// (rw, rx) of `n` bytes that take no memory before they are written
pub fn twice(n: usize) -> Option<(usize, usize)> {
    let rw = super::page::grab(n);
    if rw == 0 { return None; }
    let (mut rx, mut c, mut m) = (0u64, 0, 0);
    unsafe {
        // anywhere (1); children do not get it (2)
        if mach_vm_remap(mach_task_self_, &mut rx, n as u64, 0, 1, mach_task_self_, rw as u64, 0, &mut c, &mut m, 2) != 0 { libc::munmap(rw as *mut _, n); return None; }
        if libc::mprotect(rx as *mut _, n, libc::PROT_READ | libc::PROT_EXEC) != 0 { libc::munmap(rw as *mut _, n); libc::munmap(rx as *mut _, n); return None; }
    }
    Some((rw, rx as usize))
}
pub fn fresh(a: usize, n: usize) { unsafe { sys_icache_invalidate(a as *mut _, n); } }
fn lock(a: usize, shut: bool) { unsafe { libc::mprotect(a as *mut _, HOLD, if shut { 0 } else { 1 }); } }
static mut RW: usize = 0;
fn drop(a: usize, n: usize) { let (s, e) = (a.next_multiple_of(HOLD), (a + n) & !(HOLD - 1)); if s < e { unsafe { libc::madvise((RW + s) as *mut _, e - s, libc::MADV_FREE); } } }
pub fn provide() -> Result<(), &'static str> {
    super::page::catch();
    let len = 64 << 20;
    let (rw, rx) = twice(len + ROOM).ok_or("the system does not allow translated code")?;
    shaders(rw + len, rx + len, ROOM, fresh);
    let own = super::page::grab(jit::OWN);
    if own == 0 { return Err("no memory for code"); }
    unsafe { RW = rw; }
    jit::provide(jit::Space { rw, rx, len, own, lock, fresh, drop });
    Ok(())
}

// ---- the same for code made from Java (dj in the core), in a place of its own ----
static mut JRW: usize = 0;
/// Pages whose contents nobody needs any more. The others stay: they are counted once, whichever address they are used by
fn jdrop(a: usize, n: usize, all: bool) { let (s, e) = (a.next_multiple_of(HOLD), (a + n) & !(HOLD - 1)); if all && s < e { unsafe { libc::madvise((JRW + s) as *mut _, e - s, libc::MADV_FREE); } } }
pub fn java() -> Result<tinydroid_core::dj::Space, &'static str> {
    super::page::catch();
    let len = 64 << 20;
    let (rw, rx) = twice(len).ok_or("the system does not allow translated code")?;
    unsafe { JRW = rw; }
    // (no files with code: the system executes no pages of a file that nobody has signed)
    Ok(tinydroid_core::dj::Space { rw, rx, len, more: 0, drop: jdrop, fresh })
}
