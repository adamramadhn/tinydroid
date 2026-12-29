//! What the host needs from macOS. Where it is like Linux, the files of unix/ do.
#[path = "../unix/browser.rs"]
pub mod browser;
#[path = "../unix/fs.rs"]
pub mod fs;
#[path = "../unix/gl.rs"]
pub mod gl;
pub mod code;
pub mod linux;
pub mod link;
pub mod one;
pub mod page;
pub mod sock;
use std::os::fd::AsRawFd;

/// The allocator of macOS keeps the pages of what was given back, hundreds of megabytes after a busy minute, and nothing that a program can call makes it let go
/// (`malloc_zone_pressure_relief` does nothing since it has new insides). It has a way that does not keep them, but only asks for that before a program begins.
/// So this one begins once more, as the same process. Whoever has set the variable, to whatever, knows better.
fn thrifty() {
    use std::os::unix::process::CommandExt;
    const HOW: &str = "MallocSpaceEfficient";
    if std::env::var_os(HOW).is_some() { return; }
    let Ok(p) = std::env::current_exe() else { return };
    let mut a = std::env::args_os();
    let mut c = std::process::Command::new(p);
    if let Some(n) = a.next() { c.arg0(n); }
    // (it only comes back if that did not work: then it is as it was)
    let _ = c.args(a).env(HOW, "1").exec();
}
pub fn init() {
    thrifty();
    page::catch();
    // apps have hundreds of files open, and here a program may have 256 unless it asks for more (and gets nothing if it asks for more than OPEN_MAX)
    unsafe { let mut l: libc::rlimit = std::mem::zeroed(); if libc::getrlimit(libc::RLIMIT_NOFILE, &mut l) == 0 && l.rlim_cur < 10240 { l.rlim_cur = l.rlim_max.min(10240); libc::setrlimit(libc::RLIMIT_NOFILE, &l); } }
}
/// For Linux, which maps more of a file than was touched; here nobody can say that it should not.
pub fn exact(_a: usize, _n: usize) {}
pub fn random(b: &mut [u8]) { use std::io::Read; std::fs::File::open("/dev/urandom").unwrap().read_exact(b).unwrap(); }
/// There is nothing here that seals something for a user: his files are his.
pub fn seal(b: &[u8]) -> Option<Vec<u8>> { Some(b.to_vec()) }
pub fn unseal(b: &[u8]) -> Option<Vec<u8>> { Some(b.to_vec()) }
/// A file that nobody else can read
pub fn private(p: &str, b: &[u8]) -> std::io::Result<()> { use std::io::Write; use std::os::unix::fs::OpenOptionsExt; let _ = std::fs::remove_file(p); std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(p)?.write_all(b) }
/// Give the pages of mapped files back.
pub fn forget(d: &[u8]) { if !fs::is_file(d) { return; } let (a, e) = ((d.as_ptr() as usize).next_multiple_of(linux::HOLD), (d.as_ptr() as usize + d.len()) & !(linux::HOLD - 1)); if e > a { unsafe { libc::madvise(a as *mut _, e - a, libc::MADV_DONTNEED); } } }
/// What the system says about the memory, for the log: nothing that is not known here
pub fn parts() -> String { String::new() }
/// In bytes: what the program has for itself, compressed or not, as the Activity Monitor shows it; what is in memory for it; the most of the former so far; written to disks
fn counts() -> (u64, u64, u64, u64) {
    let mut r: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    if unsafe { libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, &mut r as *mut _ as *mut _) } != 0 { return (0, 0, 0, 0); }
    (r.ri_phys_footprint, r.ri_resident_size, r.ri_lifetime_max_phys_footprint, r.ri_diskio_byteswritten)
}
/// KiB in memory, and what of it is pages of files
pub fn resident() -> (u64, u64) { let (own, files) = shown(); (own + files, files) }
/// What the process has for itself, and pages of files; in KiB
pub fn shown() -> (u64, u64) { let (own, all, ..) = counts(); (own >> 10, all.saturating_sub(own) >> 10) }
/// What this computer is, for the statistics: its system, bytes of memory, how many threads its processors have, and whether they are ARM
pub fn kind() -> (String, u64, usize, bool) {
    let s = std::fs::read_to_string("/System/Library/CoreServices/SystemVersion.plist").unwrap_or_default();
    let v = s.split_once("<key>ProductVersion</key>").and_then(|x| x.1.split_once("<string>")?.1.split_once("</string>")).map_or("", |x| x.0);
    let has = |k| unsafe { libc::sysconf(k) }.max(0) as u64;
    (format!("macos {v}"), has(libc::_SC_PHYS_PAGES) * has(libc::_SC_PAGESIZE), has(libc::_SC_NPROCESSORS_ONLN) as usize, cfg!(target_arch = "aarch64"))
}
/// The most that it had for itself at any time, in KiB
pub fn most() -> u64 { counts().2 >> 10 }
/// Resident, proportional, private and written, of files; in KiB. (Nobody says here how many share a page)
pub fn usage() -> (u64, u64, u64, u64) { let (own, files) = shown(); (own + files, own + files, own, files) }
/// Bytes that this process has made the kernel write to a disk. It goes on counting over `again`.
pub fn written() -> u64 { counts().3 }
/// The mappings that hold most memory.
pub fn maps() { if let Ok(o) = std::process::Command::new("/usr/bin/vmmap").args(["--summary", &std::process::id().to_string()]).output() { println!("{}", String::from_utf8_lossy(&o.stdout)); } }
/// What this computer calls its time zone, a line for each name, and minutes east of Greenwich in the last one (core/src/zone.rs)
pub fn zone() -> String {
    let link = std::fs::read_link("/etc/localtime").ok().and_then(|p| Some(p.to_str()?.split_once("zoneinfo/")?.1.to_string()));
    let v = [std::env::var("TZ").ok().map(|t| t.trim_start_matches(':').rsplit("zoneinfo/").next().unwrap_or("").to_string()), link, east().map(|m| format!("{m:+}"))];
    v.into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n")
}
fn east() -> Option<i32> { unsafe { let t = libc::time(std::ptr::null_mut()); let mut m: libc::tm = std::mem::zeroed(); if libc::localtime_r(&t, &mut m).is_null() { None } else { Some((m.tm_gmtoff / 60) as i32) } } }
/// The languages of this computer, the best one first: those of the system settings. A terminal may say something else
pub fn languages() -> String {
    let of = |v: &[&str]| v.iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).unwrap_or_default().split('.').next().unwrap().replace('_', "-");
    let said = |k: &str| std::process::Command::new("/usr/bin/defaults").args(["read", "-g", k]).output().map_or(String::new(), |o| String::from_utf8_lossy(&o.stdout).into_owned());
    // whoever sets LC_ALL means that and not the settings
    let set = std::env::var("LC_ALL").is_ok_and(|l| !l.is_empty());
    let mut v: Vec<String> = match set { true => vec![], false => said("AppleLanguages").lines().map(|l| l.trim().trim_matches([',', '"']).to_string()).filter(|l| !l.is_empty() && l != "(" && l != ")").collect() };
    if v.is_empty() { v.push(of(&["LC_ALL", "LC_MESSAGES", "LANG"])); }
    let way = if set { String::new() } else { said("AppleLocale") }.trim().split('@').next().unwrap_or("").replace('_', "-");
    tinydroid_core::machine::languages(&v, &if way.is_empty() { of(&["LC_ALL", "LC_TIME", "LANG"]) } else { way })
}
/// Has its clock 24 hours? None: as the language has it
pub fn hours() -> Option<bool> { None }
/// Seconds of work so far
pub fn cpu() -> f64 { spent() as f64 / 1e9 }
fn clock(k: libc::clockid_t) -> u64 { unsafe { let mut t: libc::timespec = std::mem::zeroed(); libc::clock_gettime(k, &mut t); t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64 } }
/// The same in ns, as exact as there is
pub fn spent() -> u64 { clock(libc::CLOCK_PROCESS_CPUTIME_ID) }
/// The same for this thread alone
pub fn alone() -> u64 { clock(libc::CLOCK_THREAD_CPUTIME_ID) }
/// A whole file in memory, page by page as it is read.
pub fn map(p: &str) -> Result<&'static [u8], String> {
    let f = std::fs::File::open(p).map_err(|e| format!("{p}: {e}"))?;
    let n = f.metadata().map_err(|e| e.to_string())?.len() as usize;
    unsafe {
        let a = libc::mmap(std::ptr::null_mut(), n, libc::PROT_READ, libc::MAP_PRIVATE, f.as_raw_fd(), 0);
        if a == libc::MAP_FAILED { return Err(format!("{p}: mmap")); }
        // (no MADV_RANDOM as on Linux: macOS then reads single pages of 16 KiB from the disk, one after the other, which makes a start several times as long)
        fs::note(a as usize, n);
        Ok(std::slice::from_raw_parts(a as *const u8, n))
    }
}
/// Start this program again in the same process, with other arguments.
pub fn again(args: &[String]) -> ! { use std::os::unix::process::CommandExt; one::keep(); let e = match std::env::current_exe() { Ok(p) => std::process::Command::new(p).args(args).exec(), Err(e) => e }; panic!("exec: {e}") }
/// A game runs: this process may take more of the computer than others. Not without asking somebody here.
pub fn game(_on: bool) {}
pub fn crowd() { sock::crowd(); }
/// Keep a socket open over `again`.
pub fn inherit(s: sock::Sock) { unsafe { libc::fcntl(s, libc::F_SETFD, 0); } }
