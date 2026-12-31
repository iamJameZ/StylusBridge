//! Shared transport I/O: one packet writer/heartbeat loop and an optional
//! keep-alive reader, used by the Android transport threads.

use std::ffi::{c_int, c_ulong, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::ring::DefaultRing;
use crate::wire::{PenPacket, PACKET_SIZE};

pub const HEARTBEAT_INTERVAL: Duration = Duration::from_millis(100);
const MAX_DRAIN_BYTES: usize = 256 * PACKET_SIZE;

pub trait TransportControl: Send + Sync {
    fn wait_closed(&self, timeout: Duration) -> bool;
    fn stop(&self);
}

pub struct TransportState {
    closed: AtomicBool,
    lock: Mutex<()>,
    cv: Condvar,
}

impl TransportState {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            closed: AtomicBool::new(false),
            lock: Mutex::new(()),
            cv: Condvar::new(),
        })
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    pub fn signal_closed(&self) {
        self.closed.store(true, Ordering::Release);
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.cv.notify_all();
    }

    pub fn wait_closed(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if self.is_closed() {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (next, _) = self
                .cv
                .wait_timeout(guard, deadline - now)
                .unwrap_or_else(|e| e.into_inner());
            guard = next;
        }
    }
}

#[cfg(unix)]
mod sys {
    use super::{c_int, c_ulong, c_void};

    pub const POLLIN: i16 = 0x001;
    pub const POLLOUT: i16 = 0x004;
    pub const POLLERR: i16 = 0x008;
    pub const POLLHUP: i16 = 0x010;
    pub const POLLNVAL: i16 = 0x020;
    pub const SHUT_RDWR: c_int = 2;
    pub const F_GETFL: c_int = 3;
    pub const F_SETFL: c_int = 4;
    pub const O_NONBLOCK: c_int = 0x800;
    pub const EINTR: c_int = 4;
    pub const EAGAIN: c_int = 11;
    pub const EWOULDBLOCK: c_int = 11;

    #[repr(C)]
    pub struct PollFd {
        pub fd: c_int,
        pub events: i16,
        pub revents: i16,
    }

    extern "C" {
        pub fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
        pub fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
        pub fn close(fd: c_int) -> c_int;
        pub fn shutdown(fd: c_int, how: c_int) -> c_int;
        pub fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
        pub fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
        pub fn __errno_location() -> *mut c_int;
    }
}

#[cfg(unix)]
fn errno() -> c_int {
    unsafe { *sys::__errno_location() }
}

#[cfg(unix)]
unsafe fn set_nonblocking(fd: c_int) {
    let flags = sys::fcntl(fd, sys::F_GETFL, 0);
    if flags >= 0 {
        sys::fcntl(fd, sys::F_SETFL, flags | sys::O_NONBLOCK);
    }
}

#[cfg(unix)]
fn wait_writable(fd: c_int, state: &TransportState) -> bool {
    loop {
        if state.is_closed() {
            return false;
        }
        let mut pfd = sys::PollFd {
            fd,
            events: sys::POLLOUT,
            revents: 0,
        };
        let rc = unsafe { sys::poll(&mut pfd, 1, 100) };
        if rc > 0 {
            if pfd.revents & (sys::POLLERR | sys::POLLHUP | sys::POLLNVAL) != 0 {
                return false;
            }
            if pfd.revents & sys::POLLOUT != 0 {
                return true;
            }
        } else if rc < 0 && errno() != sys::EINTR {
            return false;
        }
    }
}

#[cfg(unix)]
fn write_all_fd(fd: c_int, state: &TransportState, mut data: &[u8]) -> Result<(), ()> {
    while !data.is_empty() {
        if state.is_closed() {
            return Err(());
        }
        let n = unsafe { sys::write(fd, data.as_ptr() as *const c_void, data.len()) };
        if n > 0 {
            data = &data[n as usize..];
            continue;
        }
        if n < 0 {
            let e = errno();
            if e == sys::EINTR {
                continue;
            }
            if e == sys::EAGAIN || e == sys::EWOULDBLOCK {
                if !wait_writable(fd, state) {
                    return Err(());
                }
                continue;
            }
        }
        return Err(());
    }
    Ok(())
}

