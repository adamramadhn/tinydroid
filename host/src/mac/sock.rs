//! Sockets on macOS. Nothing blocks; errors are Linux error numbers.
use super::linux::errno;
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
pub type Sock = RawFd;
type Addr = ([u8; 4], u16);
fn last() -> i32 { errno(std::io::Error::last_os_error().raw_os_error().unwrap_or(5)) }
fn sys(r: isize) -> Result<usize, i32> { if r < 0 { Err(last()) } else { Ok(r as usize) } }
const LEN: u32 = std::mem::size_of::<libc::sockaddr_in>() as u32;
fn addr(a: Addr) -> libc::sockaddr_in { let mut s: libc::sockaddr_in = unsafe { std::mem::zeroed() }; s.sin_len = LEN as u8; s.sin_family = libc::AF_INET as u8; s.sin_port = a.1.to_be(); s.sin_addr.s_addr = u32::from_ne_bytes(a.0); s }
fn back(a: &libc::sockaddr_in) -> Addr { (a.sin_addr.s_addr.to_ne_bytes(), u16::from_be(a.sin_port)) }
fn on(s: Sock, level: i32, what: i32) { let on = 1i32; unsafe { libc::setsockopt(s, level, what, &on as *const _ as *const _, 4); } }
pub fn open(udp: bool) -> Result<Sock, i32> {
    let s = sys(unsafe { libc::socket(libc::AF_INET, if udp { libc::SOCK_DGRAM } else { libc::SOCK_STREAM }, 0) } as isize)? as Sock;
    unsafe { libc::fcntl(s, libc::F_SETFD, libc::FD_CLOEXEC); libc::fcntl(s, libc::F_SETFL, libc::O_NONBLOCK); }
    // no signal for whoever writes to somebody who is gone
    on(s, libc::SOL_SOCKET, libc::SO_NOSIGPIPE);
    // whoever asks something in two pieces would wait for the answer to the first one before the second goes out
    if !udp { on(s, libc::IPPROTO_TCP, libc::TCP_NODELAY); }
    // Java's datagrams may always go to everybody in the network: that is how apps look for a server
    if udp { on(s, libc::SOL_SOCKET, libc::SO_BROADCAST); }
    watch(s);
    Ok(s)
}
// ---- bells: queues of the kernel that tell when something has happened. Each one can be rung as well, and can lie in another one ----
fn event(id: usize, kind: i16, flags: u16, more: u32) -> libc::kevent { libc::kevent { ident: id, filter: kind, flags, fflags: more, data: 0, udata: std::ptr::null_mut() } }
fn tell(q: i32, l: &[libc::kevent]) { unsafe { libc::kevent(q, l.as_ptr(), l.len() as i32, std::ptr::null_mut(), 0, std::ptr::null()); } }
fn cast() -> i32 { let q = unsafe { libc::kqueue() }; if q >= 0 { unsafe { libc::fcntl(q, libc::F_SETFD, libc::FD_CLOEXEC); } tell(q, &[event(0, libc::EVFILT_USER, libc::EV_ADD | libc::EV_CLEAR, 0)]); } q }
fn strike(q: i32) { tell(q, &[event(0, libc::EVFILT_USER, 0, libc::NOTE_TRIGGER)]); }
/// Has it rung since somebody asked last?
fn heard(q: i32) -> bool {
    let (mut e, mut any, now) = ([event(0, 0, 0, 0); 64], false, libc::timespec { tv_sec: 0, tv_nsec: 0 });
    loop { let n = unsafe { libc::kevent(q, std::ptr::null(), 0, e.as_mut_ptr(), 64, &now) }; any |= n > 0; if n < 64 { return any; } }
}
/// The one for all sockets of the apps
static BELL: AtomicI32 = AtomicI32::new(-1);
fn bell() -> i32 { BELL.load(Relaxed) }
/// (one at a time: an end that is only read or only written has no use for the other one)
pub fn watch(s: Sock) { door(); for k in [libc::EVFILT_READ, libc::EVFILT_WRITE] { tell(bell(), &[event(s as usize, k, libc::EV_ADD | libc::EV_CLEAR, 0)]); } }
/// Is there anything that could ring?
pub fn belled() -> bool { bell() >= 0 }
pub fn rang() -> bool { bell() >= 0 && heard(bell()) }
/// Now there is a bell, whether there are sockets or not.
pub fn door() { if bell() < 0 { BELL.store(cast(), Relaxed); } }
/// Ring it: something is there that nobody would notice otherwise. From any thread, once there is a door
pub fn stir() { strike(bell()); }
/// Sleep so long, or until the bell rings.
pub fn rest(ns: u64) { if bell() < 0 && HANDS.load(Relaxed) < 0 { std::thread::sleep(std::time::Duration::from_nanos(ns)); } else { wait(&[], ns); } }
pub fn connect(s: Sock, to: Addr) -> Result<(), i32> { let a = addr(to); sys(unsafe { libc::connect(s, &a as *const _ as *const _, LEN) } as isize).map(|_| ()) }
/// Datagrams may come from anybody again.
pub fn part(s: Sock) -> Result<(), i32> { sys(unsafe { libc::disconnectx(s, 0, 0) } as isize).map(|_| ()) }
pub fn send(s: Sock, b: &[u8]) -> Result<usize, i32> { sys(unsafe { libc::send(s, b.as_ptr() as *const _, b.len(), 0) }) }
pub fn send_to(s: Sock, b: &[u8], to: Addr) -> Result<usize, i32> { let a = addr(to); sys(unsafe { libc::sendto(s, b.as_ptr() as *const _, b.len(), 0, &a as *const _ as *const _, LEN) }) }
pub fn recv(s: Sock, b: &mut [u8], peek: bool) -> Result<(usize, Addr), i32> {
    let mut a = addr(([0; 4], 0));
    let mut l = LEN;
    let n = sys(unsafe { libc::recvfrom(s, b.as_mut_ptr() as *mut _, b.len(), if peek { libc::MSG_PEEK } else { 0 }, &mut a as *mut _ as *mut _, &mut l) })?;
    Ok((n, back(&a)))
}
fn poll(s: Sock, what: i16) -> i16 { let mut p = libc::pollfd { fd: s, events: what, revents: 0 }; if unsafe { libc::poll(&mut p, 1, 0) } > 0 { p.revents } else { 0 } }
/// What poll says about reading and writing, as Linux would
/// (0x2000 is POLLRDHUP: the other side has finished. macOS calls that the end of everything, and does not say any more that one can still write)
pub fn ready(s: Sock) -> u16 {
    let (r, w) = (poll(s, libc::POLLIN), poll(s, libc::POLLOUT));
    let mut o = (r & libc::POLLIN | w & libc::POLLOUT | (r | w) & (libc::POLLERR | libc::POLLNVAL)) as u16;
    if (r | w) & libc::POLLHUP == 0 { return o; }
    let mut b = 0u8;
    let n = unsafe { libc::recv(s, &mut b as *mut _ as *mut _, 1, libc::MSG_PEEK) };
    if n < 0 && !matches!(std::io::Error::last_os_error().raw_os_error(), Some(libc::EAGAIN | libc::ENOTCONN)) { return o | 0x1d; }
    // (what is there can be read before the end)
    if n >= 0 && r & libc::POLLHUP != 0 { o |= 0x2001; }
    if w & libc::POLLHUP != 0 { o |= 0x14; }
    o
}
/// How much there is to read; of datagrams the first one
pub fn avail(s: Sock) -> usize { let (mut n, mut l) = (0i32, 4u32); unsafe { libc::getsockopt(s, libc::SOL_SOCKET, libc::SO_NREAD, &mut n as *mut _ as *mut _, &mut l); } n.max(0) as usize }
/// Does somebody want to connect?
pub fn knock(s: Sock) -> bool { ready(s) & 1 != 0 }
/// How a connection that was started ended: an error number, 0 if it is there, None while it is on its way.
pub fn connected(s: Sock) -> Option<i32> {
    if poll(s, libc::POLLOUT) == 0 { return None; }
    let (mut e, mut l) = (0i32, 4u32);
    unsafe { libc::getsockopt(s, libc::SOL_SOCKET, libc::SO_ERROR, &mut e as *mut _ as *mut _, &mut l); }
    Some(errno(e))
}
pub fn name(s: Sock) -> Addr { let mut a = addr(([0; 4], 0)); let mut l = LEN; unsafe { libc::getsockname(s, &mut a as *mut _ as *mut _, &mut l); } back(&a) }
pub fn shut(s: Sock, how: i32) { unsafe { libc::shutdown(s, how); } }
pub fn close(s: Sock) { unsafe { libc::close(s); } }
/// This socket ends with this process. One that came from the process before would go on to the next one, and nobody there would know of it.
pub fn alone(s: Sock) { unsafe { libc::fcntl(s, libc::F_SETFD, libc::FD_CLOEXEC); } }
/// Look a name up without waiting: `done` gets the addresses on another thread.
pub fn lookup(h: &str, done: impl FnOnce(Vec<Vec<u8>>) + Send + 'static) { let (h, a) = (h.to_string(), crate::cold::blind()); std::thread::spawn(move || { let r = resolve(&h); drop(a); done(r); stir(); }); }
/// Hand out answers that have come in; here the other thread does that.
pub fn answers() {}
/// The servers that this computer asks for names
pub fn resolvers() -> Vec<[u8; 4]> {
    let s = std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default();
    s.lines().filter_map(|l| l.trim().strip_prefix("nameserver")).filter_map(|a| a.trim().parse::<std::net::Ipv4Addr>().ok()).map(|a| a.octets()).take(3).collect()
}
/// The addresses of a name, or the name of an address
pub fn resolve(h: &str) -> Vec<Vec<u8>> {
    use std::net::ToSocketAddrs;
    if let Some(ip) = crate::net::back(h) {
        let (a, mut b) = (addr((ip, 0)), [0u8; 256]);
        if unsafe { libc::getnameinfo(&a as *const _ as *const _, LEN, b.as_mut_ptr() as *mut _, 256, std::ptr::null_mut(), 0, libc::NI_NAMEREQD) } != 0 { return vec![]; }
        return b.split(|c| *c == 0).take(1).map(|n| n.to_vec()).collect();
    }
    (h, 0).to_socket_addrs().map_or(vec![], |i| i.filter_map(|a| if let std::net::IpAddr::V4(i) = a.ip() { Some(i.octets().to_vec()) } else { None }).collect())
}
/// The bell of the other hands (tinydroid_core::hands), if there are any: it has nothing to do with sockets
static HANDS: AtomicI32 = AtomicI32::new(-1);
pub fn crowd() {
    if HANDS.load(Relaxed) >= 0 { return; }
    HANDS.store(cast(), Relaxed);
    tinydroid_core::hands::bell(|| strike(HANDS.load(Relaxed)));
}
/// Sleep until there is something on one of these, the bell rings or `ns` are over; true: writing matters, too.
/// (`poll` only knows milliseconds, and nothing here waits for a list and shorter times but another queue)
pub fn wait(l: &[(Sock, bool)], ns: u64) {
    let once = |s: i32, k: i16| event(s as usize, k, libc::EV_ADD | libc::EV_ONESHOT, 0);
    let h = HANDS.load(Relaxed);
    let mut v: Vec<_> = l.iter().flat_map(|(s, w)| std::iter::once(once(*s, libc::EVFILT_READ)).chain(w.then(|| once(*s, libc::EVFILT_WRITE)))).collect();
    v.extend([bell(), h].iter().filter(|q| **q >= 0).map(|q| once(*q, libc::EVFILT_READ)));
    let t = libc::timespec { tv_sec: (ns / 1_000_000_000).min(1 << 30) as _, tv_nsec: (ns % 1_000_000_000) as _ };
    tinydroid_core::hands::sleep(|| unsafe {
        let q = libc::kqueue();
        if q < 0 { libc::nanosleep(&t, std::ptr::null_mut()); return; }
        let mut e = [event(0, 0, 0, 0); 8];
        libc::kevent(q, v.as_ptr(), v.len() as i32, e.as_mut_ptr(), 8, &t);
        libc::close(q);
        if h >= 0 { heard(h); }
    });
}
