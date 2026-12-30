//! The claim of the device (crate::one) on macOS: a lock (flock) on /dev/zero. There is one file system for devices, so whoever opens this node opens the same one, whichever user he is; only
//! root could make another. Nothing is ever written there, and nobody else has a use for a lock on it. The lock belongs to the open file: a process that replaces itself with the next app
//! (`again`) keeps it, and the kernel lets go of it when the last process that has the file open ends, however it ends. Programs that the device starts do not get it.
//! But somebody could take it first and pass the open file on to several of us. So there is a second lock, on /dev/random, of the kind that belongs to the process (fcntl): that one
//! stays when a process replaces itself as well, and nobody can pass it on. The device is who has both. (Two nodes, because here both kinds exclude each other, even in one process.)
use super::sock;
use crate::one::Claim;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::sync::atomic::*;

/// The same for ever: a version that looks elsewhere would run beside this one
const NODE: &str = "/dev/zero";
/// It stays open for as long as this process is the device.
static HELD: AtomicI32 = AtomicI32::new(-1);
/// The file with the second lock. It must not be closed, nor any other one of that node: that would give the lock back
static OWN: AtomicI32 = AtomicI32::new(-1);
/// Take the second lock, or see that it is still ours
fn own() -> bool {
    let Ok(m) = std::fs::metadata("/dev/random") else { return false };
    let here = Some((m.dev(), m.ino()));
    let old = OWN.load(Ordering::Relaxed);
    // (the one from before this process replaced itself)
    let had = if which(old) == here { Some(old) } else { (3..unsafe { libc::getdtablesize() }.min(32768)).find(|s| which(*s) == here) };
    let s = had.unwrap_or_else(|| unsafe { libc::open(c"/dev/random".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) });
    if s < 0 { return false; }
    let mut l: libc::flock = unsafe { std::mem::zeroed() };
    l.l_type = libc::F_WRLCK as _;
    if unsafe { libc::fcntl(s, libc::F_SETLK, &l) } != 0 { if had.is_none() { sock::close(s); } return false; }
    sock::alone(s);
    OWN.store(s, Ordering::Relaxed);
    true
}
fn last() -> i32 { std::io::Error::last_os_error().raw_os_error().unwrap_or(5) }
/// Which node is that? None: no device
fn node() -> Option<(u64, u64)> { let m = std::fs::metadata(NODE).ok()?; m.file_type().is_char_device().then(|| (m.dev(), m.ino())) }
fn which(s: i32) -> Option<(u64, u64)> { let mut m: libc::stat = unsafe { std::mem::zeroed() }; (unsafe { libc::fstat(s, &mut m) } == 0).then_some((m.st_dev as u64, m.st_ino)) }
fn open() -> i32 { unsafe { libc::open(c"/dev/zero".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) } }
/// Whoever has it already gets it again. 0, or why not; EAGAIN: somebody else has it
fn lock(s: i32) -> i32 { if unsafe { libc::flock(s, libc::LOCK_EX | libc::LOCK_NB) } == 0 { 0 } else { last() } }
/// Is this the file system of the kernel, and not something that lies above it?
fn common() -> bool { let mut v: libc::statfs = unsafe { std::mem::zeroed() }; (unsafe { libc::statfs(c"/dev/zero".as_ptr(), &mut v) }) == 0 && unsafe { std::ffi::CStr::from_ptr(v.f_fstypename.as_ptr()) } == c"devfs" }
pub fn claim() -> Claim {
    let bad = |e: String| Claim::Unknown(format!("{NODE}: {e}"));
    let Some(here) = node().filter(|_| common()) else { return bad("this is not the device of the system".into()) };
    let s = open();
    if s < 0 { return bad(std::io::Error::last_os_error().to_string()); }
    match lock(s) {
        0 if !own() => { sock::close(s); return Claim::Taken }
        0 => { let old = HELD.swap(s, Ordering::Relaxed); if old >= 0 && old != s && which(old) == Some(here) { sock::close(old); } return Claim::New }
        libc::EAGAIN => sock::close(s),
        e => { sock::close(s); return bad(std::io::Error::from_raw_os_error(e).to_string()); }
    }
    // somebody has it: this process, if it has replaced itself and the open file is still there
    for s in 3..unsafe { libc::getdtablesize() }.min(32768) { if which(s) == Some(here) && lock(s) == 0 && own() { sock::alone(s); HELD.store(s, Ordering::Relaxed); return Claim::Heir; } }
    Claim::Taken
}
/// This process is about to replace itself, and keeps it.
pub fn keep() { for s in [&HELD, &OWN] { let s = s.load(Ordering::Relaxed); if s >= 0 { super::inherit(s); } } }
/// Is it still there, or here again? It can go away by mistake once, not twice.
pub fn look() -> bool {
    static LOST: AtomicBool = AtomicBool::new(false);
    let s = HELD.load(Ordering::Relaxed);
    let here = node();
    here.is_some() && which(s) == here && lock(s) == 0 && own() || !LOST.swap(true, Ordering::Relaxed) && matches!(claim(), Claim::New | Claim::Heir)
}
/// Has somebody the lock? (Not for the device itself)
fn busy() -> bool { let s = open(); if s < 0 { return false; } let b = lock(s) == libc::EAGAIN; sock::close(s); b }
/// Has this process the node open? (The number of a device has a sign in one list of the system and none in the other, and that of /dev can be so large that it matters)
fn has(p: i32) -> bool {
    const VNODE: u32 = 1;
    #[repr(C)]
    struct Info { file: [u64; 3], node: libc::vnode_info }
    let Some(here) = node() else { return false };
    let mut l: Vec<libc::proc_fdinfo> = Vec::with_capacity(4096);
    let one = std::mem::size_of::<libc::proc_fdinfo>();
    unsafe {
        let n = libc::proc_pidinfo(p, libc::PROC_PIDLISTFDS, 0, l.as_mut_ptr() as *mut _, (l.capacity() * one) as i32);
        if n <= 0 { return false; }
        l.set_len(n as usize / one);
        l.iter().filter(|f| f.proc_fdtype == VNODE).any(|f| { let mut i: Info = std::mem::zeroed(); let n = std::mem::size_of::<Info>() as i32; libc::proc_pidfdinfo(p, f.proc_fd, 1, &mut i as *mut _ as *mut _, n) == n && (i.node.vi_stat.vst_dev as i32 as u64, i.node.vi_stat.vst_ino) == here })
    }
}
/// The file of the program that runs there
fn file(p: i32) -> Option<(u64, u64)> { let mut b = [0u8; 4096]; let n = unsafe { libc::proc_pidpath(p, b.as_mut_ptr() as *mut _, 4096) }; if n <= 0 { return None; } let m = std::fs::metadata(std::str::from_utf8(&b[..n as usize]).ok()?).ok()?; Some((m.dev(), m.ino())) }
fn parent(p: i32) -> Option<i32> { let mut i: libc::proc_bsdinfo = unsafe { std::mem::zeroed() }; let n = std::mem::size_of_val(&i) as i32; (unsafe { libc::proc_pidinfo(p, libc::PROC_PIDTBSDINFO, 0, &mut i as *mut _ as *mut _, n) } == n && i.pbi_ppid > 1).then_some(i.pbi_ppid as i32) }
/// The process that has it, if one can see it from here: the same program, with the node open. (The system does not say whose a lock is)
pub fn whose() -> Option<i32> {
    if !busy() { return None; }
    let me = file(std::process::id() as i32)?;
    let mut l = vec![0i32; 8192];
    let n = unsafe { libc::proc_listallpids(l.as_mut_ptr() as *mut _, (l.len() * 4) as i32) }.max(0) as usize;
    l.truncate(n);
    l.into_iter().find(|p| *p > 1 && *p != std::process::id() as i32 && file(*p) == Some(me) && has(*p))
}
/// Has the device started this process, with this same program? Or has a program of an app that it has started: those may start others, too, and all of them up to the device are this
/// same program.
pub fn child() -> bool {
    let Some(me) = file(std::process::id() as i32) else { return false };
    let mut up = std::iter::successors(Some(std::os::unix::process::parent_id() as i32), |p| parent(*p)).take_while(|p| file(*p) == Some(me));
    busy() && up.any(has)
}