#[cfg(unix)]
enum ReadOutcome {
    Data,
    Timeout,
    Closed,
}

#[cfg(unix)]
fn read_activity(fd: c_int, timeout: Duration) -> ReadOutcome {
    loop {
        let mut pfd = sys::PollFd {
            fd,
            events: sys::POLLIN,
            revents: 0,
        };
        let ms = timeout.as_millis().clamp(1, i32::MAX as u128) as c_int;
        let rc = unsafe { sys::poll(&mut pfd, 1, ms) };
        if rc < 0 {
            if errno() == sys::EINTR {
                continue;
            }
            return ReadOutcome::Closed;
        }
        if rc == 0 {
            return ReadOutcome::Timeout;
        }
        if pfd.revents & sys::POLLNVAL != 0 {
            return ReadOutcome::Closed;
        }
        if pfd.revents & sys::POLLIN == 0 {
            return ReadOutcome::Closed;
        }
        let mut buf = [0u8; 64];
        let n = unsafe { sys::read(fd, buf.as_mut_ptr() as *mut c_void, buf.len()) };
        if n > 0 {
            return ReadOutcome::Data;
        }
        if n == 0 {
            return ReadOutcome::Closed;
        }
        let e = errno();
        if e == sys::EINTR {
            continue;
        }
        if e == sys::EAGAIN || e == sys::EWOULDBLOCK {
            return ReadOutcome::Timeout;
        }
        return ReadOutcome::Closed;
    }
}

struct FdResources {
    fd: c_int,
    writer: JoinHandle<()>,
    reader: Option<JoinHandle<()>>,
}

pub struct FdTransport {
    state: Arc<TransportState>,
    resources: Mutex<Option<FdResources>>,
}

impl FdTransport {
    /// Takes ownership of `fd`; it is closed exactly once when stopped.
    pub fn start(
        ring: Arc<DefaultRing>,
        fd: c_int,
        link_timeout: Option<Duration>,
    ) -> Arc<Self> {
        let state = TransportState::new();
        unsafe { set_nonblocking(fd) };

        let writer_state = Arc::clone(&state);
        let writer = std::thread::Builder::new()
            .name("stylusbridge-transport-writer".into())
            .spawn(move || {
                let mut scratch = [0u8; MAX_DRAIN_BYTES];
                while !writer_state.is_closed() {
                    let n = ring.wait_for_data_and_drain_count(&mut scratch, HEARTBEAT_INTERVAL);
                    if writer_state.is_closed() {
                        break;
                    }
                    let data = if n > 0 {
                        &scratch[..n]
                    } else {
                        PenPacket::HEARTBEAT.as_slice()
                    };
                    if write_all_fd(fd, &writer_state, data).is_err() {
                        writer_state.signal_closed();
                        unsafe { sys::shutdown(fd, sys::SHUT_RDWR) };
                        break;
                    }
                }
            })
            .expect("spawn transport writer");

        let reader = link_timeout.map(|timeout| {
            let reader_state = Arc::clone(&state);
            std::thread::Builder::new()
                .name("stylusbridge-transport-reader".into())
                .spawn(move || {
                    let mut last_activity = Instant::now();
                    while !reader_state.is_closed() {
                        let remaining = timeout.saturating_sub(last_activity.elapsed());
                        if remaining.is_zero() {
                            reader_state.signal_closed();
                            unsafe { sys::shutdown(fd, sys::SHUT_RDWR) };
                            break;
                        }
                        match read_activity(fd, remaining.min(Duration::from_millis(100))) {
                            ReadOutcome::Data => last_activity = Instant::now(),
                            ReadOutcome::Timeout => {}
                            ReadOutcome::Closed => {
                                reader_state.signal_closed();
                                unsafe { sys::shutdown(fd, sys::SHUT_RDWR) };
                                break;
                            }
                        }
                    }
                })
                .expect("spawn transport reader")
        });

        Arc::new(Self {
            state,
            resources: Mutex::new(Some(FdResources { fd, writer, reader })),
        })
    }
}

impl TransportControl for FdTransport {
    fn wait_closed(&self, timeout: Duration) -> bool {
        self.state.wait_closed(timeout)
    }

    fn stop(&self) {
        let mut guard = self.resources.lock().unwrap_or_else(|e| e.into_inner());
        self.state.signal_closed();
        if let Some(resources) = guard.take() {
            unsafe { sys::shutdown(resources.fd, sys::SHUT_RDWR) };
            let _ = resources.writer.join();
            if let Some(reader) = resources.reader {
                let _ = reader.join();
            }
            unsafe { sys::close(resources.fd) };
        }
    }
}

impl Drop for FdTransport {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::unix::io::{IntoRawFd, RawFd};
    use std::os::unix::net::UnixStream;

    fn move_packet(x: i32) -> PenPacket {
        PenPacket {
            tool_type: 2,
            action: 2,
            x,
            y: 0,
            pressure: 2048,
            tilt_x: 0,
            tilt_y: 0,
        }
    }

    fn pair_fd() -> (UnixStream, RawFd) {
        let (transport_end, peer) = UnixStream::pair().unwrap();
        let fd = transport_end.into_raw_fd();
        (peer, fd)
    }

    fn read_exact_timeout(stream: &mut UnixStream, len: usize, ms: u64) -> Vec<u8> {
        stream
            .set_read_timeout(Some(Duration::from_millis(ms)))
            .unwrap();
        let mut out = vec![0u8; len];
        stream.read_exact(&mut out).unwrap();
        out
    }

    #[test]
    fn writes_queued_packets_exactly() {
        let (mut peer, fd) = pair_fd();
        let ring = Arc::new(DefaultRing::new());
        ring.write(move_packet(1));
        ring.write(move_packet(2));
        let transport = FdTransport::start(Arc::clone(&ring), fd, None);
        let got = read_exact_timeout(&mut peer, PACKET_SIZE * 2, 500);
        assert_eq!(
            got,
            [
                move_packet(1).to_bytes().as_slice(),
                move_packet(2).to_bytes().as_slice()
            ]
            .concat()
        );
        transport.stop();
    }

    #[test]
    fn sends_heartbeat_when_idle_and_stop_closes_link() {
        let (mut peer, fd) = pair_fd();
        let ring = Arc::new(DefaultRing::new());
        let transport = FdTransport::start(ring, fd, None);
        let hb = read_exact_timeout(&mut peer, PACKET_SIZE, 500);
        assert_eq!(hb.as_slice(), &PenPacket::HEARTBEAT);
        transport.stop();
        // Stopping closes the fd, so the peer sees EOF.
        peer.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
        let mut byte = [0u8; 1];
        assert!(matches!(peer.read(&mut byte), Ok(0) | Err(_)));
    }

    #[test]
    fn stop_is_idempotent_and_wait_closed_wakes() {
        let (_peer, fd) = pair_fd();
        let ring = Arc::new(DefaultRing::new());
        let transport = FdTransport::start(ring, fd, None);
        let state_waiter = Arc::clone(&transport);
        let waiter = std::thread::spawn(move || state_waiter.wait_closed(Duration::from_secs(2)));
        std::thread::sleep(Duration::from_millis(50));
        transport.stop();
        transport.stop();
        assert!(waiter.join().unwrap());
        assert!(transport.wait_closed(Duration::from_millis(10)));
    }

    #[test]
    fn reader_times_out_without_activity() {
        let (_peer, fd) = pair_fd();
        let ring = Arc::new(DefaultRing::new());
        let transport = FdTransport::start(ring, fd, Some(Duration::from_millis(150)));
        assert!(transport.wait_closed(Duration::from_millis(1000)));
        transport.stop();
    }

    #[test]
    fn reader_keeps_link_alive_while_peer_sends() {
        let (mut peer, fd) = pair_fd();
        let ring = Arc::new(DefaultRing::new());
        let transport = FdTransport::start(ring, fd, Some(Duration::from_millis(250)));
        for _ in 0..6 {
            std::thread::sleep(Duration::from_millis(60));
            peer.write_all(&[0u8]).unwrap();
        }
        assert!(!transport.wait_closed(Duration::from_millis(10)));
        transport.stop();
    }
}
